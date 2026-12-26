//! The jump host's channel a target connection rides on, as a byte stream
//! that also tells when the jump host closed it. russh's own stream ends at
//! EOF and drops the close that follows: a client that says goodbye before it
//! arrives resets the connection.

use russh::{client, Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, DuplexStream};
use tokio::task::JoinHandle;
use tokio::time::sleep;

use super::close::CLOSE_GRACE;

/// The stream, and the task that ends once the channel is closed. Our own
/// close only answers the jump host's (russh sends it): sent first, russh
/// would ignore theirs.
pub(super) fn open_jump_stream(channel: Channel<client::Msg>) -> (DuplexStream, JoinHandle<()>) {
    let (incoming, outgoing) = channel.split();
    let (stream, far_end) = tokio::io::duplex(64 * 1024);
    let closed = tokio::spawn(carry_until_closed(incoming, outgoing, far_end));
    (stream, closed)
}

/// Move the bytes both ways until the jump host closes the channel, or for
/// `CLOSE_GRACE` after our EOF if it never does.
async fn carry_until_closed(
    incoming: ChannelReadHalf,
    outgoing: ChannelWriteHalf<client::Msg>,
    far_end: DuplexStream,
) {
    let (from_target, to_target) = tokio::io::split(far_end);
    tokio::select! {
        () = receive_until_closed(incoming, to_target) => {}
        () = send_to_end(outgoing, from_target) => {}
    }
}

async fn send_to_end(outgoing: ChannelWriteHalf<client::Msg>, from_target: impl AsyncRead + Unpin) {
    // A failure means the channel or its connection is gone.
    let _ = outgoing.data(from_target).await;
    let _ = outgoing.eof().await;
    sleep(CLOSE_GRACE).await;
}

/// Keeps receiving once nobody reads, or the close would never be seen.
async fn receive_until_closed(
    mut incoming: ChannelReadHalf,
    mut to_target: impl AsyncWrite + Unpin,
) {
    let is_before_close = |message: &ChannelMsg| !matches!(message, ChannelMsg::Close);
    while let Some(message) = incoming.wait().await.filter(is_before_close) {
        pass_on(message, &mut to_target).await;
    }
}

async fn pass_on(message: ChannelMsg, to_target: &mut (impl AsyncWrite + Unpin)) {
    match message {
        ChannelMsg::Data { data } => {
            let _ = to_target.write_all(&data).await;
        }
        ChannelMsg::Eof => {
            let _ = to_target.shutdown().await;
        }
        _ => {}
    }
}
