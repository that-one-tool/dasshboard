//! Makes a connection we give up on end by itself. russh runs a task of its
//! own before its key exchange ends; dropping our side leaves that task
//! reading from a silent host forever, so its reads must end instead.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::oneshot;

/// Passes `inner` through; reads end of file once its guard was dropped armed.
pub(super) struct Guarded<S> {
    inner: S,
    guard: Guard,
}

enum Guard {
    Armed(oneshot::Receiver<()>),
    Disarmed,
    Abandoned,
}

/// Dropping it ends the stream's reads, unless `disarm` was called.
pub(super) struct AbandonGuard(oneshot::Sender<()>);

impl AbandonGuard {
    pub(super) fn disarm(self) {
        // Fails only if the stream is gone, with nothing left to disarm.
        let _ = self.0.send(());
    }
}

pub(super) fn guard_stream<S>(inner: S) -> (Guarded<S>, AbandonGuard) {
    let (sender, receiver) = oneshot::channel();
    let guarded = Guarded {
        inner,
        guard: Guard::Armed(receiver),
    };
    (guarded, AbandonGuard(sender))
}

impl Guard {
    /// Also registers the reader to be woken when the guard is dropped.
    fn is_abandoned(&mut self, cx: &mut Context<'_>) -> bool {
        if let Guard::Armed(receiver) = self {
            match Pin::new(receiver).poll(cx) {
                Poll::Ready(Ok(())) => *self = Guard::Disarmed,
                Poll::Ready(Err(_)) => *self = Guard::Abandoned,
                Poll::Pending => {}
            }
        }
        matches!(self, Guard::Abandoned)
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Guarded<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        // Filling nothing is how a read reports end of file.
        if self.guard.is_abandoned(cx) {
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Guarded<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, data)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        slices: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, slices)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
    use tokio::time::timeout;

    use super::*;

    fn guarded() -> (Guarded<DuplexStream>, AbandonGuard, DuplexStream) {
        let (stream, peer) = tokio::io::duplex(64);
        let (guarded, guard) = guard_stream(stream);
        (guarded, guard, peer)
    }

    async fn read_some(stream: &mut Guarded<DuplexStream>) -> Vec<u8> {
        let mut buffer = [0u8; 16];
        let count = timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("the read ends")
            .unwrap();
        buffer[..count].to_vec()
    }

    #[tokio::test]
    async fn reads_and_writes_pass_through() {
        let (mut stream, _guard, mut peer) = guarded();
        peer.write_all(b"in").await.unwrap();
        assert_eq!(read_some(&mut stream).await, b"in");

        stream.write_all(b"out").await.unwrap();
        stream.shutdown().await.unwrap();

        let mut received = Vec::new();
        peer.read_to_end(&mut received).await.unwrap();
        assert_eq!(received, b"out");
    }

    #[tokio::test]
    async fn dropping_the_guard_ends_a_waiting_read() {
        let (mut stream, guard, _peer) = guarded();
        let reader = tokio::spawn(async move { read_some(&mut stream).await });
        tokio::task::yield_now().await;

        drop(guard);

        assert_eq!(reader.await.unwrap(), b"");
    }

    #[tokio::test]
    async fn dropping_the_guard_ends_every_later_read() {
        let (mut stream, guard, mut peer) = guarded();
        peer.write_all(b"unread").await.unwrap();

        drop(guard);

        assert_eq!(read_some(&mut stream).await, b"");
        assert_eq!(read_some(&mut stream).await, b"");
    }

    #[tokio::test]
    async fn a_disarmed_guard_changes_nothing() {
        let (mut stream, guard, mut peer) = guarded();
        guard.disarm();

        for message in [b"one", b"two"] {
            peer.write_all(message).await.unwrap();
            assert_eq!(read_some(&mut stream).await, message);
        }
    }
}
