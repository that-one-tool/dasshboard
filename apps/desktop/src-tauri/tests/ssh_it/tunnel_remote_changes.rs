use crate::support::{
    await_listening, await_no_tunnels, echo_forward, free_local_port, recv_timeout, remote_forward,
    spawn_echo_service, spawn_remote_test_server, start_remote_tunnel,
};
use dasshboard_lib::tunnel::{ForwardStatus, TunnelStatus};
use std::time::Duration;
use tokio::sync::mpsc;

/// Ending a tunnel doesn't wait on the server to cancel each remote forward:
/// closing the connection ends its listens anyway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_tunnel_does_not_wait_on_an_unresponsive_server() {
    let echo_port = spawn_echo_service().await;
    let (first, second) = (free_local_port().await, free_local_port().await);
    let port = spawn_remote_test_server(|s| s.stall_cancel = true).await;
    let mut tunnel = start_remote_tunnel(
        port,
        tempfile::tempdir().unwrap(),
        vec![
            remote_forward("r1", first, echo_port),
            remote_forward("r2", second, echo_port),
        ],
    );
    await_listening(&mut tunnel.chans.status_rx).await;

    let started = std::time::Instant::now();
    tunnel.manager.stop_tunnel("t1").await;
    await_no_tunnels(&tunnel.manager).await;
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "stop took {:?}",
        started.elapsed()
    );
}

/// A stop isn't held up by a forward change still waiting on the server (a
/// cancel or listen can take up to its 10 s timeout).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_does_not_wait_behind_a_pending_forward_change() {
    let echo_port = spawn_echo_service().await;
    let (first, second) = (free_local_port().await, free_local_port().await);
    let port = spawn_remote_test_server(|s| s.stall_cancel = true).await;
    let mut tunnel = start_remote_tunnel(
        port,
        tempfile::tempdir().unwrap(),
        vec![
            remote_forward("r1", first, echo_port),
            remote_forward("r2", second, echo_port),
        ],
    );
    await_listening(&mut tunnel.chans.status_rx).await;
    tunnel.manager.remove_forward("t1", "r2".to_string()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let started = std::time::Instant::now();
    tunnel.manager.stop_tunnel("t1").await;
    await_no_tunnels(&tunnel.manager).await;
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "stop took {:?}",
        started.elapsed()
    );
}

/// The forwards of the next `Listening` status within `limit`, skipping any
/// other status; `None` when none arrives in time.
async fn next_listening_within(
    status_rx: &mut mpsc::UnboundedReceiver<(TunnelStatus, Vec<ForwardStatus>)>,
    limit: Duration,
) -> Option<Vec<ForwardStatus>> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match recv_timeout(status_rx, left).await? {
            (TunnelStatus::Listening, forwards) => return Some(forwards),
            _ => continue,
        }
    }
}

fn bound_ids(forwards: &[ForwardStatus]) -> Vec<(&str, bool)> {
    forwards
        .iter()
        .map(|f| (f.forward_id.as_str(), f.bound))
        .collect()
}

/// A server slow to cancel a removed remote forward doesn't hold up the
/// tunnel's next change: a local forward added meanwhile binds right away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_does_not_wait_behind_a_slow_remote_cancel() {
    let echo_port = spawn_echo_service().await;
    let (local_port, server_port, added_port) = (
        free_local_port().await,
        free_local_port().await,
        free_local_port().await,
    );
    let port = spawn_remote_test_server(|s| s.stall_cancel = true).await;
    let mut tunnel = start_remote_tunnel(
        port,
        tempfile::tempdir().unwrap(),
        vec![
            echo_forward("f1", local_port),
            remote_forward("r1", server_port, echo_port),
        ],
    );
    await_listening(&mut tunnel.chans.status_rx).await;

    tunnel.manager.remove_forward("t1", "r1".to_string()).await;
    let removed = next_listening_within(&mut tunnel.chans.status_rx, Duration::from_secs(3))
        .await
        .expect("the removal must be reported without waiting on the server");
    assert_eq!(bound_ids(&removed), [("f1", true)]);
    assert!(
        tunnel
            .manager
            .add_forward("t1", echo_forward("f2", added_port))
            .await
    );
    let added = next_listening_within(&mut tunnel.chans.status_rx, Duration::from_secs(3))
        .await
        .expect("the add must not wait on the server");
    assert_eq!(bound_ids(&added), [("f1", true), ("f2", true)]);
    tunnel.manager.stop_tunnel("t1").await;
}

/// While the server has yet to answer a remote forward's listen, the forward
/// is left out of `Listening` (still starting) and other changes go ahead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_does_not_wait_behind_a_slow_remote_listen() {
    let (local_port, server_port, added_port) = (
        free_local_port().await,
        free_local_port().await,
        free_local_port().await,
    );
    let port = spawn_remote_test_server(|s| s.stall_listen = true).await;
    let mut tunnel = start_remote_tunnel(
        port,
        tempfile::tempdir().unwrap(),
        vec![echo_forward("f1", local_port)],
    );
    await_listening(&mut tunnel.chans.status_rx).await;

    assert!(
        tunnel
            .manager
            .add_forward("t1", remote_forward("r1", server_port, 9))
            .await
    );
    assert!(
        tunnel
            .manager
            .add_forward("t1", echo_forward("f2", added_port))
            .await
    );
    let mut latest = None;
    while let Some(forwards) =
        next_listening_within(&mut tunnel.chans.status_rx, Duration::from_secs(3)).await
    {
        let done = forwards.iter().any(|f| f.forward_id == "f2");
        latest = Some(forwards);
        if done {
            break;
        }
    }
    let latest = latest.expect("the changes must not wait on the server");
    assert_eq!(bound_ids(&latest), [("f1", true), ("f2", true)]);
    // Still starting, so a reloaded frontend sees it as asked for.
    assert_eq!(tunnel.manager.list()[0].forward_ids, ["f1", "r1", "f2"]);
    tunnel.manager.stop_tunnel("t1").await;
}
