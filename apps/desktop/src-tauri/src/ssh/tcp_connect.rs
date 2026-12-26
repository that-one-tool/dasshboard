//! A tuned TCP connection to a host. Name resolution and the order in which
//! its addresses are tried stay in here.

use std::future::Future;
use std::io;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::error::AppError;

/// Reach `host:port` through the first of its addresses that answers within
/// `per_address`, which bounds the name lookup too.
pub(super) async fn connect_tcp(
    host: &str,
    port: u16,
    per_address: Duration,
    dead_peer_timeout: Option<Duration>,
) -> Result<TcpStream, AppError> {
    let addresses = within(per_address, tokio::net::lookup_host((host, port))).await;
    let connected = match addresses {
        Ok(addresses) => connect_first(addresses, per_address, TcpStream::connect).await,
        Err(failure) => Err(failure),
    };
    let stream = connected.map_err(|failure| failure.into_app_error(host, port))?;
    tune_ssh_socket(&stream, dead_peer_timeout);
    Ok(stream)
}

/// Why the last thing tried did not work.
enum Failure {
    TimedOut,
    Failed(io::Error),
}

impl Failure {
    fn into_app_error(self, host: &str, port: u16) -> AppError {
        AppError::SshConnect(match self {
            Failure::TimedOut => format!("connection to {host}:{port} timed out"),
            Failure::Failed(e) => format!("could not connect to {host}:{port}: {e}"),
        })
    }
}

async fn within<T>(
    limit: Duration,
    work: impl Future<Output = io::Result<T>>,
) -> Result<T, Failure> {
    match timeout(limit, work).await {
        Err(_) => Err(Failure::TimedOut),
        Ok(result) => result.map_err(Failure::Failed),
    }
}

fn no_address() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "could not resolve to any address",
    )
}

/// Try `addresses` in order, each within `per_address`, up to the first that
/// connects.
async fn connect_first<Address, Stream, Attempt>(
    addresses: impl IntoIterator<Item = Address>,
    per_address: Duration,
    mut connect: impl FnMut(Address) -> Attempt,
) -> Result<Stream, Failure>
where
    Attempt: Future<Output = io::Result<Stream>>,
{
    let mut last = Failure::Failed(no_address());
    for address in addresses {
        match within(per_address, connect(address)).await {
            Ok(stream) => return Ok(stream),
            Err(failure) => last = failure,
        }
    }
    Err(last)
}

/// Nagle is turned off (as OpenSSH does): with it, each keystroke waits for
/// the previous one's ACK, a full round trip on a slow link. Best-effort: a
/// socket that refuses an option still works.
fn tune_ssh_socket(stream: &TcpStream, dead_peer_timeout: Option<Duration>) {
    let _ = stream.set_nodelay(true);
    set_dead_peer_timeout(stream, dead_peer_timeout);
}

/// Drops a half-open link with data in flight (after sleep or a network
/// change) instead of the kernel's ~15 min of retries, but never before the
/// SSH keepalive would. `None` (keepalive off) leaves the kernel default.
#[cfg(target_os = "linux")]
fn set_dead_peer_timeout(stream: &TcpStream, timeout: Option<Duration>) {
    let Some(timeout) = timeout else {
        return;
    };
    let _ = socket2::SockRef::from(stream).set_tcp_user_timeout(Some(timeout));
}

/// Not set on macOS/Windows; SSH keepalive covers them.
#[cfg(not(target_os = "linux"))]
fn set_dead_peer_timeout(_stream: &TcpStream, _timeout: Option<Duration>) {}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::net::TcpListener;

    use super::*;

    const LIMIT: Duration = Duration::from_millis(100);

    /// What one address does when tried.
    #[derive(Clone, Copy)]
    enum Address {
        Hangs,
        Refuses(&'static str),
        Connects(u8),
    }

    async fn try_address(address: Address) -> io::Result<u8> {
        match address {
            Address::Hangs => std::future::pending().await,
            Address::Refuses(reason) => Err(io::Error::other(reason)),
            Address::Connects(id) => Ok(id),
        }
    }

    async fn attempt<const N: usize>(addresses: [Address; N]) -> Result<u8, String> {
        connect_first(addresses, LIMIT, try_address)
            .await
            .map_err(|failure| failure.into_app_error("h", 22).to_string())
    }

    fn connect_error(message: &str) -> Result<u8, String> {
        Err(AppError::SshConnect(message.to_string()).to_string())
    }

    #[tokio::test]
    async fn a_hanging_address_does_not_keep_the_next_from_connecting() {
        let connected = attempt([Address::Hangs, Address::Connects(2)]).await;
        assert_eq!(connected, Ok(2));
    }

    #[tokio::test]
    async fn a_refused_address_does_not_keep_the_next_from_connecting() {
        let connected = attempt([Address::Refuses("no"), Address::Connects(2)]).await;
        assert_eq!(connected, Ok(2));
    }

    #[tokio::test]
    async fn addresses_that_all_hang_time_out() {
        let failed = attempt([Address::Hangs, Address::Hangs]).await;
        assert_eq!(failed, connect_error("connection to h:22 timed out"));
    }

    #[tokio::test]
    async fn the_last_address_tried_gives_the_error() {
        let failed = attempt([Address::Hangs, Address::Refuses("last")]).await;
        assert_eq!(failed, connect_error("could not connect to h:22: last"));
    }

    #[tokio::test]
    async fn a_name_without_addresses_is_an_error() {
        let failed = attempt([]).await;
        assert_eq!(
            failed,
            connect_error("could not connect to h:22: could not resolve to any address")
        );
    }

    #[tokio::test]
    async fn no_address_is_tried_after_one_connected() {
        let tried = Mutex::new(Vec::new());
        let addresses = [1, 2, 3];
        let connected = connect_first(addresses, LIMIT, |id| {
            tried.lock().unwrap().push(id);
            try_address(match id {
                1 => Address::Refuses("no"),
                id => Address::Connects(id),
            })
        })
        .await;

        assert!(matches!(connected, Ok(2)));
        assert_eq!(*tried.lock().unwrap(), [1, 2]);
    }

    async fn connect_to_listener(dead_peer_timeout: Option<Duration>) -> TcpStream {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        connect_tcp("127.0.0.1", port, Duration::from_secs(5), dead_peer_timeout)
            .await
            .expect("connects")
    }

    #[tokio::test]
    async fn a_refused_port_names_the_host_and_port() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let error = connect_tcp("127.0.0.1", port, Duration::from_secs(5), None)
            .await
            .expect_err("refused");

        let expected = format!("could not connect to 127.0.0.1:{port}: ");
        assert!(error.to_string().contains(&expected), "{error}");
    }

    #[tokio::test]
    async fn the_ssh_socket_sends_small_writes_without_delay() {
        let stream = connect_to_listener(None).await;

        assert!(
            stream.nodelay().unwrap(),
            "Nagle must be off for keystrokes"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_ssh_socket_gives_up_on_a_silent_peer_with_the_keepalive() {
        let stream = connect_to_listener(Some(Duration::from_secs(60))).await;

        let user_timeout = socket2::SockRef::from(&stream).tcp_user_timeout();
        assert_eq!(user_timeout.unwrap(), Some(Duration::from_secs(60)));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_ssh_socket_keeps_the_kernel_timeout_without_keepalive() {
        let stream = connect_to_listener(None).await;

        let user_timeout = socket2::SockRef::from(&stream).tcp_user_timeout();
        assert_eq!(user_timeout.unwrap(), None);
    }
}
