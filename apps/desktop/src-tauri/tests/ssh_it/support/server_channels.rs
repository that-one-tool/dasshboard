use russh::server;
use russh::ChannelId;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

/// Open each channel type a client never asks for and report whether the
/// client accepted it.
pub(crate) fn probe_stray_channels(
    handle: server::Handle,
    probe: mpsc::UnboundedSender<(&'static str, bool)>,
) {
    tokio::spawn(async move {
        let opened = handle.channel_open_session().await.is_ok();
        let _ = probe.send(("session", opened));
        let opened = handle
            .channel_open_direct_tcpip("127.0.0.1", 22, "127.0.0.1", 40000)
            .await
            .is_ok();
        let _ = probe.send(("direct-tcpip", opened));
        let opened = handle
            .channel_open_direct_streamlocal("/tmp/s")
            .await
            .is_ok();
        let _ = probe.send(("direct-streamlocal", opened));
        let opened = handle
            .channel_open_forwarded_streamlocal("/tmp/s")
            .await
            .is_ok();
        let _ = probe.send(("forwarded-streamlocal", opened));
        let opened = handle.channel_open_x11("127.0.0.1", 6000).await.is_ok();
        let _ = probe.send(("x11", opened));
    });
}

/// Stand in for a remote X client: open an X11 channel and send a setup
/// carrying `cookie_hex`, then `ping`. Its bytes are never echoed.
pub(crate) fn open_x11_client(
    handle: server::Handle,
    cookie_hex: String,
    forwarded: Arc<Mutex<HashSet<ChannelId>>>,
) {
    tokio::spawn(async move {
        let Ok(channel) = handle.channel_open_x11("127.0.0.1", 40000).await else {
            return;
        };
        forwarded.lock().unwrap().insert(channel.id());
        let setup = x11_setup(&decode_hex(&cookie_hex));
        let _ = channel.data(&[setup, b"ping".to_vec()].concat()[..]).await;
        // Hold the channel open until the test ends.
        std::future::pending::<()>().await;
    });
}

/// Open `count` X11 channels and hold them without sending a setup, then
/// report how many the client accepted.
pub(crate) fn flood_x11(handle: server::Handle, count: usize, probe: mpsc::UnboundedSender<usize>) {
    tokio::spawn(async move {
        let mut held = Vec::new();
        for _ in 0..count {
            if let Ok(channel) = handle.channel_open_x11("127.0.0.1", 40000).await {
                held.push(channel);
            }
        }
        let _ = probe.send(held.len());
        std::future::pending::<()>().await;
    });
}

const X11_COOKIE_PROTOCOL: &[u8] = b"MIT-MAGIC-COOKIE-1";

/// A little-endian X11 connection setup carrying `cookie`.
pub(crate) fn x11_setup(cookie: &[u8]) -> Vec<u8> {
    let pad = |len: usize| vec![0u8; len.next_multiple_of(4) - len];
    let len = |bytes: &[u8]| u16::try_from(bytes.len()).unwrap().to_le_bytes();
    [
        vec![b'l', 0, 11, 0, 0, 0],
        len(X11_COOKIE_PROTOCOL).to_vec(),
        len(cookie).to_vec(),
        vec![0, 0],
        X11_COOKIE_PROTOCOL.to_vec(),
        pad(X11_COOKIE_PROTOCOL.len()),
        cookie.to_vec(),
        pad(cookie.len()),
    ]
    .concat()
}

/// An Xauthority file holding `cookie` for display `number`.
pub(crate) fn xauthority_with(number: u16, cookie: &[u8]) -> Vec<u8> {
    let number = number.to_string();
    // FamilyWild: whatever address the X server is reached at.
    let mut out = 65535u16.to_be_bytes().to_vec();
    for field in [
        b"".as_slice(),
        number.as_bytes(),
        X11_COOKIE_PROTOCOL,
        cookie,
    ] {
        out.extend_from_slice(&u16::try_from(field.len()).unwrap().to_be_bytes());
        out.extend_from_slice(field);
    }
    out
}

pub(crate) fn decode_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

/// Open a `forwarded-tcpip` channel for `port` and report whether the client
/// accepted it (it should only accept one for a port it asked for).
pub(crate) fn probe_forwarded(
    handle: server::Handle,
    port: u32,
    probe: mpsc::UnboundedSender<bool>,
) {
    tokio::spawn(async move {
        let opened = handle
            .channel_open_forwarded_tcpip("localhost", port, "127.0.0.1", 40000)
            .await;
        let _ = probe.send(opened.is_ok());
    });
}

/// Accept connections on a granted remote forward's port and carry each one
/// over a `forwarded-tcpip` channel to the client; a channel the client
/// refuses drops the connection.
pub(crate) async fn serve_remote_forward(
    listener: TcpListener,
    handle: server::Handle,
    address: String,
    port: u32,
    forwarded: Arc<Mutex<HashSet<ChannelId>>>,
) {
    while let Ok((mut tcp, peer)) = listener.accept().await {
        let opened = handle
            .channel_open_forwarded_tcpip(
                address.clone(),
                port,
                peer.ip().to_string(),
                u32::from(peer.port()),
            )
            .await;
        let Ok(channel) = opened else { continue };
        forwarded.lock().unwrap().insert(channel.id());
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
        });
    }
}
