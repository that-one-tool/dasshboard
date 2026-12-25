//! Latency reporting of shells and tunnels, end to end against a minimal
//! in-process `russh` server.

use std::sync::Arc;
use std::time::Duration;

use russh::keys::{HashAlg, PrivateKey};
use russh::server::{self, Auth, Msg, Server as _, Session};
use russh::Channel;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::{timeout, Instant};

use dasshboard_lib::device::{Forward, ForwardKind};
use dasshboard_lib::known_hosts::{KnownHost, KnownHostsStore};
use dasshboard_lib::session::{spawn_shell, ConnectParams};
use dasshboard_lib::session_registry::{NewSession, SessionRegistry};
use dasshboard_lib::session_sink::{SessionSink, SessionStatus};
use dasshboard_lib::ssh::connector::{ConnectTimeouts, SshConnector};
use dasshboard_lib::ssh::params::{AuthCredentials, KeepaliveConfig, SshTarget};
use dasshboard_lib::ssh::prompts::{AuthPromptPayload, ConnectPrompter, HostKeyPromptPayload};
use dasshboard_lib::tunnel::{
    ForwardStatus, TunnelManager, TunnelParams, TunnelSink, TunnelStatus,
};

/// The throwaway host key of `ssh_it.rs`; it guards nothing real.
const TEST_HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACBRJ4iDGzJs43jMYshJeoVYmLVyzKFUnuLM0lqnhikkMAAAAJhcQzNPXEMz
TwAAAAtzc2gtZWQyNTUxOQAAACBRJ4iDGzJs43jMYshJeoVYmLVyzKFUnuLM0lqnhikkMA
AAAEBJ+yZPhKmtZJdowQFduvg+YkS2ChSegtIL5qTB3NLAL1EniIMbMmzjeMxiyEl6hViY
tXLMoVSe4szSWqeGKSQwAAAAFGRhc3NoYm9hcmQtdGVzdC1ob3N0AQ==
-----END OPENSSH PRIVATE KEY-----
";

const PASSWORD: &str = "correct-horse";
/// How long an expected event may take.
const PATIENCE: Duration = Duration::from_secs(10);

/* In-process server: password auth; PTY and shell requests are accepted by
 * russh's defaults. */

#[derive(Clone)]
struct TestServer;

impl server::Server for TestServer {
    type Handler = TestServer;
    fn new_client(&mut self, _peer: Option<std::net::SocketAddr>) -> TestServer {
        TestServer
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }
}

/// A running server and a connector that already trusts it.
struct Fixture {
    port: u16,
    ssh: Arc<SshConnector>,
    _known_hosts_dir: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    let host_key = PrivateKey::from_openssh(TEST_HOST_KEY).expect("valid test host key");
    let fingerprint = host_key.public_key().fingerprint(HashAlg::Sha256);
    let port = spawn_server(host_key).await;
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = KnownHostsStore::load(dir.path().to_path_buf());
    let trusted = KnownHost {
        key_type: "ssh-ed25519".to_string(),
        fingerprint: fingerprint.to_string(),
    };
    known_hosts.trust("127.0.0.1", port, trusted).unwrap();
    let timeouts = ConnectTimeouts {
        connect: PATIENCE,
        prompt: PATIENCE,
        handshake: PATIENCE,
    };
    Fixture {
        port,
        ssh: Arc::new(SshConnector::new(Arc::new(known_hosts), timeouts)),
        _known_hosts_dir: dir,
    }
}

async fn spawn_server(host_key: PrivateKey) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = Arc::new(server::Config {
        keys: vec![host_key],
        ..Default::default()
    });
    tokio::spawn(async move {
        let _ = TestServer.run_on_socket(config, &listener).await;
    });
    port
}

fn target(port: u16, keepalive: KeepaliveConfig) -> SshTarget {
    SshTarget {
        host: "127.0.0.1".to_string(),
        port,
        username: "tester".to_string(),
        creds: AuthCredentials::Password(PASSWORD.to_string()),
        jump: None,
        keepalive,
    }
}

fn keepalive_every(seconds: u32) -> KeepaliveConfig {
    KeepaliveConfig::from_secs(seconds, 3)
}

/* What a shell or a tunnel reports, in order. */

#[derive(Debug, PartialEq)]
enum Event {
    /// Connected for a shell, listening for a tunnel.
    Up,
    Down,
    Latency(Duration),
}

struct Recorder(mpsc::UnboundedSender<Event>);

impl SessionSink for Recorder {
    fn on_data(&self, _bytes: &[u8]) {}
    fn on_status(&self, status: SessionStatus, _message: Option<String>) {
        let event = match status {
            SessionStatus::Connecting => return,
            SessionStatus::Connected => Event::Up,
            _ => Event::Down,
        };
        let _ = self.0.send(event);
    }
    fn on_latency(&self, latency: Duration) {
        let _ = self.0.send(Event::Latency(latency));
    }
}

impl TunnelSink for Recorder {
    fn on_status(
        &self,
        status: TunnelStatus,
        _message: Option<String>,
        _forwards: Vec<ForwardStatus>,
    ) {
        let event = match status {
            TunnelStatus::Connecting => return,
            TunnelStatus::Listening => Event::Up,
            _ => Event::Down,
        };
        let _ = self.0.send(event);
    }
    fn on_latency(&self, latency: Duration) {
        let _ = self.0.send(Event::Latency(latency));
    }
}

struct NoPrompts;

impl ConnectPrompter for NoPrompts {
    fn on_host_key_prompt(&self, _payload: HostKeyPromptPayload) {}
    fn on_host_key_prompt_closed(&self, _prompt_id: &str) {}
    fn on_auth_prompt(&self, _payload: AuthPromptPayload) {}
}

type Events = mpsc::UnboundedReceiver<Event>;

/// A live shell; dropping the registry ends it.
fn start_shell(fixture: &Fixture, keepalive: KeepaliveConfig) -> (Arc<SessionRegistry>, Events) {
    let (sender, events) = mpsc::unbounded_channel();
    let registry = Arc::new(SessionRegistry::new());
    let session = NewSession {
        id: "s1".to_string(),
        sink: Arc::new(Recorder(sender)),
    };
    let params = ConnectParams {
        target: target(fixture.port, keepalive),
        cols: 80,
        rows: 24,
        forward_agent: false,
        connect_snippet: None,
        x11: None,
    };
    spawn_shell(
        &registry,
        &fixture.ssh,
        session,
        params,
        Arc::new(NoPrompts),
    );
    (registry, events)
}

fn start_tunnel(fixture: &Fixture, keepalive: KeepaliveConfig) -> (Arc<TunnelManager>, Events) {
    let (sender, events) = mpsc::unbounded_channel();
    let manager = Arc::new(TunnelManager::new(Arc::clone(&fixture.ssh)));
    let forward = Forward {
        id: "f1".to_string(),
        name: "f".to_string(),
        kind: ForwardKind::Local,
        local_addr: "127.0.0.1".to_string(),
        local_port: 0,
        remote_host: "db".to_string(),
        remote_port: 5432,
    };
    let params = TunnelParams {
        device_id: "d1".to_string(),
        target: target(fixture.port, keepalive),
        forwards: vec![forward],
    };
    let sink = Arc::new(Recorder(sender));
    manager.spawn_tunnel("t1".to_string(), params, sink, Arc::new(NoPrompts));
    (manager, events)
}

async fn next_event(events: &mut Events) -> Event {
    timeout(PATIENCE, events.recv())
        .await
        .expect("an event in time")
        .expect("the sink is still alive")
}

/// Skip events until `wanted` accepts one.
async fn await_event(events: &mut Events, wanted: impl Fn(&Event) -> bool) {
    while !wanted(&next_event(events).await) {}
}

fn is_latency(event: &Event) -> bool {
    matches!(event, Event::Latency(_))
}

/// Every event that arrives within `window`.
async fn events_within(events: &mut Events, window: Duration) -> Vec<Event> {
    let end = Instant::now() + window;
    let mut seen = Vec::new();
    while let Ok(Some(event)) = tokio::time::timeout_at(end, events.recv()).await {
        seen.push(event);
    }
    seen
}

async fn assert_up_then_latency(events: &mut Events) {
    assert_eq!(next_event(events).await, Event::Up);
    let event = next_event(events).await;
    assert!(is_latency(&event), "expected a latency, got {event:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connected_shell_reports_its_latency() {
    let fixture = fixture().await;
    let (_registry, mut events) = start_shell(&fixture, keepalive_every(30));
    assert_up_then_latency(&mut events).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listening_tunnel_reports_its_latency() {
    let fixture = fixture().await;
    let (_manager, mut events) = start_tunnel(&fixture, keepalive_every(30));
    assert_up_then_latency(&mut events).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_latency_is_reported_with_keepalive_disabled() {
    let fixture = fixture().await;
    let (_registry, mut shell) = start_shell(&fixture, KeepaliveConfig::disabled());
    let (_manager, mut tunnel) = start_tunnel(&fixture, KeepaliveConfig::disabled());
    assert_eq!(next_event(&mut shell).await, Event::Up);
    assert_eq!(next_event(&mut tunnel).await, Event::Up);

    let window = Duration::from_secs(1);
    let (shell_events, tunnel_events) = tokio::join!(
        events_within(&mut shell, window),
        events_within(&mut tunnel, window)
    );

    assert_eq!(shell_events, []);
    assert_eq!(tunnel_events, []);
}

/// The keepalive probe must leave russh's queue of expected answers in step
/// with what the server answers, or later pings never resolve.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_keeps_reporting_latency_after_its_keepalive_probes() {
    let fixture = fixture().await;
    let (_manager, mut events) = start_tunnel(&fixture, keepalive_every(1));
    await_event(&mut events, is_latency).await;

    await_event(&mut events, is_latency).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_latency_arrives_after_a_disconnect() {
    let fixture = fixture().await;
    let (registry, mut shell) = start_shell(&fixture, keepalive_every(30));
    let (manager, mut tunnel) = start_tunnel(&fixture, keepalive_every(30));
    await_event(&mut shell, is_latency).await;
    await_event(&mut tunnel, is_latency).await;

    registry.disconnect("s1");
    manager.stop_tunnel("t1").await;
    await_event(&mut shell, |event| *event == Event::Down).await;
    await_event(&mut tunnel, |event| *event == Event::Down).await;

    // Longer than the wait between two pings.
    let window = Duration::from_secs(6);
    let (shell_events, tunnel_events) = tokio::join!(
        events_within(&mut shell, window),
        events_within(&mut tunnel, window)
    );
    assert!(!shell_events.iter().any(is_latency));
    assert!(!tunnel_events.iter().any(is_latency));
}
