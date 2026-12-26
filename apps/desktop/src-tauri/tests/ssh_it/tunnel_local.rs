use crate::support::{
    assert_echoes, await_listening, await_no_tunnels, connect_local, connector_with, echo_forward,
    free_local_port, new_tunnel_sink, recv_timeout, seed_trusted, spawn_dropping_server,
    spawn_test_server, tunnel_manager_with, tunnel_params, TEST_PASSWORD,
};
use dasshboard_lib::device::{Forward, ForwardKind};
use dasshboard_lib::tunnel::{TunnelManager, TunnelStatus};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

/* ------------------------------------------------------------------------- *
 * Tunnels (local port-forwarding) — end-to-end round trip + cleanup
 * ------------------------------------------------------------------------- */

/// A tunnel binds a local listener and round-trips bytes to the SSH server over
/// a `direct-tcpip` channel; stopping it releases the listener and leaves no
/// tracked tunnel. The in-process server echoes channel data, so writing to the
/// local port and reading it back proves the whole forward path works.
/// With keepalive off nothing probes the link, but a transport the server
/// closed must still end the tunnel (as an error) instead of showing Listening.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tunnel_reports_a_lost_connection_without_keepalive() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_dropping_server(TEST_PASSWORD, Duration::from_millis(300)).await;
    seed_trusted(dir.path(), port);
    let manager = tunnel_manager_with(dir.path());
    let local_port = free_local_port().await;

    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(
            port,
            vec![Forward {
                id: "f1".to_string(),
                name: "echo".to_string(),
                kind: ForwardKind::Local,
                local_addr: "127.0.0.1".to_string(),
                local_port,
                remote_host: "127.0.0.1".to_string(),
                remote_port: 9,
            }],
            None,
        ),
        sink,
        prompter,
    );
    await_listening(&mut chans.status_rx).await;

    let (status, _) = recv_timeout(&mut chans.status_rx, Duration::from_secs(5))
        .await
        .expect("the tunnel must notice the lost connection");
    assert_eq!(status, TunnelStatus::Error);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tunnel_forwards_bytes_and_cleans_up() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    // Pre-trust the host key so the tunnel doesn't block on a TOFU prompt.
    seed_trusted(dir.path(), port);
    let manager = tunnel_manager_with(dir.path());

    let local_port = free_local_port().await;
    // The echo server ignores the direct-tcpip target, so any host:port works.
    let forward = echo_forward("f1", local_port);

    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(port, vec![forward], None),
        sink,
        prompter,
    );

    // The forward must bind and the tunnel must report Listening.
    let forwards = await_listening(&mut chans.status_rx).await;
    assert_eq!(forwards.len(), 1);
    assert!(forwards[0].bound, "the forward's local port must bind");
    assert_eq!(manager.tunnel_count(), 1);

    // Connect to the local end, write bytes, and read the echo back through the
    // tunnel — retrying the connect briefly in case accept isn't ready yet.
    let mut stream = None;
    for _ in 0..50 {
        match TcpStream::connect(("127.0.0.1", local_port)).await {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut stream = stream.expect("connect to the tunnel's local port");
    stream.write_all(b"PING\n").await.expect("write to tunnel");

    let mut buf = [0u8; 5];
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut buf))
        .await
        .expect("the tunnel must echo bytes back within 10s");
    assert!(read.is_ok(), "read echoed bytes: {read:?}");
    assert_eq!(&buf, b"PING\n", "the tunnel must round-trip the bytes");

    drop(stream);

    // Stopping the tunnel releases the listener and clears the map entry.
    manager.stop_tunnel("t1").await;
    for _ in 0..50 {
        if manager.tunnel_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        manager.tunnel_count(),
        0,
        "the tunnel entry must be cleaned up"
    );

    // The local port is free again after stop (the listener was released).
    assert!(
        TcpListener::bind(("127.0.0.1", local_port)).await.is_ok(),
        "the local port must be released when the tunnel stops"
    );
}

/// Forwards can be bound and released one at a time on a live tunnel's single
/// SSH connection: each change re-reports the full forward set, `list` mirrors
/// it, and releasing the last bound forward ends the tunnel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tunnel_adds_and_removes_forwards_while_live() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let manager = tunnel_manager_with(dir.path());
    let (first_port, second_port) = (free_local_port().await, free_local_port().await);

    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(port, vec![echo_forward("f1", first_port)], None),
        sink,
        prompter,
    );
    // Even before it has connected, the tunnel reports what it will bind.
    assert_eq!(manager.list()[0].forward_ids, ["f1"]);
    await_listening(&mut chans.status_rx).await;

    assert!(
        manager
            .add_forward("t1", echo_forward("f2", second_port))
            .await
    );
    let forwards = await_listening(&mut chans.status_rx).await;
    let ids: Vec<&str> = forwards.iter().map(|f| f.forward_id.as_str()).collect();
    assert_eq!(ids, ["f1", "f2"]);
    assert!(forwards.iter().all(|f| f.bound));
    assert_eq!(manager.list()[0].forwards.len(), 2);
    assert_eq!(manager.list()[0].forward_ids, ["f1", "f2"]);
    let mut stream = connect_local(second_port).await;
    assert_echoes(&mut stream).await;
    drop(stream);

    manager.remove_forward("t1", "f1".to_string()).await;
    let forwards = await_listening(&mut chans.status_rx).await;
    assert_eq!(forwards.len(), 1);
    assert_eq!(forwards[0].forward_id, "f2");
    assert!(
        TcpListener::bind(("127.0.0.1", first_port)).await.is_ok(),
        "a removed forward's port must be released"
    );

    manager.remove_forward("t1", "f2".to_string()).await;
    let (status, _) = recv_timeout(&mut chans.status_rx, Duration::from_secs(5))
        .await
        .expect("removing the last forward must end the tunnel");
    assert_eq!(status, TunnelStatus::Disconnected);
    await_no_tunnels(&manager).await;
    assert!(
        !manager
            .add_forward("t1", echo_forward("f3", first_port))
            .await
    );
}

/// Shells, tunnels and SFTP share one prompt registry: a tunnel's host-key
/// prompt is answered through the connector.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_host_key_prompt_is_answered_through_the_connector() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let manager = Arc::new(TunnelManager::new(Arc::clone(&ssh)));
    let local_port = free_local_port().await;
    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(port, vec![echo_forward("f1", local_port)], None),
        sink,
        prompter,
    );
    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");

    assert!(ssh.prompts().respond_host_key(&prompt.prompt_id, true));

    await_listening(&mut chans.status_rx).await;
    manager.stop_tunnel("t1").await;
}

/// A tunnel whose only forward cannot bind its local port (already in use) ends
/// with an error and leaves nothing tracked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tunnel_bind_failure_errors_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let manager = tunnel_manager_with(dir.path());

    // Hold a listener on the local port so the tunnel's bind fails.
    let occupied = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let local_port = occupied.local_addr().unwrap().port();

    let forward = Forward {
        id: "f1".to_string(),
        name: "echo".to_string(),
        kind: ForwardKind::Local,
        local_addr: "127.0.0.1".to_string(),
        local_port,
        remote_host: "127.0.0.1".to_string(),
        remote_port: 9,
    };

    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(port, vec![forward], None),
        sink,
        prompter,
    );

    // With no forward able to bind, the tunnel settles on Error, not Listening.
    let mut saw_error = false;
    for _ in 0..10 {
        let (status, _) = recv_timeout(&mut chans.status_rx, Duration::from_secs(10))
            .await
            .expect("a tunnel status");
        match status {
            TunnelStatus::Connecting => continue,
            TunnelStatus::Error => {
                saw_error = true;
                break;
            }
            other => panic!("expected Error when no forward binds, got {other:?}"),
        }
    }
    assert!(
        saw_error,
        "a tunnel that binds nothing must surface an error"
    );
    // A local port in use won't free itself: not worth reconnecting.
    assert_eq!(chans.code_rx.try_recv().unwrap(), "TunnelBind");

    for _ in 0..50 {
        if manager.tunnel_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(manager.tunnel_count(), 0, "a failed tunnel must not leak");
    drop(occupied);
}
