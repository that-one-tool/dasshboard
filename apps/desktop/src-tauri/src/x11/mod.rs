//! X11 forwarding (`ssh -X`/`-Y`). The server gets a fake cookie; each X11
//! channel it opens must present it, and is then relayed to the local X server
//! with another cookie, so the real one never leaves this machine (OpenSSH's
//! spoofing). Trusted (`-Y`) swaps in the real cookie: full access to the
//! display. Untrusted (`-X`) swaps in a fresh one the X server limits through
//! its SECURITY extension.

mod display;
mod hostname;
mod security;
mod setup;
mod xauthority;

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use uuid::Uuid;

pub(crate) use display::{DisplayAddress, LocalDisplay};

use crate::relay::{bridge, Pace};
use security::generate_untrusted_cookie;
use setup::{read_setup, ClientSetup};
use xauthority::AuthAddress;

/// A client that never finishes its setup must not hold a channel slot; nor
/// must an X server that never answers.
const SETUP_TIMEOUT: Duration = Duration::from_secs(10);

/// Shows the user a line of text (the session's terminal).
pub(crate) type Notice = Box<dyn Fn(&str) + Send + Sync>;

/// The local X server: its display, the file holding its cookie, and whether
/// forwarded clients are trusted.
#[derive(Debug, Clone)]
pub struct X11Local {
    display: LocalDisplay,
    xauthority: Option<PathBuf>,
    trusted: bool,
}

/// What `run_shell` sends in its `x11-req`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct X11Request {
    pub(crate) protocol: &'static str,
    pub(crate) cookie_hex: String,
    pub(crate) screen: u32,
}

/// One session's forwarding: the local X server and the fake cookie given to
/// the remote.
pub(crate) struct X11Forward {
    local: X11Local,
    fake_cookie: [u8; 16],
    notice: Notice,
    /// Each kind of problem is told once, so one kind never hides another.
    failure_warned: AtomicBool,
    cookie_warned: AtomicBool,
    limit_warned: AtomicBool,
    deadline: Duration,
}

trait XStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> XStream for T {}

/// The line `ssh` would print about an X11 problem, without control
/// characters (the reason may come from the X server).
pub(crate) fn warning_line(reason: &str) -> String {
    note_line(&format!("X11 forwarding failed: {reason}"))
}

/// A line about X11 that is not a failure.
fn note_line(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    format!("\r\n[DaSSHboard] {text}\r\n")
}

impl X11Local {
    /// From `$DISPLAY` and `$XAUTHORITY`/`$HOME` (`%USERPROFILE%`). The error says why there
    /// is no display.
    pub fn from_env(trusted: bool) -> Result<X11Local, String> {
        let var = |name| std::env::var(name).ok();
        let display = display::display_from(var("DISPLAY").as_deref())?;
        // Windows rarely sets HOME.
        let home = var("HOME").or_else(|| var("USERPROFILE"));
        let xauthority = xauthority::xauthority_path(var("XAUTHORITY").as_deref(), home.as_deref());
        Ok(X11Local {
            display,
            xauthority,
            trusted,
        })
    }

    /// An explicit display, for tests.
    pub fn new(display: &str, xauthority: Option<PathBuf>, trusted: bool) -> Option<X11Local> {
        Some(X11Local {
            display: display::parse_display(display)?,
            xauthority,
            trusted,
        })
    }

    async fn read_cookie(&self, server: &AuthAddress) -> Option<Vec<u8>> {
        let path = self.xauthority.clone()?;
        let file = tokio::task::spawn_blocking(move || std::fs::read(path))
            .await
            .ok()?
            .ok()?;
        xauthority::find_cookie(&file, server, self.display.number)
    }

    /// A connection to the X server, and how Xauthority names that server.
    async fn connect(&self) -> io::Result<(Box<dyn XStream>, AuthAddress)> {
        match &self.display.address {
            DisplayAddress::Socket(path) => {
                Ok((Box::new(connect_socket(path).await?), this_machine()))
            }
            DisplayAddress::Tcp { host, port } => connect_tcp(host, *port).await,
        }
    }
}

async fn connect_tcp(host: &str, port: u16) -> io::Result<(Box<dyn XStream>, AuthAddress)> {
    let stream = TcpStream::connect((host, port)).await?;
    let server = auth_address_of(stream.peer_addr()?.ip());
    Ok((Box::new(stream), server))
}

/// Like libxcb, names 127.0.0.1 and ::1 (only) like a local X server: by
/// hostname.
fn auth_address_of(ip: IpAddr) -> AuthAddress {
    let canonical = ip.to_canonical();
    if canonical == Ipv4Addr::LOCALHOST || canonical == Ipv6Addr::LOCALHOST {
        return this_machine();
    }
    AuthAddress::ip(ip)
}

fn this_machine() -> AuthAddress {
    AuthAddress::local(&hostname::local_hostname())
}

impl X11Forward {
    /// `notice` tells the user, once, when forwarding fails.
    pub(crate) fn new(local: X11Local, notice: Notice) -> X11Forward {
        X11Forward {
            local,
            // v4 UUIDs come from the OS CSPRNG (122 random bits): plenty for
            // a cookie that only has to be unguessable.
            fake_cookie: *Uuid::new_v4().as_bytes(),
            notice,
            failure_warned: AtomicBool::new(false),
            cookie_warned: AtomicBool::new(false),
            limit_warned: AtomicBool::new(false),
            deadline: SETUP_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_deadline(self, deadline: Duration) -> X11Forward {
        X11Forward { deadline, ..self }
    }

    pub(crate) fn request(&self) -> X11Request {
        X11Request {
            protocol: "MIT-MAGIC-COOKIE-1",
            cookie_hex: hex(&self.fake_cookie),
            screen: self.local.display.screen,
        }
    }

    /// Relay one server-opened X11 channel to the local X server. Failures
    /// end only this channel.
    pub(crate) async fn serve<S>(&self, channel: S)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        if let Err(err) = self.try_serve(channel).await {
            crate::app_log::channel_ended("X11 forwarding", &err);
        }
    }

    /// Tell the user why a channel failed, the first time only: one failure
    /// tends to repeat for every window.
    pub(crate) fn warn_failure(&self, reason: &str) {
        self.warn_once(&self.failure_warned, warning_line(reason));
    }

    /// Tell the user, once, that a window was refused for going over `limit`.
    pub(crate) fn warn_channel_limit(&self, limit: usize) {
        let reason = format!("more than {limit} X11 connections at once");
        self.warn_once(&self.limit_warned, warning_line(&reason));
    }

    /// Trusted mode without a cookie still tries (an X server may need
    /// none), but a refusal would only reach the remote program.
    fn warn_if_no_cookie(&self, found: bool) {
        if found {
            return;
        }
        let number = self.local.display.number;
        let text =
            format!("X11 forwarding: no X11 cookie found for display {number}; trying without one");
        self.warn_once(&self.cookie_warned, note_line(&text));
    }

    fn no_answer(&self) -> io::Error {
        let message = format!("the X server did not answer within {:?}", self.deadline);
        io::Error::new(io::ErrorKind::TimedOut, message)
    }

    fn warn_once(&self, warned: &AtomicBool, line: String) {
        if warned.swap(true, Ordering::Relaxed) {
            return;
        }
        (self.notice)(&line);
    }

    async fn try_serve<S>(&self, mut channel: S) -> io::Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let setup = self.read_client_setup(&mut channel).await?;
        let x_server = self.open_x_server_in_time(&setup).await?;
        bridge(x_server, channel, Pace::DEFAULT).await
    }

    /// The remote client's setup, once it shows the fake cookie.
    async fn read_client_setup<S>(&self, channel: &mut S) -> io::Result<ClientSetup>
    where
        S: AsyncRead + Unpin,
    {
        let setup = timeout(self.deadline, read_setup(channel)).await??;
        if !setup.carries_cookie(&self.fake_cookie) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "wrong X11 cookie",
            ));
        }
        Ok(setup)
    }

    /// [`Self::open_x_server`] within the deadline; the user hears of a failure.
    async fn open_x_server_in_time(&self, setup: &ClientSetup) -> io::Result<Box<dyn XStream>> {
        timeout(self.deadline, self.open_x_server(setup))
            .await
            .unwrap_or_else(|_| Err(self.no_answer()))
            .inspect_err(|err| self.warn_failure(&err.to_string()))
    }

    /// A connection to the X server that has been sent the client's setup,
    /// with the cookie of this forwarding's mode. Untrusted mode never falls
    /// back to the real cookie.
    async fn open_x_server(&self, setup: &ClientSetup) -> io::Result<Box<dyn XStream>> {
        let (x_server, server) = self.local.connect().await?;
        let real = self.local.read_cookie(&server).await;
        if self.local.trusted {
            self.warn_if_no_cookie(real.is_some());
            return send_setup(x_server, setup.with_cookie(real.as_deref())).await;
        }
        self.open_untrusted(x_server, setup, real.as_deref()).await
    }

    /// `generator` asks the X server for an untrusted cookie; a second
    /// connection carries the client's setup with it.
    async fn open_untrusted(
        &self,
        generator: Box<dyn XStream>,
        setup: &ClientSetup,
        real: Option<&[u8]>,
    ) -> io::Result<Box<dyn XStream>> {
        let generated = generate_untrusted_cookie(generator, real)
            .await
            .map_err(untrusted_failure)?;
        let (x_server, _) = self.local.connect().await?;
        send_setup(x_server, setup.with_cookie(Some(&generated))).await
    }
}

async fn send_setup(
    mut x_server: Box<dyn XStream>,
    setup: Vec<u8>,
) -> io::Result<Box<dyn XStream>> {
    x_server.write_all(&setup).await?;
    Ok(x_server)
}

fn untrusted_failure(err: io::Error) -> io::Error {
    io::Error::new(
        err.kind(),
        format!("no untrusted cookie ({err}). Use Trusted in the device settings."),
    )
}

#[cfg(unix)]
async fn connect_socket(path: &std::path::Path) -> io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(path).await
}

#[cfg(windows)]
async fn connect_socket(_path: &std::path::Path) -> io::Result<TcpStream> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "X11 display sockets are not supported on Windows",
    ))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests;
