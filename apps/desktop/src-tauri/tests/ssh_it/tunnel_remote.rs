use crate::support::{
    assert_echoes, await_listening, await_no_tunnels, connect_local, connector_with, echo_forward,
    free_local_port, jump_hop, new_session, new_sink, new_tunnel_sink, pw_params, recv_timeout,
    remote_forward, seed_trusted, spawn_echo_service, spawn_jump_server, spawn_remote_test_server,
    spawn_test_server, start_remote_tunnel, tunnel_manager_with, tunnel_params, RemoteTunnel,
    TEST_PASSWORD,
};
use dasshboard_lib::device::Forward;
use dasshboard_lib::session::spawn_shell;
use dasshboard_lib::session_registry::SessionRegistry;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/* ------------------------------------------------------------------------- *
 * Remote forwards (`ssh -R`)
 * ------------------------------------------------------------------------- */

async fn remote_tunnel(forwards: Vec<Forward>) -> RemoteTunnel {
    let port = spawn_test_server(TEST_PASSWORD).await;
    start_remote_tunnel(port, tempfile::tempdir().unwrap(), forwards)
}

/// Wait until nothing accepts on `port` any more.
async fn await_port_closed(port: u16) {
    for _ in 0..50 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("port {port} must stop accepting");
}

/// A connection to the server's port reaches the local service through the
/// tunnel; stopping the tunnel ends the server's listen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_forward_carries_server_connections_to_the_local_target() {
    let echo_port = spawn_echo_service().await;
    let server_port = free_local_port().await;
    let mut tunnel = remote_tunnel(vec![remote_forward("r1", server_port, echo_port)]).await;

    let forwards = await_listening(&mut tunnel.chans.status_rx).await;
    assert!(forwards[0].bound, "the server must grant the listen");
    assert_eq!(forwards[0].remote_port, server_port);
    let mut stream = connect_local(server_port).await;
    assert_echoes(&mut stream).await;
    drop(stream);

    tunnel.manager.stop_tunnel("t1").await;
    await_no_tunnels(&tunnel.manager).await;
    await_port_closed(server_port).await;
}

/// A local target that refuses the connection: the server's client sees its
/// connection closed, and the forward keeps serving.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_forward_to_a_closed_local_target_drops_the_connection() {
    use tokio::io::AsyncReadExt;

    let closed_port = free_local_port().await;
    let server_port = free_local_port().await;
    let mut tunnel = remote_tunnel(vec![remote_forward("r1", server_port, closed_port)]).await;
    await_listening(&mut tunnel.chans.status_rx).await;

    let mut stream = connect_local(server_port).await;
    let mut buf = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
        .await
        .expect("the connection must close within 10s");
    assert_eq!(read.unwrap_or(0), 0, "no bytes: the connection is closed");
    assert_eq!(tunnel.manager.tunnel_count(), 1);
}

/// A server that refuses the listen (port taken there) reports the forward
/// unbound; the tunnel's other forwards keep running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_forward_refused_by_the_server_is_reported_unbound() {
    let taken = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let local_port = free_local_port().await;
    let mut tunnel = remote_tunnel(vec![
        echo_forward("f1", local_port),
        remote_forward("r1", taken_port, 9),
    ])
    .await;

    let forwards = await_listening(&mut tunnel.chans.status_rx).await;
    let bound: Vec<(&str, bool)> = forwards
        .iter()
        .map(|f| (f.forward_id.as_str(), f.bound))
        .collect();
    assert_eq!(bound, [("f1", true), ("r1", false)]);
    drop(taken);
}

/// A tunnel whose only forwards are remote ones the server refused ends with
/// an error worth reconnecting: after a network drop the server's stale
/// session often still holds the ports for a while.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_whose_remote_forwards_were_all_refused_may_be_retried() {
    let taken = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let mut tunnel = remote_tunnel(vec![remote_forward("r1", taken_port, 9)]).await;

    let code = recv_timeout(&mut tunnel.chans.code_rx, Duration::from_secs(15))
        .await
        .expect("the tunnel must end on an error");

    assert_eq!(code, "SshConnect");
    drop(taken);
}

/// Removing a remote forward from a live tunnel cancels the server's listen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_a_remote_forward_stops_the_server_listening() {
    let echo_port = spawn_echo_service().await;
    let (local_port, server_port) = (free_local_port().await, free_local_port().await);
    let mut tunnel = remote_tunnel(vec![
        echo_forward("f1", local_port),
        remote_forward("r1", server_port, echo_port),
    ])
    .await;
    await_listening(&mut tunnel.chans.status_rx).await;
    let mut stream = connect_local(server_port).await;
    assert_echoes(&mut stream).await;

    tunnel.manager.remove_forward("t1", "r1".to_string()).await;
    let forwards = await_listening(&mut tunnel.chans.status_rx).await;
    assert_eq!(forwards.len(), 1);
    await_port_closed(server_port).await;
    // Its open connection is closed too, as for a removed local forward.
    let mut buf = [0u8; 1];
    let read = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::io::AsyncReadExt::read(&mut stream, &mut buf),
    )
    .await
    .expect("the open connection must close within 10s");
    assert_eq!(read.unwrap_or(0), 0);
}

/// A listen the server granted after reporting it refused (or past the
/// client's timeout) must not carry connections: the forward reads as not
/// running, so nothing may reach its local target.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_remote_forward_carries_no_connections() {
    use tokio::io::AsyncReadExt;

    let echo_port = spawn_echo_service().await;
    let (local_port, server_port) = (free_local_port().await, free_local_port().await);
    let port = spawn_remote_test_server(|s| s.refuse_remote_listen = true).await;
    let mut tunnel = start_remote_tunnel(
        port,
        tempfile::tempdir().unwrap(),
        vec![
            echo_forward("f1", local_port),
            remote_forward("r1", server_port, echo_port),
        ],
    );
    let forwards = await_listening(&mut tunnel.chans.status_rx).await;
    assert!(!forwards[1].bound);

    let mut stream = connect_local(server_port).await;
    tokio::io::AsyncWriteExt::write_all(&mut stream, b"PING\n")
        .await
        .unwrap();
    let mut buf = [0u8; 5];
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
        .await
        .expect("the connection must close within 10s");
    assert_eq!(
        read.unwrap_or(0),
        0,
        "an unrouted connection must be dropped"
    );
}

/// Only a tunnel routes `forwarded-tcpip` channels: a shell rejects them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_connection_rejects_forwarded_tcpip_channels() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let port = spawn_remote_test_server(|s| s.forward_probe = Some(tx)).await;
    let dir = tempfile::tempdir().unwrap();
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, _chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    let accepted = recv_timeout(&mut rx, Duration::from_secs(10))
        .await
        .expect("the probe must get an answer");
    assert!(!accepted, "a shell must reject a forwarded-tcpip channel");
}

/// A tunnel accepts `forwarded-tcpip` only for the ports its forwards asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_rejects_forwarded_tcpip_for_a_port_no_forward_asked_for() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let echo_port = spawn_echo_service().await;
    let server_port = free_local_port().await;
    let port = spawn_remote_test_server(|s| s.forward_probe = Some(tx)).await;
    let mut tunnel = start_remote_tunnel(
        port,
        tempfile::tempdir().unwrap(),
        vec![remote_forward("r1", server_port, echo_port)],
    );
    await_listening(&mut tunnel.chans.status_rx).await;

    let accepted = recv_timeout(&mut rx, Duration::from_secs(10))
        .await
        .expect("the probe must get an answer");
    assert!(
        !accepted,
        "the port after the granted one was never asked for"
    );
}

/// Through a jump host, the target's connection still routes the server's
/// connections back to the local target.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_forward_works_through_a_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let jump_port = spawn_jump_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let manager = tunnel_manager_with(dir.path());
    let (echo_port, server_port) = (spawn_echo_service().await, free_local_port().await);

    let (sink, prompter, mut chans) = new_tunnel_sink();
    manager.spawn_tunnel(
        "t1".to_string(),
        tunnel_params(
            target_port,
            vec![remote_forward("r1", server_port, echo_port)],
            Some(jump_hop(jump_port, TEST_PASSWORD)),
        ),
        sink,
        prompter,
    );
    assert!(await_listening(&mut chans.status_rx).await[0].bound);
    let mut stream = connect_local(server_port).await;
    assert_echoes(&mut stream).await;
}
