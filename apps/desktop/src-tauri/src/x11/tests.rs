use super::*;
use security::tests::security_replies;
use setup::tests::setup_bytes;
use std::sync::{Arc, Mutex};
use tokio::io::{duplex, AsyncReadExt};
use tokio::net::TcpListener;
use xauthority::COOKIE_PROTOCOL;

fn decode_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn xauthority_file(dir: &std::path::Path, number: &str, cookie: &[u8]) -> PathBuf {
    let path = dir.join("Xauthority");
    std::fs::write(&path, xauthority::tests::wild(number, cookie)).unwrap();
    path
}

/// Send a valid setup with the forward's fake cookie down `remote`.
async fn send_fake_setup(remote: &mut tokio::io::DuplexStream, forward: &X11Forward) {
    let fake = decode_hex(&forward.request().cookie_hex);
    let setup = setup_bytes(b'l', COOKIE_PROTOCOL, &fake);
    remote.write_all(&setup).await.unwrap();
}

fn forward(local: X11Local) -> X11Forward {
    X11Forward::new(local, Box::new(|_| {}))
}

/// A forward that records its notices.
fn noting_forward(local: X11Local) -> (X11Forward, Arc<Mutex<Vec<String>>>) {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&notices);
    let notice = Box::new(move |text: &str| sink.lock().unwrap().push(text.to_string()));
    (X11Forward::new(local, notice), notices)
}

fn display_number(display: &str) -> &str {
    display
        .split(':')
        .nth(1)
        .unwrap()
        .split('.')
        .next()
        .unwrap()
}

async fn fake_x_server() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let number = listener.local_addr().unwrap().port() - 6000;
    (listener, format!("127.0.0.1:{number}.1"))
}

#[test]
fn request_carries_a_random_hex_cookie_and_the_screen() {
    let local = X11Local::new(":0.2", None, true).unwrap();
    let first = forward(local.clone()).request();
    let second = forward(local).request();
    assert_eq!(first.protocol, "MIT-MAGIC-COOKIE-1");
    assert_eq!(first.cookie_hex.len(), 32);
    assert_ne!(first.cookie_hex, second.cookie_hex);
    assert_eq!(first.screen, 2);
}

#[tokio::test]
async fn relays_to_the_x_server_with_the_real_cookie() {
    let dir = tempfile::tempdir().unwrap();
    let (listener, display) = fake_x_server().await;
    let path = xauthority_file(dir.path(), display_number(&display), b"real");
    let forward = forward(X11Local::new(&display, Some(path), true).unwrap());
    let fake = decode_hex(&forward.request().cookie_hex);

    let (mut remote, channel) = duplex(1024);
    let serving = tokio::spawn(async move { forward.serve(channel).await });
    remote
        .write_all(&setup_bytes(b'l', COOKIE_PROTOCOL, &fake))
        .await
        .unwrap();
    remote.write_all(b"ping").await.unwrap();

    let (mut x_conn, _) = listener.accept().await.unwrap();
    let expected = [
        setup_bytes(b'l', COOKIE_PROTOCOL, b"real"),
        b"ping".to_vec(),
    ]
    .concat();
    let mut received = vec![0u8; expected.len()];
    x_conn.read_exact(&mut received).await.unwrap();
    assert_eq!(received, expected);

    x_conn.write_all(b"pong").await.unwrap();
    let mut reply = [0u8; 4];
    remote.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"pong");
    drop((x_conn, remote));
    serving.await.unwrap();
}

#[tokio::test]
async fn without_a_cookie_file_the_setup_goes_without_auth() {
    let (listener, display) = fake_x_server().await;
    let forward = forward(X11Local::new(&display, None, true).unwrap());
    let fake = decode_hex(&forward.request().cookie_hex);

    let (mut remote, channel) = duplex(1024);
    tokio::spawn(async move { forward.serve(channel).await });
    remote
        .write_all(&setup_bytes(b'B', COOKIE_PROTOCOL, &fake))
        .await
        .unwrap();

    let (mut x_conn, _) = listener.accept().await.unwrap();
    let expected = setup_bytes(b'B', b"", b"");
    let mut received = vec![0u8; expected.len()];
    x_conn.read_exact(&mut received).await.unwrap();
    assert_eq!(received, expected);
}

#[tokio::test]
async fn a_wrong_cookie_never_reaches_the_x_server() {
    let (listener, display) = fake_x_server().await;
    let forward = forward(X11Local::new(&display, None, true).unwrap());

    let (mut remote, channel) = duplex(1024);
    let serving = tokio::spawn(async move { forward.serve(channel).await });
    remote
        .write_all(&setup_bytes(b'l', COOKIE_PROTOCOL, &[0; 16]))
        .await
        .unwrap();
    serving.await.unwrap();

    let accepted = timeout(Duration::from_millis(100), listener.accept()).await;
    assert!(accepted.is_err());
    let mut rest = Vec::new();
    assert_eq!(remote.read_to_end(&mut rest).await.unwrap(), 0);
}

#[tokio::test]
async fn untrusted_channels_get_a_cookie_generated_by_the_x_server() {
    let dir = tempfile::tempdir().unwrap();
    let (listener, display) = fake_x_server().await;
    let path = xauthority_file(dir.path(), display_number(&display), b"real");
    let (forward, notices) = noting_forward(X11Local::new(&display, Some(path), false).unwrap());
    let fake = decode_hex(&forward.request().cookie_hex);

    let (mut remote, channel) = duplex(1024);
    tokio::spawn(async move { forward.serve(channel).await });
    remote
        .write_all(&setup_bytes(b'l', COOKIE_PROTOCOL, &fake))
        .await
        .unwrap();
    remote.write_all(b"ping").await.unwrap();

    let (mut security_conn, _) = listener.accept().await.unwrap();
    security_conn
        .write_all(&security_replies(b"generated"))
        .await
        .unwrap();
    let asked_with = read_setup(&mut security_conn).await.unwrap();
    assert!(asked_with.carries_cookie(b"real"));

    let (mut x_conn, _) = listener.accept().await.unwrap();
    let expected = [
        setup_bytes(b'l', COOKIE_PROTOCOL, b"generated"),
        b"ping".to_vec(),
    ]
    .concat();
    let mut received = vec![0u8; expected.len()];
    x_conn.read_exact(&mut received).await.unwrap();
    assert_eq!(received, expected);
    assert!(notices.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_failed_untrusted_cookie_closes_the_channel_and_warns_once() {
    let (listener, display) = fake_x_server().await;
    let (forward, notices) = noting_forward(X11Local::new(&display, None, false).unwrap());
    let forward = Arc::new(forward);
    let fake = decode_hex(&forward.request().cookie_hex);
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = listener.accept().await {
            let _ = conn.write_all(&[0, 0, 11, 0, 0, 0, 0, 0]).await;
        }
    });

    for _ in 0..2 {
        let (mut remote, channel) = duplex(1024);
        let forward = Arc::clone(&forward);
        let serving = tokio::spawn(async move { forward.serve(channel).await });
        remote
            .write_all(&setup_bytes(b'l', COOKIE_PROTOCOL, &fake))
            .await
            .unwrap();
        serving.await.unwrap();
        let mut rest = Vec::new();
        assert_eq!(remote.read_to_end(&mut rest).await.unwrap(), 0);
    }

    let notices = notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("X11 forwarding failed: no untrusted cookie"));
    assert!(notices[0].contains("Use Trusted"));
    assert!(notices[0].starts_with("\r\n") && notices[0].ends_with("\r\n"));
}

#[cfg(unix)]
#[tokio::test]
async fn an_unreachable_x_server_warns_without_blaming_untrusted_mode() {
    let dir = tempfile::tempdir().unwrap();
    let display = format!("{}:0", dir.path().join("none").display());
    let (forward, notices) = noting_forward(X11Local::new(&display, None, false).unwrap());

    let (mut remote, channel) = duplex(1024);
    let serving = tokio::spawn(async move {
        send_fake_setup(&mut remote, &forward).await;
        forward.serve(channel).await;
    });
    serving.await.unwrap();

    let notices = notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("X11 forwarding failed"));
    assert!(!notices[0].contains("Trusted"));
}

#[tokio::test]
async fn an_x_server_that_never_answers_times_out_with_a_warning() {
    let (listener, display) = fake_x_server().await;
    let (forward, notices) = noting_forward(X11Local::new(&display, None, false).unwrap());
    let forward = forward.with_deadline(Duration::from_millis(200));
    let (mut remote, channel) = duplex(1024);
    send_fake_setup(&mut remote, &forward).await;
    let _held = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((conn, _)) = listener.accept().await {
            held.push(conn);
        }
    });

    forward.serve(channel).await;

    let notices = notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("the X server did not answer within"));
}

#[tokio::test]
async fn a_loopback_x_server_gets_this_machines_cookie() {
    use xauthority::tests::entry_for;
    let dir = tempfile::tempdir().unwrap();
    let (listener, display) = fake_x_server().await;
    let number = display_number(&display);
    let hostname = hostname::local_hostname();
    let file = [
        entry_for(0, &[10, 0, 0, 7], number, b"other host"),
        entry_for(256, b"elsewhere", number, b"other machine"),
        entry_for(256, hostname.as_bytes(), number, b"mine"),
    ]
    .concat();
    let path = dir.path().join("Xauthority");
    std::fs::write(&path, file).unwrap();
    let forward = forward(X11Local::new(&display, Some(path), true).unwrap());

    let (mut remote, channel) = duplex(1024);
    send_fake_setup(&mut remote, &forward).await;
    tokio::spawn(async move { forward.serve(channel).await });

    let (mut x_conn, _) = listener.accept().await.unwrap();
    let expected = setup_bytes(b'l', COOKIE_PROTOCOL, b"mine");
    let mut received = vec![0u8; expected.len()];
    x_conn.read_exact(&mut received).await.unwrap();
    assert_eq!(received, expected);
}

#[test]
fn only_the_loopback_addresses_xlib_knows_name_this_machine() {
    use std::net::{Ipv4Addr, Ipv6Addr};
    for ip in [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped()),
    ] {
        assert_eq!(auth_address_of(ip), this_machine(), "{ip}");
    }
    let other_loopback = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    assert_eq!(
        auth_address_of(other_loopback),
        AuthAddress::ip(other_loopback)
    );
}

#[tokio::test]
async fn trusted_without_a_matching_cookie_warns_once_and_still_connects() {
    let dir = tempfile::tempdir().unwrap();
    let (listener, display) = fake_x_server().await;
    let path = xauthority_file(dir.path(), "99999", b"another display");
    let local = X11Local::new(&display, Some(path), true).unwrap();
    let (forward, notices) = noting_forward(local);
    let forward = Arc::new(forward);

    for _ in 0..2 {
        let (mut remote, channel) = duplex(1024);
        send_fake_setup(&mut remote, &forward).await;
        let forward = Arc::clone(&forward);
        tokio::spawn(async move { forward.serve(channel).await });
        let (mut x_conn, _) = listener.accept().await.unwrap();
        let expected = setup_bytes(b'l', b"", b"");
        let mut received = vec![0u8; expected.len()];
        x_conn.read_exact(&mut received).await.unwrap();
        assert_eq!(received, expected);
    }

    let notices = notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    let expected = "[DaSSHboard] X11 forwarding: no X11 cookie found for display";
    assert!(notices[0].contains(expected), "{}", notices[0]);
    assert!(!notices[0].contains("failed"));
}

#[test]
fn the_channel_limit_warning_never_hides_a_later_failure() {
    let local = X11Local::new(":0", None, true).unwrap();
    let (forward, notices) = noting_forward(local);
    forward.warn_channel_limit(32);
    forward.warn_channel_limit(32);
    forward.warn_failure("first failure");
    forward.warn_failure("second failure");

    let notices = notices.lock().unwrap();
    assert_eq!(notices.len(), 2);
    assert!(notices[0].contains("more than 32 X11 connections at once"));
    assert!(notices[1].contains("first failure"));
}

#[test]
fn warning_lines_drop_control_characters() {
    let line = warning_line("bad\x1b[2Jreason\n");
    assert_eq!(
        line,
        "\r\n[DaSSHboard] X11 forwarding failed: bad[2Jreason\r\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn connects_to_a_socket_display() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("X");
    let listener = tokio::net::UnixListener::bind(dir.path().join("X:0")).unwrap();
    let display = format!("{}:0", socket.display());
    let forward = forward(X11Local::new(&display, None, true).unwrap());
    let fake = decode_hex(&forward.request().cookie_hex);

    let (mut remote, channel) = duplex(1024);
    tokio::spawn(async move { forward.serve(channel).await });
    remote
        .write_all(&setup_bytes(b'l', COOKIE_PROTOCOL, &fake))
        .await
        .unwrap();
    assert!(listener.accept().await.is_ok());
}
