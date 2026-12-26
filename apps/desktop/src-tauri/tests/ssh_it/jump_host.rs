use crate::support::{
    await_settled, connector_with, jump_hop, local_target, new_prompter, new_session, new_sink,
    password_creds, pw_params, recv_timeout, seed_trusted, spawn_jump_server, spawn_test_server,
    TEST_PASSWORD,
};
use dasshboard_lib::session::{spawn_shell, test_connection, ConnectParams};
use dasshboard_lib::session_registry::SessionRegistry;
use dasshboard_lib::session_sink::SessionStatus;
use std::sync::Arc;
use std::time::Duration;

/// ProxyJump: connect to a target through a jump host and prove the PTY works
/// end-to-end over the jumped connection. The jump server bridges its
/// `direct-tcpip` channel to the target server's real port, so the client runs a
/// full SSH handshake with the *target* over the channel — exactly the
/// production path. Both hosts share the test host key, so both ports must be
/// pre-trusted (known-hosts is keyed by host:port).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connects_to_target_through_a_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let jump_port = spawn_jump_server(TEST_PASSWORD).await;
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
    assert_eq!(
        status,
        SessionStatus::Connected,
        "expected a connected session through the jump host, message={message:?}"
    );

    registry.write_stdin("s1", b"hello\n".to_vec()).await;

    let mut seen = Vec::new();
    for _ in 0..50 {
        match recv_timeout(&mut chans.data_rx, Duration::from_secs(5)).await {
            Some(chunk) => {
                seen.extend_from_slice(&chunk);
                if seen.windows(5).any(|w| w == b"hello") {
                    break;
                }
            }
            None => break,
        }
    }
    assert!(
        seen.windows(5).any(|w| w == b"hello"),
        "expected the target PTY to echo 'hello' through the jump host, saw {:?}",
        String::from_utf8_lossy(&seen)
    );

    registry.disconnect("s1");
    let (final_status, _) = await_settled(&mut chans.status_rx).await;
    assert_eq!(final_status, SessionStatus::Disconnected);
    for _ in 0..50 {
        if registry.session_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        registry.session_count(),
        0,
        "session entry must be cleaned up"
    );
}

/// A jump-host auth failure must be attributed to the jump host, not the target
/// — otherwise the user checks the wrong device's stored credentials. The jump
/// creds are wrong; the target creds are correct, so only hop 1 fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jump_host_auth_failure_is_attributed_to_the_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let jump_port = spawn_jump_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    // The target's credentials are correct.
    let jump = jump_hop(jump_port, "wrong-jump-password");
    let params = ConnectParams {
        target: local_target(target_port, password_creds(), Some(jump)),
        ..pw_params(target_port)
    };
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Error);
    let message = message.unwrap_or_default();
    assert!(
        message.contains("jump host"),
        "error should name the jump host, got: {message}"
    );
    // The code lets the frontend skip auto-reconnect (no lockout retries).
    assert_eq!(chans.error_code_rx.try_recv(), Ok("SshAuth"));
}

/// "Test connection" on a device behind a jump host goes through it, like a
/// real connect: it succeeds over the jump, and a wrong jump password is
/// reported against the jump host (the target's credentials are correct).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_connection_goes_through_the_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let target_port = spawn_test_server(TEST_PASSWORD).await;
    let jump_port = spawn_jump_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let test = |jump_password: &str| {
        let (prompter, _prompts) = new_prompter();
        let jump = Some(jump_hop(jump_port, jump_password));
        let target = local_target(target_port, password_creds(), jump);
        test_connection(&ssh, target, prompter)
    };

    test(TEST_PASSWORD)
        .await
        .expect("test connection through the jump host");
    let err = test("wrong")
        .await
        .expect_err("a wrong jump password must fail the test");
    assert!(
        err.to_string().contains("jump host"),
        "error should name the jump host, got: {err}"
    );
}
