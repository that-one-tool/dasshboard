use super::{PtySize, TestServer, TEST_HOST_KEY, TEST_PASSWORD};
use russh::keys::PrivateKey;
use russh::server::{self, Server as _};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpSocket};
use tokio::sync::mpsc;

/// Bind an ephemeral local port and run the test server on it forever (until
/// the test process exits). Returns the chosen port.
pub(crate) async fn spawn_test_server(password: &str) -> u16 {
    spawn_configured_server(password, false).await
}

/// Like [`spawn_test_server`], but the server bridges `direct-tcpip` channels to
/// a real TCP connection — a working jump host for the ProxyJump test.
pub(crate) async fn spawn_jump_server(password: &str) -> u16 {
    spawn_configured_server(password, true).await
}

pub(crate) async fn spawn_configured_server(password: &str, bridge_direct_tcpip: bool) -> u16 {
    spawn_full_server(password, bridge_direct_tcpip, None, Duration::from_secs(30)).await
}

/// A server that drops any connection idle for `inactivity` — a stand-in for a
/// server that goes away on its own (reboot, network loss).
pub(crate) async fn spawn_dropping_server(password: &str, inactivity: Duration) -> u16 {
    spawn_full_server(password, false, None, inactivity).await
}

/// Spawn a server that opens an agent-forward channel to the client on shell
/// request and reports (via the returned receiver) `true` when the client
/// accepts it. A rejecting client sends no confirmation, so the receiver stays
/// empty — the agent-forwarding tests distinguish accept from reject on that.
pub(crate) async fn spawn_agent_probe_server(
    password: &str,
) -> (u16, mpsc::UnboundedReceiver<bool>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let port = spawn_full_server(password, false, Some(tx), Duration::from_secs(30)).await;
    (port, rx)
}

async fn spawn_full_server(
    password: &str,
    bridge_direct_tcpip: bool,
    agent_probe: Option<mpsc::UnboundedSender<bool>>,
    inactivity: Duration,
) -> u16 {
    let server = TestServer {
        bridge_direct_tcpip,
        agent_probe,
        ..TestServer::new(password)
    };
    spawn_server(server, server_config(inactivity)).await
}

/// A server standing in for a remote shell flooding output: it grants the
/// client a small send window, so a large write has to wait on window adjusts
/// mid-way, and echoes every received chunk back as a burst of tiny packets.
pub(crate) async fn spawn_flooding_echo_server(password: &str) -> u16 {
    let server = TestServer {
        echo_chunk: Some(64),
        ..TestServer::new(password)
    };
    let config = server::Config {
        window_size: 16 * 1024,
        ..server_config(Duration::from_secs(30))
    };
    spawn_server(server, config).await
}

/// A server granting the client a send window small enough to sit in
/// the loopback socket buffers. russh's client and server loops both stop
/// reading while a socket write is blocked, so with megabytes in flight both
/// ways (an echo flood) and small buffers (macOS) each waits on the other for
/// good; a per-channel window that always fits keeps the client's writes from
/// blocking. OpenSSH reads while it writes: this needs russh on both ends.
/// `nodelay`: under Nagle, the many small window adjusts each wait out a
/// delayed ACK, which turns a one-second flood into a minute.
pub(crate) async fn spawn_narrow_window_server(server: TestServer) -> u16 {
    let config = server::Config {
        window_size: 16 * 1024,
        nodelay: true,
        ..server_config(Duration::from_secs(30))
    };
    spawn_server(server, config).await
}

/// A server whose shell stops reading after the first bytes, with a small
/// window so a client write soon has to wait for a window adjust that never
/// comes.
pub(crate) async fn spawn_stalled_server(password: &str) -> u16 {
    let server = TestServer {
        stall_reads: true,
        ..TestServer::new(password)
    };
    let config = server::Config {
        window_size: 16 * 1024,
        ..server_config(Duration::from_secs(30))
    };
    spawn_server(server, config).await
}

/// A server reporting every connection that ended in an error on the
/// returned receiver; `bridge_direct_tcpip` makes it a jump host.
pub(crate) async fn spawn_error_reporting_server(
    password: &str,
    bridge_direct_tcpip: bool,
) -> (u16, mpsc::UnboundedReceiver<String>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let server = TestServer {
        bridge_direct_tcpip,
        session_errors: Some(tx),
        ..TestServer::new(password)
    };
    let port = spawn_server(server, server_config(Duration::from_secs(30))).await;
    (port, rx)
}

/// A server probing the client with channels it never asked for (see
/// [`probe_stray_channels`]); the receiver gets one report per type.
pub(crate) async fn spawn_stray_channel_server(
    password: &str,
) -> (u16, mpsc::UnboundedReceiver<(&'static str, bool)>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let server = TestServer {
        stray_probe: Some(tx),
        ..TestServer::new(password)
    };
    let port = spawn_server(server, server_config(Duration::from_secs(30))).await;
    (port, rx)
}

/// A server reporting each PTY size a client asks for on the returned receiver.
pub(crate) async fn spawn_pty_size_server() -> (u16, mpsc::UnboundedReceiver<PtySize>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let server = TestServer {
        pty_sizes: Some(tx),
        ..TestServer::new(TEST_PASSWORD)
    };
    let port = spawn_server(server, server_config(Duration::from_secs(30))).await;
    (port, rx)
}

pub(crate) fn server_config(inactivity: Duration) -> server::Config {
    let host_key = PrivateKey::from_openssh(TEST_HOST_KEY).expect("valid test host key");
    server::Config {
        keys: vec![host_key],
        // Keep wrong-password rejections snappy in tests.
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        inactivity_timeout: Some(inactivity),
        ..Default::default()
    }
}

/// Bind an ephemeral local port and run `server` on it until the test process
/// exits. Returns the chosen port.
pub(crate) async fn spawn_server(mut server: TestServer, config: server::Config) -> u16 {
    let listener = listen_with_small_receive_buffer();
    let port = listener.local_addr().expect("local addr").port();

    tokio::spawn(async move {
        // `run_on_socket` owns the accept loop and drives each session.
        let _ = server.run_on_socket(Arc::new(config), &listener).await;
    });

    port
}

/// Bind an ephemeral local port whose accepted sockets keep a fixed, small
/// receive buffer: autotuning would grow it to tens of MiB, enough to absorb
/// what a client sends a server that stopped reading.
fn listen_with_small_receive_buffer() -> TcpListener {
    let socket = TcpSocket::new_v4().expect("socket");
    socket
        .set_recv_buffer_size(64 << 10)
        .expect("receive buffer");
    socket
        .bind(([127, 0, 0, 1], 0).into())
        .expect("bind test server");
    socket.listen(128).expect("listen")
}

pub(crate) async fn spawn_remote_test_server(configure: impl FnOnce(&mut TestServer)) -> u16 {
    let mut server = TestServer::new(TEST_PASSWORD);
    configure(&mut server);
    spawn_server(server, server_config(Duration::from_secs(30))).await
}
