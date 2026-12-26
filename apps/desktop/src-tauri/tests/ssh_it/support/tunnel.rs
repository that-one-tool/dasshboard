use super::{
    connector_with, new_prompter, recv_timeout, seed_trusted, tunnel_params, PromptChannels,
};
use dasshboard_lib::device::{Forward, ForwardKind};
use dasshboard_lib::error::AppError;
use dasshboard_lib::ssh::params::JumpHop;
use dasshboard_lib::ssh::prompts::ConnectPrompter;
use dasshboard_lib::tunnel::{ForwardStatus, TunnelManager, TunnelSink, TunnelStatus};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/// Test [`TunnelSink`] recording every status transition (with its per-forward
/// bind state) into a channel.
struct TestTunnelSink {
    status_tx: mpsc::UnboundedSender<(TunnelStatus, Vec<ForwardStatus>)>,
    message_tx: mpsc::UnboundedSender<Option<String>>,
    code_tx: mpsc::UnboundedSender<&'static str>,
}

impl TunnelSink for TestTunnelSink {
    fn on_status(
        &self,
        status: TunnelStatus,
        message: Option<String>,
        forwards: Vec<ForwardStatus>,
    ) {
        let _ = self.message_tx.send(message);
        let _ = self.status_tx.send((status, forwards));
    }
    fn on_error(&self, err: &AppError) {
        let _ = self.code_tx.send(err.code());
        self.on_status(TunnelStatus::Error, Some(err.to_string()), Vec::new());
    }
}

pub(crate) struct TunnelSinkChannels {
    pub(crate) status_rx: mpsc::UnboundedReceiver<(TunnelStatus, Vec<ForwardStatus>)>,
    /// The message of each status, in the same order as `status_rx`.
    pub(crate) message_rx: mpsc::UnboundedReceiver<Option<String>>,
    /// The `AppError` code of each error the tunnel ended on.
    pub(crate) code_rx: mpsc::UnboundedReceiver<&'static str>,
    pub(crate) prompts: PromptChannels,
}

/// A recording tunnel sink, and the prompter its connect raises prompts on.
pub(crate) fn new_tunnel_sink() -> (
    Arc<dyn TunnelSink>,
    Arc<dyn ConnectPrompter>,
    TunnelSinkChannels,
) {
    let (status_tx, status_rx) = mpsc::unbounded_channel();
    let (message_tx, message_rx) = mpsc::unbounded_channel();
    let (code_tx, code_rx) = mpsc::unbounded_channel();
    let (prompter, prompts) = new_prompter();
    let sink: Arc<dyn TunnelSink> = Arc::new(TestTunnelSink {
        status_tx,
        message_tx,
        code_tx,
    });
    let channels = TunnelSinkChannels {
        status_rx,
        message_rx,
        code_rx,
        prompts,
    };
    (sink, prompter, channels)
}

pub(crate) fn tunnel_manager_with(dir: &std::path::Path) -> Arc<TunnelManager> {
    Arc::new(new_tunnel_manager(dir))
}

pub(crate) fn new_tunnel_manager(dir: &std::path::Path) -> TunnelManager {
    TunnelManager::new(connector_with(dir, Duration::from_secs(60)))
}

/// Await the `Listening` status (past the initial `Connecting`), returning its
/// per-forward statuses; fails if an `Error`/`Disconnected` arrives first.
pub(crate) async fn await_listening(
    status_rx: &mut mpsc::UnboundedReceiver<(TunnelStatus, Vec<ForwardStatus>)>,
) -> Vec<ForwardStatus> {
    loop {
        let (status, forwards) = recv_timeout(status_rx, Duration::from_secs(10))
            .await
            .expect("a tunnel status within 10s");
        match status {
            TunnelStatus::Connecting => continue,
            TunnelStatus::Listening => return forwards,
            other => panic!("expected Listening, got {other:?}"),
        }
    }
}

/// A free local port no other test gets: handed out once each, from below the
/// kernel's ephemeral range, so a parallel test's `bind(0)` or outgoing
/// connection can't take it between this check and the tunnel's bind. The
/// pid-derived start keeps concurrent test processes apart.
pub(crate) async fn free_local_port() -> u16 {
    static NEXT: OnceLock<AtomicU16> = OnceLock::new();
    let next = NEXT.get_or_init(|| AtomicU16::new(20_000 + (std::process::id() % 50) as u16 * 200));
    loop {
        let port = next.fetch_add(1, Ordering::Relaxed);
        assert!(port < 32_000, "ran out of test ports");
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

pub(crate) fn echo_forward(id: &str, local_port: u16) -> Forward {
    Forward {
        id: id.to_string(),
        name: id.to_string(),
        kind: ForwardKind::Local,
        local_addr: "127.0.0.1".to_string(),
        local_port,
        remote_host: "127.0.0.1".to_string(),
        remote_port: 9,
    }
}

/// Start a one-forward tunnel "t1" to `target_port`, through `jump` if any.
pub(crate) fn spawn_tunnel_via(
    manager: &Arc<TunnelManager>,
    target_port: u16,
    jump: Option<JumpHop>,
    forward: Forward,
) -> TunnelSinkChannels {
    let (sink, prompter, chans) = new_tunnel_sink();
    let params = tunnel_params(target_port, vec![forward], jump);
    manager.spawn_tunnel("t1".to_string(), params, sink, prompter);
    chans
}

/// Wait (briefly) until the manager no longer tracks any tunnel.
pub(crate) async fn await_no_tunnels(manager: &TunnelManager) {
    for _ in 0..50 {
        if manager.tunnel_count() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the tunnel must be cleaned up");
}

/// A deadline for the tests that push megabytes through a tunnel: generous
/// enough that only a stuck tunnel misses it, however slow the machine (a CI
/// runner with a debug build), so the outcome never depends on throughput.
pub(crate) const STUCK: Duration = Duration::from_secs(120);

/// A transfer's byte count and when it last moved: progress up to the deadline
/// means slow, an early last move means a freeze (and when it began).
pub(crate) struct Progress {
    started: std::time::Instant,
    done: AtomicUsize,
    last_move_ms: AtomicU64,
}

impl Progress {
    pub(crate) fn start() -> Self {
        Progress {
            started: std::time::Instant::now(),
            done: AtomicUsize::new(0),
            last_move_ms: AtomicU64::new(0),
        }
    }

    pub(crate) fn add(&self, bytes: usize) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        let elapsed = self.started.elapsed().as_millis() as u64;
        self.last_move_ms.store(elapsed, Ordering::Relaxed);
    }

    pub(crate) fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    pub(crate) fn last_move(&self) -> Duration {
        Duration::from_millis(self.last_move_ms.load(Ordering::Relaxed))
    }
}

/// Connect to a tunnel's local port, retrying briefly until its listener accepts.
pub(crate) async fn connect_local(port: u16) -> TcpStream {
    for _ in 0..50 {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
            return stream;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("could not connect to the tunnel's local port {port}");
}

/// A local TCP echo service; returns its port.
pub(crate) async fn spawn_echo_service() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut reader, mut writer) = tcp.split();
                let _ = tokio::io::copy(&mut reader, &mut writer).await;
            });
        }
    });
    port
}

pub(crate) async fn read_exactly(stream: &mut TcpStream, len: usize) -> Vec<u8> {
    read_exactly_within(stream, len, Duration::from_secs(10)).await
}

async fn read_exactly_within(stream: &mut TcpStream, len: usize, limit: Duration) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut buf = vec![0u8; len];
    tokio::time::timeout(limit, stream.read_exact(&mut buf))
        .await
        .unwrap_or_else(|_| panic!("bytes within {limit:?}"))
        .unwrap();
    buf
}

pub(crate) async fn assert_echoes(stream: &mut TcpStream) {
    assert_echoes_within(stream, Duration::from_secs(10)).await;
}

pub(crate) async fn assert_echoes_within(stream: &mut TcpStream, limit: Duration) {
    use tokio::io::AsyncWriteExt;
    stream.write_all(b"PING\n").await.unwrap();
    assert_eq!(read_exactly_within(stream, 5, limit).await, b"PING\n");
}

/// The server listens on `server_port`; connections go to `local_port` here.
pub(crate) fn remote_forward(id: &str, server_port: u16, local_port: u16) -> Forward {
    Forward {
        id: id.to_string(),
        name: id.to_string(),
        kind: ForwardKind::Remote,
        local_addr: "127.0.0.1".to_string(),
        local_port,
        remote_host: "localhost".to_string(),
        remote_port: server_port,
    }
}

pub(crate) struct RemoteTunnel {
    pub(crate) manager: Arc<TunnelManager>,
    pub(crate) chans: TunnelSinkChannels,
    _dir: tempfile::TempDir,
}

pub(crate) fn start_remote_tunnel(
    port: u16,
    dir: tempfile::TempDir,
    forwards: Vec<Forward>,
) -> RemoteTunnel {
    seed_trusted(dir.path(), port);
    let manager = tunnel_manager_with(dir.path());
    let (sink, prompter, chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(port, forwards, None),
        sink,
        prompter,
    );
    RemoteTunnel {
        manager,
        chans,
        _dir: dir,
    }
}
