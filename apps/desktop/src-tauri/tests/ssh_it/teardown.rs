use crate::support::{
    await_session_count, await_settled, connector_with, jump_hop, local_target, new_prompter,
    new_session, new_sink, password_creds, pw_params, read_until_marker, recv_timeout,
    seed_trusted, server_config, spawn_error_reporting_server, spawn_server, spawn_stalled_server,
    spawn_stray_channel_server, spawn_test_server, TestServer, TEST_PASSWORD,
};
use dasshboard_lib::session::{spawn_shell, test_connection, ConnectParams};
use dasshboard_lib::session_registry::SessionRegistry;
use dasshboard_lib::session_sink::SessionStatus;
use dasshboard_lib::ssh::params::AuthCredentials;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Wait for the shell's first echo. `Connected` comes before the shell channel
/// is open, and a server reply that reaches a socket the client already closed
/// resets the connection (Windows reports it to the server).
async fn await_shell(registry: &SessionRegistry, output: &mut mpsc::UnboundedReceiver<Vec<u8>>) {
    registry.write_stdin("s1", b"ping\n".to_vec()).await;
    let seen = read_until_marker(output, b"ping\n").await;
    assert_eq!(seen, b"ping\n", "the shell never echoed");
}

/// App-close: `disconnect_all` must gracefully close every live
/// session and settle `session_count()` back to 0. Brings up 3 concurrent live
/// sessions, calls `disconnect_all`, and asserts nothing is left tracked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disconnect_all_closes_every_session() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let mut kept = Vec::new();
    for i in 0..3 {
        let (sink, prompter, mut chans) = new_sink();
        spawn_shell(
            &registry,
            &ssh,
            new_session(&format!("s{i}"), sink),
            pw_params(port),
            prompter,
        );
        let (status, message) = await_settled(&mut chans.status_rx).await;
        assert_eq!(status, SessionStatus::Connected, "message={message:?}");
        kept.push(chans); // keep the sink receivers alive for the session's lifetime
    }
    assert_eq!(registry.session_count(), 3);

    registry.disconnect_all().await;

    assert_eq!(
        registry.session_count(),
        0,
        "disconnect_all must gracefully close every session"
    );
}

/// A server can't park channels on us that we never asked for (each would
/// hold memory for the connection's lifetime).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channels_the_client_never_asked_for_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut probes) = spawn_stray_channel_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    for _ in 0..5 {
        let (kind, accepted) = recv_timeout(&mut probes, Duration::from_secs(5))
            .await
            .expect("a probe report");
        assert!(!accepted, "a stray {kind} channel was accepted");
    }

    registry.disconnect("s1");
    await_session_count(&registry, 0).await;
}

/// A disconnect must not wait behind writes the server stopped taking. It
/// used to queue after them, so with the queue full it never got in and app
/// quit hung.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_is_not_stuck_behind_a_stalled_write() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_stalled_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    // Far more than the window and the write queue hold.
    let writer = Arc::clone(&registry);
    tokio::spawn(async move {
        for _ in 0..400 {
            writer.write_stdin("s1", vec![b'x'; 1024]).await;
        }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    registry.disconnect("s1");
    let (final_status, _) = await_settled(&mut chans.status_rx).await;
    assert_eq!(final_status, SessionStatus::Disconnected);
    await_session_count(&registry, 0).await;
}

/// A disconnect ends the SSH connection with a real SSH disconnect, so the
/// server sees a clean goodbye rather than a dropped socket (an error).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnect_closes_the_connection_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut errors) = spawn_error_reporting_server(TEST_PASSWORD, false).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    await_shell(&registry, &mut chans.data_rx).await;

    registry.disconnect("s1");
    await_session_count(&registry, 0).await;

    let error = recv_timeout(&mut errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the server saw the connection drop");
}

/// Through a jump host, both the target's connection and the jump host's are
/// closed cleanly: the target's disconnect gets through before the jump's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnect_closes_the_target_and_jump_host_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (target_port, mut target_errors) = spawn_error_reporting_server(TEST_PASSWORD, false).await;
    let (jump_port, mut jump_errors) = spawn_error_reporting_server(TEST_PASSWORD, true).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    let jump = jump_hop(jump_port, TEST_PASSWORD);
    let params = ConnectParams {
        target: local_target(target_port, password_creds(), Some(jump)),
        ..pw_params(target_port)
    };
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    await_shell(&registry, &mut chans.data_rx).await;

    registry.disconnect("s1");
    await_session_count(&registry, 0).await;

    let error = recv_timeout(&mut jump_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the jump host saw the connection drop");
    let error = recv_timeout(&mut target_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the target saw the connection drop");
}

/// The jump host's close of the target's channel is its last word on it: a
/// client that leaves earlier resets the connection when that close arrives.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnect_waits_for_the_jump_host_to_close_the_channel() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let (probe, mut still_connected) = mpsc::unbounded_channel();
    let (errors, mut jump_errors) = mpsc::unbounded_channel();
    let jump_server = TestServer {
        bridge_direct_tcpip: true,
        jump_close_probe: Some(probe),
        session_errors: Some(errors),
        ..TestServer::new(TEST_PASSWORD)
    };
    let jump_port = spawn_server(jump_server, server_config(Duration::from_secs(30))).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    let jump = jump_hop(jump_port, TEST_PASSWORD);
    let params = ConnectParams {
        target: local_target(target_port, password_creds(), Some(jump)),
        ..pw_params(target_port)
    };
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    await_shell(&registry, &mut chans.data_rx).await;

    registry.disconnect("s1");

    let connected = recv_timeout(&mut still_connected, Duration::from_secs(5)).await;
    assert_eq!(connected, Some(true), "the client left before the close");
    let error = recv_timeout(&mut jump_errors, Duration::from_millis(500)).await;
    assert_eq!(error, None, "the jump host saw the connection drop");
}

/// A jump host that never closes the target's channel is given up on: an
/// abandoned connect must not leave its connection open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_abandoned_connect_leaves_a_jump_host_that_keeps_the_channel() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let (gone, mut jump_connection_ended) = mpsc::unbounded_channel();
    let jump_server = TestServer {
        bridge_direct_tcpip: true,
        jump_keeps_channel: Some(gone),
        ..TestServer::new(TEST_PASSWORD)
    };
    // Far past the wait below, so the server's own timeout cannot end it.
    let jump_port = spawn_server(jump_server, server_config(Duration::from_secs(120))).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (prompter, _prompts) = new_prompter();
    let jump = Some(jump_hop(jump_port, TEST_PASSWORD));
    let wrong_creds = AuthCredentials::Password("wrong".to_string());

    let target = local_target(target_port, wrong_creds, jump);
    let outcome = test_connection(&ssh, target, prompter).await;

    assert!(outcome.is_err(), "the target login must fail");
    let ended = recv_timeout(&mut jump_connection_ended, Duration::from_secs(20)).await;
    assert_eq!(ended, Some(()), "the jump connection was left open");
}

/// Rapid connect/disconnect churn must not leak tasks or
/// map entries. Sessions are spawned and torn down at every handshake stage —
/// disconnected immediately (mid-handshake, before the task even runs
/// `establish`), and in a different order than they were spawned — many times
/// over. Session ids are unique (matching production's per-connect `Uuid`).
/// After the storm settles, `session_count()` must be exactly 0: every task,
/// however it was interrupted, removed its own entry (single-owner cleanup).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_disconnect_churn_leaks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let mut id = 0u32;
    let mut next_id = || {
        id += 1;
        format!("churn-{id}")
    };

    // Round A — mid-handshake churn: spawn and immediately disconnect without
    // ever awaiting a status. The Disconnect is queued on the control channel
    // before (or racing) the task's first poll, so `run_session`'s biased
    // `select!` aborts the handshake and the task self-cleans.
    for _ in 0..40 {
        let (sink, prompter, _chans) = new_sink();
        let sid = next_id();
        spawn_shell(
            &registry,
            &ssh,
            new_session(&sid, sink),
            pw_params(port),
            prompter,
        );
        registry.disconnect(&sid);
    }

    // Round B — out-of-order churn: spawn a batch all at once, keep the sinks
    // alive, then disconnect them in reverse order (not spawn order).
    let mut batch = Vec::new();
    for _ in 0..12 {
        let (sink, prompter, chans) = new_sink();
        let sid = next_id();
        spawn_shell(
            &registry,
            &ssh,
            new_session(&sid, sink),
            pw_params(port),
            prompter,
        );
        batch.push((sid, chans));
    }
    for (sid, _chans) in batch.iter().rev() {
        registry.disconnect(sid);
    }
    drop(batch);

    // Round C — churn on fully-established sessions torn down out of order:
    // let a few reach Connected, then disconnect them middle-first.
    let mut live = Vec::new();
    for _ in 0..4 {
        let (sink, prompter, mut chans) = new_sink();
        let sid = next_id();
        spawn_shell(
            &registry,
            &ssh,
            new_session(&sid, sink),
            pw_params(port),
            prompter,
        );
        let (status, message) = await_settled(&mut chans.status_rx).await;
        assert_eq!(
            status,
            SessionStatus::Connected,
            "churn session {sid} failed to connect: {message:?}"
        );
        live.push(sid);
    }
    for idx in [1usize, 3, 0, 2] {
        registry.disconnect(&live[idx]);
    }

    // After all churn, nothing may remain: no leaked task holds a map entry.
    await_session_count(&registry, 0).await;
    assert_eq!(
        registry.session_count(),
        0,
        "connect/disconnect churn must leave zero live sessions"
    );
}
