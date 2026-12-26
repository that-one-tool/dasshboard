use crate::support::{
    connector_with, decode_hex, jump_hop, new_session, new_sink, read_until_marker, recv_timeout,
    seed_trusted, server_config, spawn_server, x11_params, x11_setup, xauthority_with, TestServer,
    TEST_PASSWORD,
};
use dasshboard_lib::session::spawn_shell;
use dasshboard_lib::session_registry::SessionRegistry;
use dasshboard_lib::x11::X11Local;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

async fn spawn_x11_probe_server() -> (u16, mpsc::UnboundedReceiver<Option<String>>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let server = TestServer {
        x11_probe: Some(tx),
        ..TestServer::new(TEST_PASSWORD)
    };
    (
        spawn_server(server, server_config(Duration::from_secs(30))).await,
        rx,
    )
}

/// A 32-byte X reply (little-endian) with `body` from byte 8, then `extra`.
fn x_reply(body: &[u8], extra: &[u8]) -> Vec<u8> {
    let words = u32::try_from(extra.len() / 4).unwrap();
    let mut out = [&[1, 0, 1, 0][..], &words.to_le_bytes(), body].concat();
    out.resize(32, 0);
    [out, extra.to_vec()].concat()
}

/// What an X server with the SECURITY extension answers to a client asking
/// for an untrusted cookie (setup, QueryExtension, QueryVersion, Generate).
fn x_security_replies(present: bool, cookie: &[u8; 16]) -> Vec<u8> {
    let setup_ok = vec![1, 0, 11, 0, 0, 0, 0, 0];
    let extension = x_reply(&[u8::from(present), 140], &[]);
    let version = x_reply(&[1, 0, 0, 0], &[]);
    let generated = x_reply(&[0, 0, 0, 7, 16, 0], cookie);
    [setup_ok, extension, version, generated].concat()
}

/// A local X server on TCP, its display name, and an Xauthority file with
/// `real cookie` for it.
async fn x_server_with_cookie(dir: &std::path::Path) -> (TcpListener, String, std::path::PathBuf) {
    let x_server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let number = x_server.local_addr().unwrap().port() - 6000;
    let xauthority = dir.join("Xauthority");
    std::fs::write(&xauthority, xauthority_with(number, b"real cookie")).unwrap();
    (x_server, format!("127.0.0.1:{number}"), xauthority)
}

async fn accept_x(x_server: &TcpListener) -> TcpStream {
    let accepted = tokio::time::timeout(Duration::from_secs(5), x_server.accept()).await;
    accepted
        .expect("the X11 channel must reach the X server")
        .unwrap()
        .0
}

async fn expect_x_bytes(x_conn: &mut TcpStream, expected: &[u8]) {
    use tokio::io::AsyncReadExt;
    let mut received = vec![0u8; expected.len()];
    x_conn.read_exact(&mut received).await.unwrap();
    assert_eq!(received, expected);
}

/// Untrusted X11 forwarding: the client asks the X server for an untrusted
/// cookie (with the real one), then relays the channel with that cookie.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn x11_untrusted_forwarding_relays_with_a_cookie_the_x_server_generated() {
    use tokio::io::AsyncWriteExt;
    let dir = tempfile::tempdir().unwrap();
    let (port, _x11_rx) = spawn_x11_probe_server().await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (x_server, display, xauthority) = x_server_with_cookie(dir.path()).await;
    let local = X11Local::new(&display, Some(xauthority), false).map(Ok);

    let (sink, prompter, _chans) = new_sink();
    let params = x11_params(port, local);
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let mut security_conn = accept_x(&x_server).await;
    let generated = *b"generated cookie";
    security_conn
        .write_all(&x_security_replies(true, &generated))
        .await
        .unwrap();
    expect_x_bytes(&mut security_conn, &x11_setup(b"real cookie")).await;
    let mut x_conn = accept_x(&x_server).await;
    expect_x_bytes(
        &mut x_conn,
        &[x11_setup(&generated), b"ping".to_vec()].concat(),
    )
    .await;

    registry.disconnect("s1");
}

/// Untrusted X11 forwarding on an X server without SECURITY: the channel is
/// refused (never relayed with the real cookie) and the terminal says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn x11_untrusted_failure_is_written_to_the_terminal() {
    use tokio::io::AsyncWriteExt;
    let dir = tempfile::tempdir().unwrap();
    let (port, _x11_rx) = spawn_x11_probe_server().await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (x_server, display, xauthority) = x_server_with_cookie(dir.path()).await;
    let local = X11Local::new(&display, Some(xauthority), false).map(Ok);

    let (sink, prompter, mut chans) = new_sink();
    let params = x11_params(port, local);
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let mut security_conn = accept_x(&x_server).await;
    security_conn
        .write_all(&x_security_replies(false, &[0; 16]))
        .await
        .unwrap();
    let marker = b"X11 forwarding failed: no untrusted cookie";
    let seen = read_until_marker(&mut chans.data_rx, marker).await;
    assert!(seen.windows(marker.len()).any(|w| w == marker));
    let relayed = tokio::time::timeout(Duration::from_millis(300), x_server.accept()).await;
    assert!(relayed.is_err(), "the channel must not reach the X server");

    registry.disconnect("s1");
}

/// Trusted X11 forwarding: the client asks for X11 with a fake cookie, and
/// relays the server's X11 channel to the local X server with the real cookie.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn x11_trusted_forwarding_relays_to_the_local_x_server_with_the_real_cookie() {
    use tokio::io::AsyncReadExt;
    let dir = tempfile::tempdir().unwrap();
    let (port, mut x11_rx) = spawn_x11_probe_server().await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let x_server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let number = x_server.local_addr().unwrap().port() - 6000;
    let xauthority = dir.path().join("Xauthority");
    std::fs::write(&xauthority, xauthority_with(number, b"real cookie")).unwrap();
    let local = X11Local::new(&format!("127.0.0.1:{number}"), Some(xauthority), true).map(Ok);

    let (sink, prompter, _chans) = new_sink();
    let params = x11_params(port, local);
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let cookie = recv_timeout(&mut x11_rx, Duration::from_secs(5))
        .await
        .flatten();
    let cookie = cookie.expect("the client must send an x11-req");
    assert_ne!(decode_hex(&cookie), b"real cookie");
    let accepted = tokio::time::timeout(Duration::from_secs(5), x_server.accept()).await;
    let (mut x_conn, _) = accepted
        .expect("the X11 channel must reach the X server")
        .unwrap();
    let expected = [x11_setup(b"real cookie"), b"ping".to_vec()].concat();
    let mut received = vec![0u8; expected.len()];
    x_conn.read_exact(&mut received).await.unwrap();
    assert_eq!(received, expected);

    registry.disconnect("s1");
}

/// A `DISPLAY` that can't be used: no `x11-req`, and the terminal says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn x11_without_a_usable_display_warns_and_sends_no_request() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut x11_rx) = spawn_x11_probe_server().await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    let reason = "DISPLAY is not set".to_string();
    let params = x11_params(port, Some(Err(reason)));
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let marker = b"X11 forwarding failed: DISPLAY is not set";
    let seen = read_until_marker(&mut chans.data_rx, marker).await;
    assert!(seen.windows(marker.len()).any(|w| w == marker));
    let cookie = recv_timeout(&mut x11_rx, Duration::from_secs(5)).await;
    assert_eq!(cookie, Some(None));

    registry.disconnect("s1");
}

/// The client serves at most 32 X11 channels at once; the 33rd is refused
/// and the terminal says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn x11_channels_beyond_the_cap_are_refused_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let (flood_tx, mut flood_rx) = mpsc::unbounded_channel();
    let server = TestServer {
        x11_flood: Some((33, flood_tx)),
        ..TestServer::new(TEST_PASSWORD)
    };
    let port = spawn_server(server, server_config(Duration::from_secs(30))).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let local = X11Local::new("127.0.0.1:0", None, true).map(Ok);

    let (sink, prompter, mut chans) = new_sink();
    let params = x11_params(port, local);
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let accepted = recv_timeout(&mut flood_rx, Duration::from_secs(5)).await;
    assert_eq!(accepted, Some(32));
    let marker = b"more than 32 X11 connections at once";
    let seen = read_until_marker(&mut chans.data_rx, marker).await;
    assert!(seen.windows(marker.len()).any(|w| w == marker));

    registry.disconnect("s1");
}

/// X11 forwarding is for the target only: the jump host's X11 channels are
/// refused even when the target forwards X11.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jump_host_cannot_open_x11_channels() {
    let dir = tempfile::tempdir().unwrap();
    let (target_port, mut x11_rx) = spawn_x11_probe_server().await;
    let (jump_tx, mut jump_rx) = mpsc::unbounded_channel();
    let jump = TestServer {
        bridge_direct_tcpip: true,
        jump_x11_probe: Some(jump_tx),
        ..TestServer::new(TEST_PASSWORD)
    };
    let jump_port = spawn_server(jump, server_config(Duration::from_secs(30))).await;
    seed_trusted(dir.path(), target_port);
    seed_trusted(dir.path(), jump_port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    // A display nothing listens on: the target's X11 channel goes nowhere.
    let display = format!("{}:0", dir.path().join("no-x-server").display());
    let (sink, prompter, _chans) = new_sink();
    let mut params = x11_params(target_port, X11Local::new(&display, None, true).map(Ok));
    params.target.jump = Some(jump_hop(jump_port, TEST_PASSWORD));
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let cookie = recv_timeout(&mut x11_rx, Duration::from_secs(5)).await;
    assert!(
        matches!(cookie, Some(Some(_))),
        "the target must get an x11-req"
    );
    let opened = recv_timeout(&mut jump_rx, Duration::from_secs(5)).await;
    assert_eq!(opened, Some(false));

    registry.disconnect("s1");
}

/// X11 forwarding OFF: no `x11-req` is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn x11_forwarding_off_sends_no_request() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut x11_rx) = spawn_x11_probe_server().await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, _chans) = new_sink();
    let params = x11_params(port, None);
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let cookie = recv_timeout(&mut x11_rx, Duration::from_secs(5)).await;
    assert_eq!(cookie, Some(None));

    registry.disconnect("s1");
}
