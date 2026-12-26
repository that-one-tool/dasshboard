//! How shells and tunnels end, and what they say about it, against a minimal
//! in-process `russh` server that can misbehave.

use std::net::TcpListener as HeldListener;
use std::sync::Arc;
use std::time::Duration;

use russh::keys::{HashAlg, PrivateKey};
use russh::server::{self, Auth, Msg, Server as _, Session};
use russh::{Channel, ChannelId};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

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
/// How long a disconnect may take, whatever the server does.
const DISCONNECT_LIMIT: Duration = Duration::from_secs(3);

/* In-process server. */

#[derive(Clone, Copy, PartialEq)]
enum Behavior {
    Serve,
    /// Answer the channel open late.
    OpenLate,
    /// Never answer the channel open.
    IgnoreOpen,
    /// Stop reading at the shell request, until the test resumes it.
    StopReading,
    RefuseShell,
}

#[derive(Debug, PartialEq)]
enum ServerSaw {
    /// The channel open or shell request it is now sitting on.
    Stuck,
    Data(Vec<u8>),
    ConnectionEnd,
}

struct TestServer {
    behavior: Behavior,
    saw: mpsc::UnboundedSender<ServerSaw>,
    resume: watch::Receiver<bool>,
}

impl server::Server for TestServer {
    type Handler = TestClient;
    fn new_client(&mut self, _peer: Option<std::net::SocketAddr>) -> TestClient {
        TestClient {
            behavior: self.behavior,
            saw: self.saw.clone(),
            resume: self.resume.clone(),
            unanswered: None,
        }
    }
}

struct TestClient {
    behavior: Behavior,
    saw: mpsc::UnboundedSender<ServerSaw>,
    resume: watch::Receiver<bool>,
    unanswered: Option<server::ChannelOpenHandle>,
}

impl Drop for TestClient {
    fn drop(&mut self) {
        let _ = self.saw.send(ServerSaw::ConnectionEnd);
    }
}

impl server::Handler for TestClient {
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
        if self.behavior == Behavior::IgnoreOpen {
            self.unanswered = Some(reply);
            let _ = self.saw.send(ServerSaw::Stuck);
            return Ok(());
        }
        if self.behavior == Behavior::OpenLate {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        reply.accept().await;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match self.behavior {
            Behavior::RefuseShell => session.channel_failure(channel)?,
            Behavior::StopReading => {
                let _ = self.saw.send(ServerSaw::Stuck);
                let _ = self.resume.wait_for(|resumed| *resumed).await;
            }
            _ => session.channel_success(channel)?,
        }
        Ok(())
    }

    async fn data(
        &mut self,
        _channel: ChannelId,
        data: &[u8],
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let _ = self.saw.send(ServerSaw::Data(data.to_vec()));
        Ok(())
    }
}

/// A running server and a connector that already trusts it.
struct Fixture {
    port: u16,
    ssh: Arc<SshConnector>,
    saw: mpsc::UnboundedReceiver<ServerSaw>,
    resume: watch::Sender<bool>,
    _known_hosts_dir: tempfile::TempDir,
}

async fn fixture(behavior: Behavior) -> Fixture {
    let host_key = PrivateKey::from_openssh(TEST_HOST_KEY).expect("valid test host key");
    let fingerprint = host_key.public_key().fingerprint(HashAlg::Sha256);
    let (saw_sender, saw) = mpsc::unbounded_channel();
    let (resume, resumed) = watch::channel(false);
    let server = TestServer {
        behavior,
        saw: saw_sender,
        resume: resumed,
    };
    let port = spawn_server(server, host_key).await;
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = KnownHostsStore::load(dir.path().to_path_buf());
    let trusted = KnownHost {
        key_type: "ssh-ed25519".to_string(),
        fingerprint: fingerprint.to_string(),
    };
    known_hosts.trust("127.0.0.1", port, trusted).unwrap();
    Fixture {
        port,
        ssh: connector(known_hosts),
        saw,
        resume,
        _known_hosts_dir: dir,
    }
}

fn connector(known_hosts: KnownHostsStore) -> Arc<SshConnector> {
    let timeouts = ConnectTimeouts {
        connect: PATIENCE,
        prompt: PATIENCE,
        handshake: PATIENCE,
    };
    Arc::new(SshConnector::new(Arc::new(known_hosts), timeouts))
}

async fn spawn_server(mut server: TestServer, host_key: PrivateKey) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = Arc::new(server::Config {
        keys: vec![host_key],
        ..Default::default()
    });
    tokio::spawn(async move {
        let _ = server.run_on_socket(config, &listener).await;
    });
    port
}

fn target(port: u16) -> SshTarget {
    SshTarget {
        host: "127.0.0.1".to_string(),
        port,
        username: "tester".to_string(),
        creds: AuthCredentials::Password(PASSWORD.to_string()),
        jump: None,
        keepalive: KeepaliveConfig::disabled(),
    }
}

/* What a shell or a tunnel reports, in order. */

#[derive(Debug, PartialEq)]
enum Report {
    Data(String),
    Shell(SessionStatus, Option<String>),
    Tunnel(&'static str, Option<String>),
}

struct Recorder(mpsc::UnboundedSender<Report>);

impl SessionSink for Recorder {
    fn on_data(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let _ = self.0.send(Report::Data(text));
    }
    fn on_status(&self, status: SessionStatus, message: Option<String>) {
        let _ = self.0.send(Report::Shell(status, message));
    }
}

impl TunnelSink for Recorder {
    fn on_status(
        &self,
        status: TunnelStatus,
        message: Option<String>,
        _forwards: Vec<ForwardStatus>,
    ) {
        let name = match status {
            TunnelStatus::Connecting => "connecting",
            TunnelStatus::Listening => "listening",
            TunnelStatus::Disconnected => "disconnected",
            TunnelStatus::Error => "error",
        };
        let _ = self.0.send(Report::Tunnel(name, message));
    }
}

struct NoPrompts;

impl ConnectPrompter for NoPrompts {
    fn on_host_key_prompt(&self, _payload: HostKeyPromptPayload) {}
    fn on_host_key_prompt_closed(&self, _prompt_id: &str) {}
    fn on_auth_prompt(&self, _payload: AuthPromptPayload) {}
}

async fn next<T>(events: &mut mpsc::UnboundedReceiver<T>) -> T {
    timeout(PATIENCE, events.recv())
        .await
        .expect("an event in time")
        .expect("the sender is still alive")
}

/// Skip events until `wanted` accepts one, and return it.
async fn await_event<T>(events: &mut mpsc::UnboundedReceiver<T>, wanted: impl Fn(&T) -> bool) -> T {
    loop {
        let event = next(events).await;
        if wanted(&event) {
            return event;
        }
    }
}

/* Shells. */

struct Shell {
    registry: Arc<SessionRegistry>,
    reports: mpsc::UnboundedReceiver<Report>,
}

fn start_shell(fixture: &Fixture, connect_snippet: Option<String>) -> Shell {
    let (sender, reports) = mpsc::unbounded_channel();
    let registry = Arc::new(SessionRegistry::new());
    let session = NewSession {
        id: "s1".to_string(),
        sink: Arc::new(Recorder(sender)),
    };
    let params = ConnectParams {
        target: target(fixture.port),
        cols: 80,
        rows: 24,
        forward_agent: false,
        connect_snippet,
        x11: None,
    };
    let prompter = Arc::new(NoPrompts);
    spawn_shell(&registry, &fixture.ssh, session, params, prompter);
    Shell { registry, reports }
}

fn is_final(report: &Report) -> bool {
    !matches!(
        report,
        Report::Data(_) | Report::Shell(SessionStatus::Connecting | SessionStatus::Connected, _)
    )
}

async fn assert_gone(registry: &SessionRegistry) {
    let gone = async {
        while registry.session_count() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(PATIENCE, gone).await.expect("the session is gone");
}

async fn disconnect_stuck_shell(fixture: &mut Fixture, mut shell: Shell) {
    assert_eq!(next(&mut fixture.saw).await, ServerSaw::Stuck);
    // Lets the client reach the step the server never completes.
    tokio::time::sleep(Duration::from_millis(200)).await;

    shell.registry.disconnect("s1");

    let end = timeout(DISCONNECT_LIMIT, await_event(&mut shell.reports, is_final)).await;
    let expected = Report::Shell(SessionStatus::Disconnected, None);
    assert_eq!(end.expect("the disconnect ends the shell"), expected);
    assert_gone(&shell.registry).await;
}

async fn assert_server_sees_the_end(fixture: &mut Fixture) {
    await_event(&mut fixture.saw, |saw| *saw == ServerSaw::ConnectionEnd).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnect_ends_a_shell_whose_channel_never_opens() {
    let mut fixture = fixture(Behavior::IgnoreOpen).await;
    let shell = start_shell(&fixture, None);

    disconnect_stuck_shell(&mut fixture, shell).await;

    assert_server_sees_the_end(&mut fixture).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnect_ends_a_shell_stuck_typing_its_connect_snippet() {
    let mut fixture = fixture(Behavior::StopReading).await;
    // Past the channel's window, so typing it waits on the server.
    let shell = start_shell(&fixture, Some("x".repeat(8 << 20)));

    disconnect_stuck_shell(&mut fixture, shell).await;

    fixture.resume.send_replace(true);
    assert_server_sees_the_end(&mut fixture).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keys_typed_before_the_shell_is_ready_still_arrive() {
    let mut fixture = fixture(Behavior::OpenLate).await;
    let mut shell = start_shell(&fixture, None);
    let connected = Report::Shell(SessionStatus::Connected, None);
    await_event(&mut shell.reports, |report| *report == connected).await;

    shell.registry.write_stdin("s1", b"early".to_vec()).await;

    let typed = ServerSaw::Data(b"early".to_vec());
    await_event(&mut fixture.saw, |saw| *saw == typed).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_shell_says_so_and_ends_as_exited() {
    let fixture = fixture(Behavior::RefuseShell).await;
    let mut shell = start_shell(&fixture, None);

    let line = await_event(&mut shell.reports, |r| matches!(r, Report::Data(_))).await;
    let end = await_event(&mut shell.reports, is_final).await;

    let refusal = "\r\n[DaSSHboard] the server refused to start a shell\r\n";
    assert_eq!(line, Report::Data(refusal.to_string()));
    assert_eq!(end, Report::Shell(SessionStatus::Exited, None));
    assert_gone(&shell.registry).await;
}

/* Tunnels. */

struct Tunnel {
    manager: Arc<TunnelManager>,
    reports: mpsc::UnboundedReceiver<Report>,
}

fn local_forward(id: &str, local_port: u16) -> Forward {
    Forward {
        id: id.to_string(),
        name: id.to_string(),
        kind: ForwardKind::Local,
        local_addr: "127.0.0.1".to_string(),
        local_port,
        remote_host: "db".to_string(),
        remote_port: 5432,
    }
}

/// A local port the test keeps busy, so no forward can bind it.
fn held_port() -> (HeldListener, u16) {
    let listener = HeldListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

async fn listening_tunnel(fixture: &Fixture, forwards: Vec<Forward>) -> Tunnel {
    let (sender, mut reports) = mpsc::unbounded_channel();
    let manager = Arc::new(TunnelManager::new(Arc::clone(&fixture.ssh)));
    let params = TunnelParams {
        device_id: "d1".to_string(),
        target: target(fixture.port),
        forwards,
    };
    let sink = Arc::new(Recorder(sender));
    manager.spawn_tunnel("t1".to_string(), params, sink, Arc::new(NoPrompts));
    let listening = Report::Tunnel("listening", None);
    await_event(&mut reports, |report| *report == listening).await;
    Tunnel { manager, reports }
}

async fn tunnel_end(tunnel: &mut Tunnel) -> Report {
    let ended = |r: &Report| matches!(r, Report::Tunnel("error" | "disconnected", _));
    await_event(&mut tunnel.reports, ended).await
}

fn assert_failed(end: Report) {
    let expected = "none of the tunnel's forwards could be started";
    assert!(
        matches!(&end, Report::Tunnel("error", Some(message)) if message.contains(expected)),
        "expected an error, got {end:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_the_only_forward_to_a_busy_port_is_an_error() {
    let fixture = fixture(Behavior::Serve).await;
    let mut tunnel = listening_tunnel(&fixture, vec![local_forward("f1", 0)]).await;
    let (_holder, busy) = held_port();

    tunnel
        .manager
        .add_forward("t1", local_forward("f1", busy))
        .await;

    assert_failed(tunnel_end(&mut tunnel).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn releasing_the_bound_forward_beside_an_unbound_one_is_an_error() {
    let fixture = fixture(Behavior::Serve).await;
    let (_holder, busy) = held_port();
    let forwards = vec![local_forward("f1", 0), local_forward("f2", busy)];
    let mut tunnel = listening_tunnel(&fixture, forwards).await;

    tunnel.manager.remove_forward("t1", "f1".to_string()).await;

    assert_failed(tunnel_end(&mut tunnel).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn releasing_the_last_forward_ends_the_tunnel_cleanly() {
    let fixture = fixture(Behavior::Serve).await;
    let mut tunnel = listening_tunnel(&fixture, vec![local_forward("f1", 0)]).await;

    tunnel.manager.remove_forward("t1", "f1".to_string()).await;

    let clean = Report::Tunnel("disconnected", None);
    assert_eq!(tunnel_end(&mut tunnel).await, clean);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_the_tunnel_cleanly() {
    let fixture = fixture(Behavior::Serve).await;
    let mut tunnel = listening_tunnel(&fixture, vec![local_forward("f1", 0)]).await;

    tunnel.manager.stop_tunnel("t1").await;

    let clean = Report::Tunnel("disconnected", None);
    assert_eq!(tunnel_end(&mut tunnel).await, clean);
}
