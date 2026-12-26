use crate::support::{
    assert_echoes, await_listening, await_no_tunnels, connect_local, echo_forward, free_local_port,
    jump_hop, recv_timeout, seed_trusted, spawn_error_reporting_server, spawn_jump_server,
    spawn_narrow_window_server, spawn_test_server, spawn_tunnel_via, tunnel_manager_with, Progress,
    TestServer, TunnelSinkChannels, STUCK, TEST_PASSWORD,
};
use dasshboard_lib::device::Forward;
use dasshboard_lib::tunnel::{TunnelManager, TunnelStatus};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

/// Start a one-forward tunnel to `target_port` through the jump host on
/// `jump_port`, authenticating to the jump host with `jump_password`.
fn spawn_jumped_tunnel(
    manager: &Arc<TunnelManager>,
    target_port: u16,
    jump_port: u16,
    jump_password: &str,
    forward: Forward,
) -> TunnelSinkChannels {
    let jump = jump_hop(jump_port, jump_password);
    spawn_tunnel_via(manager, target_port, Some(jump), forward)
}

/// ProxyJump for tunnels: the tunnel's SSH connection to the target rides a
/// `direct-tcpip` channel over the jump host, and forwarded bytes still
/// round-trip through the target (whose echo stands in for the remote service).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tunnel_forwards_bytes_through_a_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let jump_port = spawn_jump_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let manager = tunnel_manager_with(dir.path());
    let local_port = free_local_port().await;

    let mut chans = spawn_jumped_tunnel(
        &manager,
        target_port,
        jump_port,
        TEST_PASSWORD,
        echo_forward("f1", local_port),
    );
    let forwards = await_listening(&mut chans.status_rx).await;
    assert!(forwards[0].bound, "the forward's local port must bind");

    let mut stream = connect_local(local_port).await;
    assert_echoes(&mut stream).await;
    drop(stream);

    manager.stop_tunnel("t1").await;
    await_no_tunnels(&manager).await;
}

/// Through a jump host the target's SSH connection rides a channel of the jump
/// connection: an upload waiting on that channel's window must not stop the
/// target's download, or it fills the jump connection's queue in front of the
/// window adjust the upload waits for. Both servers' windows are narrow, so a
/// freeze can't come from the test servers themselves (see
/// [`spawn_narrow_window_server`]). One connection only: the bridging test
/// server itself freezes under a dozen parallel floods (a real sshd doesn't).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_and_a_download_through_a_jump_host_do_not_freeze_the_tunnel() {
    const CONNECTIONS: usize = 1;
    const FLOOD: usize = 32 << 20;

    let dir = tempfile::tempdir().unwrap();
    let service_port = spawn_flood_service(FLOOD).await;
    let target_port = spawn_narrow_window_server(TestServer {
        bridge_direct_tcpip: true,
        ..TestServer::new(TEST_PASSWORD)
    })
    .await;
    let jump_port = spawn_narrow_window_server(TestServer {
        bridge_direct_tcpip: true,
        ..TestServer::new(TEST_PASSWORD)
    })
    .await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let manager = tunnel_manager_with(dir.path());
    let local_port = free_local_port().await;
    let forward = Forward {
        remote_port: service_port,
        ..echo_forward("f1", local_port)
    };
    let mut chans = spawn_jumped_tunnel(&manager, target_port, jump_port, TEST_PASSWORD, forward);
    await_listening(&mut chans.status_rx).await;

    let received = Arc::new(Progress::start());
    let mut transfers = tokio::task::JoinSet::new();
    for _ in 0..CONNECTIONS {
        let stream = connect_local(local_port).await;
        transfers.spawn(upload_and_download(stream, FLOOD, Arc::clone(&received)));
    }
    if tokio::time::timeout(STUCK, transfers.join_all())
        .await
        .is_err()
    {
        panic!(
            "the jumped tunnel froze: downloaded {} of {} bytes, last moving at {:?}",
            received.done(),
            CONNECTIONS * FLOOD,
            received.last_move()
        );
    }
    manager.stop_tunnel("t1").await;
}

/// Send `size` bytes on `stream` while reading `size` back, counting them.
async fn upload_and_download(stream: TcpStream, size: usize, received: Arc<Progress>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const CHUNK: usize = 64 * 1024;
    let (mut reader, mut writer) = stream.into_split();
    let upload = async {
        for chunk in vec![0u8; size].chunks(CHUNK) {
            writer.write_all(chunk).await.unwrap();
        }
    };
    let download = async {
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0;
        while done < size {
            let read = reader.read(&mut buf).await.unwrap();
            assert_ne!(read, 0, "the connection ended early");
            done += read;
            received.add(read);
        }
    };
    tokio::join!(upload, download);
}

/// Stopping a jumped tunnel mid-download closes the target's connection and
/// the jump host's cleanly: the target's disconnect isn't lost behind the
/// download still arriving for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_jumped_tunnel_mid_download_closes_both_cleanly() {
    use tokio::io::AsyncReadExt;
    let dir = tempfile::tempdir().unwrap();
    let service_port = spawn_flood_service(64 << 20).await;
    let (target_port, mut target_errors) = spawn_error_reporting_server(TEST_PASSWORD, true).await;
    let (jump_port, mut jump_errors) = spawn_error_reporting_server(TEST_PASSWORD, true).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let manager = tunnel_manager_with(dir.path());
    let local_port = free_local_port().await;
    let forward = Forward {
        remote_port: service_port,
        ..echo_forward("f1", local_port)
    };
    let mut chans = spawn_jumped_tunnel(&manager, target_port, jump_port, TEST_PASSWORD, forward);
    await_listening(&mut chans.status_rx).await;
    let mut stream = connect_local(local_port).await;
    stream.read_exact(&mut [0u8; 64 * 1024]).await.unwrap();

    manager.stop_tunnel("t1").await;
    await_no_tunnels(&manager).await;

    let error = recv_timeout(&mut target_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the target saw the connection drop");
    let error = recv_timeout(&mut jump_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the jump host saw the connection drop");
}

/// A jumped tunnel none of whose forwards start still closes the target's
/// connection and the jump host's cleanly before reporting the error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jumped_tunnel_that_binds_nothing_closes_both_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (target_port, mut target_errors) = spawn_error_reporting_server(TEST_PASSWORD, false).await;
    let (jump_port, mut jump_errors) = spawn_error_reporting_server(TEST_PASSWORD, true).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let manager = tunnel_manager_with(dir.path());
    let occupied = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let forward = echo_forward("f1", occupied.local_addr().unwrap().port());
    let mut chans = spawn_jumped_tunnel(&manager, target_port, jump_port, TEST_PASSWORD, forward);

    let (status, _) = recv_timeout(&mut chans.status_rx, Duration::from_secs(10))
        .await
        .expect("a tunnel status");
    let status = match status {
        TunnelStatus::Connecting => {
            recv_timeout(&mut chans.status_rx, Duration::from_secs(10))
                .await
                .expect("a tunnel status")
                .0
        }
        other => other,
    };
    assert_eq!(status, TunnelStatus::Error);
    await_no_tunnels(&manager).await;

    let error = recv_timeout(&mut target_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the target saw the connection drop");
    let error = recv_timeout(&mut jump_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the jump host saw the connection drop");
}

/// A local TCP service that sends each connection `size` bytes while
/// discarding whatever it receives; returns its port.
async fn spawn_flood_service(size: usize) -> u16 {
    use tokio::io::AsyncWriteExt;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (mut reader, mut writer) = tcp.into_split();
            tokio::spawn(async move { tokio::io::copy(&mut reader, &mut tokio::io::sink()).await });
            tokio::spawn(async move { writer.write_all(&vec![7u8; size]).await });
        }
    });
    port
}

/// A jump-host auth failure ends the tunnel with an error naming the jump host,
/// which also proves the tunnel really went through it (the target's own
/// credentials are correct).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tunnel_jump_host_auth_failure_is_attributed_to_the_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let jump_port = spawn_jump_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let manager = tunnel_manager_with(dir.path());
    let local_port = free_local_port().await;

    let mut chans = spawn_jumped_tunnel(
        &manager,
        target_port,
        jump_port,
        "wrong",
        echo_forward("f1", local_port),
    );
    loop {
        let (status, _) = recv_timeout(&mut chans.status_rx, Duration::from_secs(10))
            .await
            .expect("a tunnel status within 10s");
        let message = chans.message_rx.recv().await.flatten().unwrap_or_default();
        if status == TunnelStatus::Connecting {
            continue;
        }
        assert_eq!(status, TunnelStatus::Error);
        assert!(
            message.contains("jump host"),
            "error should name the jump host, got: {message}"
        );
        break;
    }
    await_no_tunnels(&manager).await;
}
