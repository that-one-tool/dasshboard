use crate::support::{
    assert_echoes_within, await_listening, await_no_tunnels, connect_local, echo_forward,
    free_local_port, jump_hop, new_tunnel_manager, new_tunnel_sink, recv_timeout, seed_trusted,
    server_config, spawn_narrow_window_server, spawn_server, spawn_tunnel_via, tunnel_manager_with,
    tunnel_params, Progress, TestServer, STUCK, TEST_PASSWORD,
};
use dasshboard_lib::tunnel::{TunnelManager, TunnelStatus};
use russh::server;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

/// Start a one-forward echo tunnel whose connections' clients may fall
/// `backlog_limit` bytes behind and then stall for `stall`; returns the manager
/// (to stop it) and the local port.
async fn start_echo_tunnel_with_backlog(
    dir: &std::path::Path,
    backlog_limit: usize,
    stall: Duration,
) -> (Arc<TunnelManager>, u16) {
    let port = spawn_narrow_window_server(TestServer::new(TEST_PASSWORD)).await;
    seed_trusted(dir, port);
    let manager = Arc::new(
        new_tunnel_manager(dir)
            .with_backlog_limit(backlog_limit)
            .with_stall_timeout(stall),
    );
    let local_port = free_local_port().await;
    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(port, vec![echo_forward("f1", local_port)], None),
        sink,
        prompter,
    );
    await_listening(&mut chans.status_rx).await;
    (manager, local_port)
}

/// russh blocks its whole connection while one channel's reader is full, so a
/// local client that paused reading used to freeze every connection of the
/// tunnel. Its data now waits in its own backlog: the connection keeps
/// flowing, so the paused client's whole upload goes through, the others echo,
/// and the paused client still gets every byte once it reads again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_pauses_reading_does_not_hold_up_the_tunnel() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const FLOOD: usize = 24 << 20;
    const CHUNK: usize = 64 * 1024;

    let dir = tempfile::tempdir().unwrap();
    // A stall timeout far past `STUCK`: a tunnel that froze must stay frozen
    // for the whole test, not recover by cutting the paused client.
    let (manager, local_port) =
        start_echo_tunnel_with_backlog(dir.path(), 64 << 20, 5 * STUCK).await;

    // Far more than russh's and the sockets' buffers hold, never read back
    // yet: a frozen tunnel would stop taking the upload before its end.
    let paused = connect_local(local_port).await;
    let (mut paused_rd, mut paused_wr) = paused.into_split();
    let uploaded = Progress::start();
    let upload = async {
        for chunk in vec![0u8; FLOOD].chunks(CHUNK) {
            paused_wr.write_all(chunk).await.unwrap();
            uploaded.add(chunk.len());
        }
    };
    if tokio::time::timeout(STUCK, upload).await.is_err() {
        // Counted as the local socket took it: includes the kernel buffers
        // between the client and the tunnel.
        let report = stall_report(&manager, local_port, "uploaded", &uploaded, FLOOD).await;
        panic!("the tunnel stopped taking the paused client's upload: {report}");
    }

    // The flood's echo may still be queued ahead of this one.
    let mut other = connect_local(local_port).await;
    assert_echoes_within(&mut other, STUCK).await;

    let received = Progress::start();
    let read_back = async {
        let mut buf = vec![0u8; CHUNK];
        while received.done() < FLOOD {
            let read = paused_rd.read(&mut buf).await.unwrap();
            assert_ne!(read, 0, "the paused client's connection ended early");
            received.add(read);
        }
    };
    if tokio::time::timeout(STUCK, read_back).await.is_err() {
        let report = stall_report(&manager, local_port, "received", &received, FLOOD).await;
        panic!("the paused client stopped getting its data back: {report}");
    }
    assert_eq!(received.done(), FLOOD, "more came back than was sent");
    manager.stop_tunnel("t1").await;
}

/// What a stalled backlog test saw, for a failure that only happens on CI:
/// how far the stalled transfer got and when it last moved, whether the
/// tunnel still carries a new connection (one frozen connection vs. the whole
/// SSH connection), and the tunnel as the manager lists it.
async fn stall_report(
    manager: &TunnelManager,
    local_port: u16,
    what: &str,
    progress: &Progress,
    total: usize,
) -> String {
    let fresh_echoes = probe_echo(local_port, Duration::from_secs(10)).await;
    format!(
        "{what} {} of {total} bytes, last moving at {:?} of {STUCK:?}; \
         a new connection echoes: {fresh_echoes}; tunnels: {:?}",
        progress.done(),
        progress.last_move(),
        manager.list()
    )
}

/// Whether a new connection to `port` echoes a line within `limit`.
async fn probe_echo(port: u16, limit: Duration) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let probe = async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        stream.write_all(b"PROBE\n").await.ok()?;
        let mut reply = [0u8; 6];
        stream.read_exact(&mut reply).await.ok()?;
        Some(&reply == b"PROBE\n")
    };
    matches!(tokio::time::timeout(limit, probe).await, Ok(Some(true)))
}

/// A client that falls further behind than the backlog limit and then stops
/// reading is cut off, and only it: the tunnel's other connections flow again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_too_far_behind_is_closed_alone() {
    use tokio::io::AsyncWriteExt;

    let dir = tempfile::tempdir().unwrap();
    let (manager, local_port) =
        start_echo_tunnel_with_backlog(dir.path(), 1 << 20, Duration::from_secs(1)).await;

    // Flood the echo and never read it back, keeping the socket open.
    let mut stalled = connect_local(local_port).await;
    // Until a write fails: Windows takes one huge write whole, so a fixed
    // amount can all be sent before the connection is closed.
    let flood = tokio::spawn(async move {
        let chunk = vec![0u8; FLOOD_CHUNK];
        while stalled.write_all(&chunk).await.is_ok() {}
    });

    tokio::time::timeout(STUCK, flood)
        .await
        .expect("the stalled client must be cut off")
        .unwrap();
    let mut other = connect_local(local_port).await;
    assert_echoes_within(&mut other, STUCK).await;
    manager.stop_tunnel("t1").await;
}

/// A server that stopped reading its socket.
async fn spawn_frozen_server(frozen: mpsc::UnboundedSender<()>) -> u16 {
    let server = TestServer {
        stall_reads: true,
        frozen: Some(frozen),
        ..TestServer::new(TEST_PASSWORD)
    };
    spawn_server(server, wide_window_config()).await
}

/// A jump host that stops reading once the tunnel's traffic is flowing.
async fn spawn_frozen_jump_server(frozen: mpsc::UnboundedSender<()>) -> u16 {
    let jump = TestServer {
        bridge_direct_tcpip: true,
        stall_jump_after: Some(1 << 20),
        frozen: Some(frozen),
        ..TestServer::new(TEST_PASSWORD)
    };
    spawn_server(jump, wide_window_config()).await
}

/// A window wide enough that a client fills the socket buffers instead of
/// waiting on a window adjust.
fn wide_window_config() -> server::Config {
    server::Config {
        window_size: 64 << 20,
        ..server_config(Duration::from_secs(30))
    }
}

const FLOOD_CHUNK: usize = 64 << 10;

/// Write to `client` until it fails, counting the bytes it took so far.
fn spawn_flood(mut client: TcpStream) -> Arc<AtomicUsize> {
    use tokio::io::AsyncWriteExt;

    let written = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&written);
    tokio::spawn(async move {
        let chunk = vec![0u8; FLOOD_CHUNK];
        while client.write_all(&chunk).await.is_ok() {
            counter.fetch_add(FLOOD_CHUNK, Ordering::Relaxed);
        }
    });
    written
}

/// Wait until the server froze and the flood stopped moving: the client's
/// outbound path is full, so any goodbye has to queue.
async fn await_backed_up(frozen: &mut mpsc::UnboundedReceiver<()>, written: &AtomicUsize) {
    let patience = Duration::from_secs(10);
    recv_timeout(frozen, patience)
        .await
        .expect("the server never stopped reading");
    tokio::time::timeout(patience, await_still(written))
        .await
        .expect("the flood never backed up");
}

/// Return once `counter` stayed put for a while.
async fn await_still(counter: &AtomicUsize) {
    let mut last = counter.load(Ordering::Relaxed);
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let now = counter.load(Ordering::Relaxed);
        if now == last {
            return;
        }
        last = now;
    }
}

/// Flood a tunnel to `target_port` (through `jump_port` if any) until its
/// stalled server, told on `frozen`, backs it up; stopping it must still end it.
async fn assert_stopping_a_backed_up_tunnel_ends_it(
    dir: &std::path::Path,
    target_port: u16,
    jump_port: Option<u16>,
    mut frozen: mpsc::UnboundedReceiver<()>,
) {
    std::iter::once(target_port)
        .chain(jump_port)
        .for_each(|port| seed_trusted(dir, port));
    let manager = tunnel_manager_with(dir);
    let local_port = free_local_port().await;
    let jump = jump_port.map(|port| jump_hop(port, TEST_PASSWORD));
    let mut chans = spawn_tunnel_via(&manager, target_port, jump, echo_forward("f1", local_port));
    await_listening(&mut chans.status_rx).await;
    let written = spawn_flood(connect_local(local_port).await);
    await_backed_up(&mut frozen, &written).await;
    manager.stop_tunnel("t1").await;
    let (status, _) = recv_timeout(&mut chans.status_rx, Duration::from_secs(3))
        .await
        .expect("the stopped tunnel must end");
    assert_eq!(status, TunnelStatus::Disconnected);
    await_no_tunnels(&manager).await;
}

/// russh's disconnect only queues behind the data the stuck connection could
/// not send: the tunnel's teardown must not wait on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_tunnel_whose_server_stopped_reading_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let (frozen_tx, frozen) = mpsc::unbounded_channel();
    let port = spawn_frozen_server(frozen_tx).await;
    assert_stopping_a_backed_up_tunnel_ends_it(dir.path(), port, None, frozen).await;
}

/// A jump host that stopped reading: the target's and the jump host's
/// goodbyes queue behind the data it won't take. Stopping the tunnel must not
/// wait on either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_tunnel_whose_jump_host_stopped_reading_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_server(TestServer::new(TEST_PASSWORD), wide_window_config()).await;
    let (frozen_tx, frozen) = mpsc::unbounded_channel();
    let jump_port = Some(spawn_frozen_jump_server(frozen_tx).await);
    assert_stopping_a_backed_up_tunnel_ends_it(dir.path(), target_port, jump_port, frozen).await;
}
