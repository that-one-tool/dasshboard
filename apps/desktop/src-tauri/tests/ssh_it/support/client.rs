use super::{server_fingerprint, TEST_PASSWORD, TEST_USER};
use dasshboard_lib::device::Forward;
use dasshboard_lib::error::AppError;
use dasshboard_lib::known_hosts::{KnownHost, KnownHostsStore};
use dasshboard_lib::session::ConnectParams;
use dasshboard_lib::session_registry::{NewSession, SessionRegistry};
use dasshboard_lib::session_sink::{SessionSink, SessionStatus};
use dasshboard_lib::ssh::connector::{ConnectTimeouts, SshConnector};
use dasshboard_lib::ssh::params::{AuthCredentials, JumpHop, KeepaliveConfig, SshTarget};
use dasshboard_lib::ssh::prompts::{AuthPromptPayload, ConnectPrompter, HostKeyPromptPayload};
use dasshboard_lib::tunnel::TunnelParams;
use dasshboard_lib::x11::X11Local;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/* ------------------------------------------------------------------------- *
 * Test sink: records everything the SSH core surfaces
 * ------------------------------------------------------------------------- */

struct TestSink {
    data_tx: mpsc::UnboundedSender<Vec<u8>>,
    status_tx: mpsc::UnboundedSender<(SessionStatus, Option<String>)>,
    error_code_tx: mpsc::UnboundedSender<&'static str>,
}

impl SessionSink for TestSink {
    fn on_data(&self, bytes: &[u8]) {
        let _ = self.data_tx.send(bytes.to_vec());
    }
    fn on_status(&self, status: SessionStatus, message: Option<String>) {
        let _ = self.status_tx.send((status, message));
    }
    fn on_error(&self, err: &AppError) {
        let _ = self.error_code_tx.send(err.code());
        self.on_status(SessionStatus::Error, Some(err.to_string()));
    }
}

/// Test [`ConnectPrompter`] recording every prompt a connect raises; shells
/// and tunnels share it.
struct TestPrompter {
    host_key_tx: mpsc::UnboundedSender<HostKeyPromptPayload>,
    closed_tx: mpsc::UnboundedSender<String>,
    auth_tx: mpsc::UnboundedSender<AuthPromptPayload>,
}

impl ConnectPrompter for TestPrompter {
    fn on_host_key_prompt(&self, payload: HostKeyPromptPayload) {
        let _ = self.host_key_tx.send(payload);
    }
    fn on_host_key_prompt_closed(&self, prompt_id: &str) {
        let _ = self.closed_tx.send(prompt_id.to_string());
    }
    fn on_auth_prompt(&self, payload: AuthPromptPayload) {
        let _ = self.auth_tx.send(payload);
    }
}

pub(crate) struct PromptChannels {
    pub(crate) host_key_rx: mpsc::UnboundedReceiver<HostKeyPromptPayload>,
    /// The id of each host-key prompt the backend stopped waiting on.
    pub(crate) closed_rx: mpsc::UnboundedReceiver<String>,
    pub(crate) auth_rx: mpsc::UnboundedReceiver<AuthPromptPayload>,
}

pub(crate) fn new_prompter() -> (Arc<dyn ConnectPrompter>, PromptChannels) {
    let (host_key_tx, host_key_rx) = mpsc::unbounded_channel();
    let (closed_tx, closed_rx) = mpsc::unbounded_channel();
    let (auth_tx, auth_rx) = mpsc::unbounded_channel();
    let prompter = TestPrompter {
        host_key_tx,
        closed_tx,
        auth_tx,
    };
    let channels = PromptChannels {
        host_key_rx,
        closed_rx,
        auth_rx,
    };
    (Arc::new(prompter), channels)
}

pub(crate) struct SinkChannels {
    pub(crate) data_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    pub(crate) status_rx: mpsc::UnboundedReceiver<(SessionStatus, Option<String>)>,
    pub(crate) error_code_rx: mpsc::UnboundedReceiver<&'static str>,
    pub(crate) prompts: PromptChannels,
}

/// A recording session sink, and the prompter its connect raises prompts on.
pub(crate) fn new_sink() -> (Arc<dyn SessionSink>, Arc<dyn ConnectPrompter>, SinkChannels) {
    let (data_tx, data_rx) = mpsc::unbounded_channel();
    let (status_tx, status_rx) = mpsc::unbounded_channel();
    let (error_code_tx, error_code_rx) = mpsc::unbounded_channel();
    let (prompter, prompts) = new_prompter();
    let sink: Arc<dyn SessionSink> = Arc::new(TestSink {
        data_tx,
        status_tx,
        error_code_tx,
    });
    let channels = SinkChannels {
        data_rx,
        status_rx,
        error_code_rx,
        prompts,
    };
    (sink, prompter, channels)
}

pub(crate) async fn recv_timeout<T>(
    rx: &mut mpsc::UnboundedReceiver<T>,
    dur: Duration,
) -> Option<T> {
    tokio::time::timeout(dur, rx.recv()).await.ok().flatten()
}

/// Await the terminal status of a session start (past the initial
/// `Connecting`): returns `Connected` or `Error` (with its message).
pub(crate) async fn await_settled(
    status_rx: &mut mpsc::UnboundedReceiver<(SessionStatus, Option<String>)>,
) -> (SessionStatus, Option<String>) {
    loop {
        let (status, message) = recv_timeout(status_rx, Duration::from_secs(10))
            .await
            .expect("a status event within 10s");
        if status != SessionStatus::Connecting {
            return (status, message);
        }
    }
}

/// A connector with a 10 s connect and handshake budget.
pub(crate) fn connector_with(dir: &std::path::Path, prompt_timeout: Duration) -> Arc<SshConnector> {
    connector(
        dir,
        ConnectTimeouts {
            connect: Duration::from_secs(10),
            prompt: prompt_timeout,
            handshake: Duration::from_secs(10),
        },
    )
}

pub(crate) fn connector(dir: &std::path::Path, timeouts: ConnectTimeouts) -> Arc<SshConnector> {
    let known_hosts = Arc::new(KnownHostsStore::load(dir.to_path_buf()));
    Arc::new(SshConnector::new(known_hosts, timeouts))
}

pub(crate) fn password_creds() -> AuthCredentials {
    AuthCredentials::Password(TEST_PASSWORD.to_string())
}

pub(crate) fn new_session(id: &str, sink: Arc<dyn SessionSink>) -> NewSession {
    NewSession {
        id: id.to_string(),
        sink,
    }
}

/// The local test server as `TEST_USER` with `creds`, through `jump` if any.
pub(crate) fn local_target(port: u16, creds: AuthCredentials, jump: Option<JumpHop>) -> SshTarget {
    SshTarget {
        host: "127.0.0.1".to_string(),
        port,
        username: TEST_USER.to_string(),
        creds,
        jump,
        keepalive: KeepaliveConfig::disabled(),
    }
}

/// A password-auth tunnel of `forwards` on the local test server, through
/// `jump` if any.
pub(crate) fn tunnel_params(
    port: u16,
    forwards: Vec<Forward>,
    jump: Option<JumpHop>,
) -> TunnelParams {
    TunnelParams {
        device_id: "dev-1".to_string(),
        target: local_target(port, password_creds(), jump),
        forwards,
    }
}

/// A password-auth shell on the local test server with the standard 80x24
/// PTY; tests override the one field they exercise.
pub(crate) fn pw_params(port: u16) -> ConnectParams {
    ConnectParams {
        target: local_target(port, password_creds(), None),
        cols: 80,
        rows: 24,
        forward_agent: false,
        connect_snippet: None,
        x11: None,
    }
}

pub(crate) fn x11_params(port: u16, x11: Option<Result<X11Local, String>>) -> ConnectParams {
    ConnectParams {
        x11,
        ..pw_params(port)
    }
}

pub(crate) fn jump_hop(port: u16, password: &str) -> JumpHop {
    JumpHop {
        host: "127.0.0.1".to_string(),
        port,
        username: TEST_USER.to_string(),
        creds: AuthCredentials::Password(password.to_string()),
    }
}

/// Pre-seed the on-disk known-hosts store so a connect finds a matching key.
pub(crate) fn seed_trusted(dir: &std::path::Path, port: u16) {
    let store = KnownHostsStore::load(dir.to_path_buf());
    store
        .trust(
            "127.0.0.1",
            port,
            KnownHost {
                key_type: "ssh-ed25519".to_string(),
                fingerprint: server_fingerprint(),
            },
        )
        .unwrap();
}

/// Poll the registry's `session_count` down to `expected`, giving the
/// self-cleaning session tasks time to remove their own map entries. Fails the
/// test (via the caller's assert) if it never settles.
pub(crate) async fn await_session_count(registry: &SessionRegistry, expected: usize) {
    for _ in 0..250 {
        if registry.session_count() == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        registry.session_count(),
        expected,
        "session_count never settled to {expected}"
    );
}

/// Drain a session's data channel until its own `marker` is observed (returns
/// the accumulated bytes) or a timeout elapses (returns whatever was seen).
pub(crate) async fn read_until_marker(
    rx: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    marker: &[u8],
) -> Vec<u8> {
    let mut seen = Vec::new();
    for _ in 0..100 {
        match recv_timeout(rx, Duration::from_secs(5)).await {
            Some(chunk) => {
                seen.extend_from_slice(&chunk);
                if seen.windows(marker.len()).any(|w| w == marker) {
                    break;
                }
            }
            None => break,
        }
    }
    seen
}
