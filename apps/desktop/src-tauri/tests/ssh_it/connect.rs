use crate::support::{
    connector, connector_with, free_local_port, local_target, new_prompter, password_creds,
    seed_trusted, spawn_test_server, TEST_PASSWORD,
};
use dasshboard_lib::error::AppError;
use dasshboard_lib::session::test_connection;
use dasshboard_lib::ssh::connector::ConnectTimeouts;
use dasshboard_lib::ssh::params::AuthCredentials;
use std::time::Duration;
use tokio::net::TcpListener;

/* ------------------------------------------------------------------------- *
 * test_connection — auth outcomes
 * ------------------------------------------------------------------------- */

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn password_auth_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    // Pre-trust the host key ON DISK before the connector loads its store, so
    // test_connection doesn't block on a host-key prompt.
    seed_trusted(dir.path(), port);
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (prompter, _prompts) = new_prompter();
    let target = local_target(port, password_creds(), None);
    let result = test_connection(&ssh, target, prompter).await;

    assert!(result.is_ok(), "expected auth success, got {result:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_password_is_ssh_auth() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (prompter, _prompts) = new_prompter();
    let target = local_target(port, AuthCredentials::Password("wrong".to_string()), None);
    let result = test_connection(&ssh, target, prompter).await;

    assert!(
        matches!(result, Err(AppError::SshAuth(_))),
        "expected SshAuth, got {result:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unreachable_host_is_ssh_connect() {
    let dir = tempfile::tempdir().unwrap();
    // Short connect timeout so the test is fast even if the OS is slow to refuse.
    let ssh = connector(
        dir.path(),
        ConnectTimeouts {
            connect: Duration::from_secs(3),
            prompt: Duration::from_secs(60),
            handshake: Duration::from_secs(10),
        },
    );

    // A port nothing listens on, and no other test is handed.
    let port = free_local_port().await;

    let (prompter, _prompts) = new_prompter();
    let target = local_target(port, password_creds(), None);
    let result = test_connection(&ssh, target, prompter).await;

    assert!(
        matches!(result, Err(AppError::SshConnect(_))),
        "expected SshConnect, got {result:?}"
    );
}

/// Regression: a host that completes the TCP handshake but then never
/// speaks SSH (no version banner, ever) must not hang `test_connection`
/// forever. Before the fix, only `TcpStream::connect` was ever
/// timeout-bound — `client::connect_stream` (the SSH version exchange + KEX)
/// had no deadline, so this scenario hung indefinitely. Uses short
/// connect/prompt/handshake timeouts so the overall `establish` deadline
/// (their sum — see `ConnectTimeouts::overall`) is reached
/// quickly, and wraps the call in an outer `tokio::time::timeout` as a test
/// safety net so a regression fails fast instead of hanging the suite.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peer_accepts_tcp_but_never_speaks_ssh_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let quick = Duration::from_millis(300);
    let ssh = connector(
        dir.path(),
        ConnectTimeouts {
            connect: quick,
            prompt: quick,
            handshake: quick,
        },
    );

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    // Accept the connection and then go silent forever — no SSH banner, ever.
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let _keep_socket_open = stream;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });

    let (prompter, _prompts) = new_prompter();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        test_connection(&ssh, local_target(port, password_creds(), None), prompter),
    )
    .await
    .expect("establish must be bounded by an overall deadline, not hang forever");

    assert!(
        matches!(result, Err(AppError::SshConnect(_))),
        "expected a timeout SshConnect error, got {result:?}"
    );
}
