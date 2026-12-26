use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use russh::keys::{HashAlg, PrivateKey};
use russh::server::{Auth, Msg, Server as _, Session};
use russh::{server, Channel, ChannelId};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{mpsc, Mutex as TokioMutex};

use crate::support::{MemFs, SftpFsHandler};

pub(crate) const TEST_USER: &str = "tester";

pub(crate) const TEST_PASSWORD: &str = "correct-horse";

/// Throwaway ed25519 host key for the in-process test server (same fixture as
/// `ssh_it.rs`). Guards nothing real; only gives the server an identity so the
/// host-key path runs.
const TEST_HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACBRJ4iDGzJs43jMYshJeoVYmLVyzKFUnuLM0lqnhikkMAAAAJhcQzNPXEMz
TwAAAAtzc2gtZWQyNTUxOQAAACBRJ4iDGzJs43jMYshJeoVYmLVyzKFUnuLM0lqnhikkMA
AAAEBJ+yZPhKmtZJdowQFduvg+YkS2ChSegtIL5qTB3NLAL1EniIMbMmzjeMxiyEl6hViY
tXLMoVSe4szSWqeGKSQwAAAAFGRhc3NoYm9hcmQtdGVzdC1ob3N0AQ==
-----END OPENSSH PRIVATE KEY-----
";

/* ------------------------------------------------------------------------- *
 * In-process SSH server that serves the sftp subsystem from a MemFs
 * ------------------------------------------------------------------------- */

#[derive(Clone)]
struct SftpTestServer {
    fs: MemFs,
    fault: Fault,
    freeze: Option<FreezeSwitch>,
}

/// Makes a server stop reading its socket on the next data once `told`, and
/// says so on `frozen`.
#[derive(Clone)]
struct FreezeSwitch {
    told: Arc<AtomicBool>,
    frozen: mpsc::UnboundedSender<()>,
}

/// The test's end of a `FreezeSwitch`.
pub(crate) struct FreezeControl {
    pub(crate) told: Arc<AtomicBool>,
    pub(crate) frozen: mpsc::UnboundedReceiver<()>,
}

/// How a misbehaving server stops answering.
#[derive(Clone, Copy, Default)]
pub(crate) enum Fault {
    #[default]
    None,
    /// Never answers the `sftp` subsystem request.
    SilentSubsystem,
}

impl server::Server for SftpTestServer {
    type Handler = SftpServerHandler;
    fn new_client(&mut self, _peer: Option<SocketAddr>) -> SftpServerHandler {
        SftpServerHandler {
            fs: self.fs.clone(),
            channels: Arc::new(TokioMutex::new(HashMap::new())),
            fault: self.fault,
            freeze: self.freeze.clone(),
        }
    }
}

struct SftpServerHandler {
    fs: MemFs,
    channels: Arc<TokioMutex<HashMap<ChannelId, Channel<Msg>>>>,
    fault: Fault,
    freeze: Option<FreezeSwitch>,
}

impl server::Handler for SftpServerHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == TEST_USER && password == TEST_PASSWORD {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().await.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if matches!(self.fault, Fault::SilentSubsystem) {
            std::future::pending::<()>().await;
        }
        if name == "sftp" {
            let channel = self.channels.lock().await.remove(&channel_id);
            if let Some(channel) = channel {
                session.channel_success(channel_id)?;
                russh_sftp::server::run(channel.into_stream(), SftpFsHandler::new(self.fs.clone()))
                    .await;
            } else {
                session.channel_failure(channel_id)?;
            }
        } else {
            session.channel_failure(channel_id)?;
        }
        Ok(())
    }

    async fn data(
        &mut self,
        _channel: ChannelId,
        _data: &[u8],
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(freeze) = &self.freeze else {
            return Ok(());
        };
        if freeze.told.load(Ordering::Relaxed) {
            let _ = freeze.frozen.send(());
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

/// Bind an ephemeral port, run the SFTP-capable server on it, and return the
/// port plus the server host key's SHA256 fingerprint (to pre-trust it).
pub(crate) async fn spawn_sftp_server() -> (u16, String) {
    spawn_sftp_server_with_inactivity(Duration::from_secs(30)).await
}

/// Like `spawn_sftp_server`, but the server drops a connection idle for
/// `inactivity` — a stand-in for a server that goes away on its own.
pub(crate) async fn spawn_sftp_server_with_inactivity(inactivity: Duration) -> (u16, String) {
    spawn_sftp_server_on(MemFs::new(), inactivity).await
}

/// Like `spawn_sftp_server`, serving `fs` (seeded by the test, e.g. with
/// symlinks the client API can't create).
pub(crate) async fn spawn_sftp_server_on(fs: MemFs, inactivity: Duration) -> (u16, String) {
    let server = SftpTestServer {
        fs,
        fault: Fault::None,
        freeze: None,
    };
    run_sftp_server(server, sftp_server_config(inactivity)).await
}

/// A server that misbehaves as `fault` says.
pub(crate) async fn spawn_faulty_sftp_server(fault: Fault) -> (u16, String) {
    let server = SftpTestServer {
        fs: MemFs::new(),
        fault,
        freeze: None,
    };
    run_sftp_server(server, sftp_server_config(Duration::from_secs(30))).await
}

/// A server that stops reading when told, with a window wide enough that a
/// client fills the socket buffers instead of waiting on a window adjust.
pub(crate) async fn spawn_freezable_sftp_server() -> (u16, String, FreezeControl) {
    let (frozen_tx, frozen) = mpsc::unbounded_channel();
    let told = Arc::new(AtomicBool::new(false));
    let switch = FreezeSwitch {
        told: Arc::clone(&told),
        frozen: frozen_tx,
    };
    let server = SftpTestServer {
        fs: MemFs::new(),
        fault: Fault::None,
        freeze: Some(switch),
    };
    let config = server::Config {
        window_size: 16 << 20,
        ..sftp_server_config(Duration::from_secs(30))
    };
    let (port, fingerprint) = run_sftp_server(server, config).await;
    (port, fingerprint, FreezeControl { told, frozen })
}

fn sftp_server_config(inactivity: Duration) -> server::Config {
    let host_key = PrivateKey::from_openssh(TEST_HOST_KEY).expect("valid test host key");
    server::Config {
        keys: vec![host_key],
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        inactivity_timeout: Some(inactivity),
        ..Default::default()
    }
}

async fn run_sftp_server(mut server: SftpTestServer, config: server::Config) -> (u16, String) {
    let fingerprint = config.keys[0]
        .public_key()
        .fingerprint(HashAlg::Sha256)
        .to_string();
    let listener = listen_with_small_receive_buffer();
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        let _ = server.run_on_socket(Arc::new(config), &listener).await;
    });
    (port, fingerprint)
}

/// Bind an ephemeral local port whose accepted sockets keep a fixed, small
/// receive buffer: autotuning would grow it to tens of MiB, enough to absorb
/// what a client sends a server that stopped reading.
fn listen_with_small_receive_buffer() -> TcpListener {
    let socket = TcpSocket::new_v4().expect("socket");
    socket
        .set_recv_buffer_size(64 << 10)
        .expect("receive buffer");
    socket.bind(([127, 0, 0, 1], 0).into()).expect("bind");
    socket.listen(128).expect("listen")
}

/// A jump host (`ProxyJump`): accepts the test user and bridges every
/// `direct-tcpip` channel to a real TCP connection to the requested target, so
/// the client can run its SSH + SFTP session with the target over the channel.
#[derive(Clone)]
struct JumpTestServer;

impl server::Server for JumpTestServer {
    type Handler = JumpTestServer;
    fn new_client(&mut self, _peer: Option<SocketAddr>) -> JumpTestServer {
        JumpTestServer
    }
}

impl server::Handler for JumpTestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == TEST_USER && password == TEST_PASSWORD {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        let target = (host_to_connect.to_string(), port_to_connect as u16);
        tokio::spawn(async move {
            if let Ok(mut tcp) = TcpStream::connect(target).await {
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
            }
        });
        Ok(())
    }
}

/// Run a jump host on an ephemeral port (same host key as the SFTP server, so
/// the one fingerprint trusts both). Returns the port.
pub(crate) async fn spawn_jump_server() -> u16 {
    let host_key = PrivateKey::from_openssh(TEST_HOST_KEY).expect("valid test host key");
    let config = Arc::new(server::Config {
        keys: vec![host_key],
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    });
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        let _ = JumpTestServer.run_on_socket(config, &listener).await;
    });
    port
}
