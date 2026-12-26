//! A connect we give up on must close its socket, even when the host sent its
//! SSH banner and then went silent: by then russh runs a task of its own.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::timeout;

use dasshboard_lib::error::AppError;
use dasshboard_lib::known_hosts::KnownHostsStore;
use dasshboard_lib::session::test_connection;
use dasshboard_lib::ssh::connector::{ConnectTimeouts, SshConnector};
use dasshboard_lib::ssh::params::{AuthCredentials, KeepaliveConfig, SshTarget};
use dasshboard_lib::ssh::prompts::{AuthPromptPayload, ConnectPrompter, HostKeyPromptPayload};

/// The handshake never gets far enough to prompt.
struct NoPrompts;

impl ConnectPrompter for NoPrompts {
    fn on_host_key_prompt(&self, _payload: HostKeyPromptPayload) {}
    fn on_auth_prompt(&self, _payload: AuthPromptPayload) {}
}

/// What the stuck server saw of the one connection it accepts.
struct StuckServer {
    port: u16,
    /// The client sent more than its version line: its key exchange started.
    key_exchange_started: oneshot::Receiver<()>,
    /// The client closed the connection.
    closed: oneshot::Receiver<()>,
}

/// Sends its banner, then nothing, and reads whatever the client sends.
async fn spawn_stuck_server() -> StuckServer {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (started, key_exchange_started) = oneshot::channel();
    let (ended, closed) = oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.write_all(b"SSH-2.0-stuck\r\n").await.unwrap();
        let mut started = Some(started);
        let mut received = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(count @ 1..) = stream.read(&mut chunk).await {
            received.extend_from_slice(&chunk[..count]);
            let first_line_end = received.iter().position(|byte| *byte == b'\n');
            if first_line_end.is_some_and(|end| end + 1 < received.len()) {
                started.take().map(|signal| signal.send(()));
            }
        }
        let _ = ended.send(());
    });
    StuckServer {
        port,
        key_exchange_started,
        closed,
    }
}

async fn connect_to(port: u16, stage_limit: Duration) -> Result<(), AppError> {
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = Arc::new(KnownHostsStore::load(dir.path().to_path_buf()));
    let timeouts = ConnectTimeouts {
        connect: stage_limit,
        prompt: stage_limit,
        handshake: stage_limit,
    };
    let target = SshTarget {
        host: "127.0.0.1".to_string(),
        port,
        username: "user".to_string(),
        creds: AuthCredentials::Password("unused".to_string()),
        jump: None,
        keepalive: KeepaliveConfig::disabled(),
    };
    let ssh = SshConnector::new(known_hosts, timeouts);
    test_connection(&ssh, target, Arc::new(NoPrompts)).await
}

async fn assert_closed(closed: oneshot::Receiver<()>) {
    let ended = timeout(Duration::from_secs(3), closed).await;
    assert!(ended.is_ok(), "the abandoned connection stayed open");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_timed_out_handshake_closes_its_connection() {
    let server = spawn_stuck_server().await;

    let result = connect_to(server.port, Duration::from_millis(300)).await;

    assert!(
        matches!(result, Err(AppError::SshConnect(_))),
        "expected SshConnect, got {result:?}"
    );
    assert_closed(server.closed).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_connect_closes_its_connection() {
    let server = spawn_stuck_server().await;

    tokio::select! {
        result = connect_to(server.port, Duration::from_secs(30)) => {
            panic!("the connect must still be waiting, got {result:?}")
        }
        started = server.key_exchange_started => started.unwrap(),
    }

    assert_closed(server.closed).await;
}
