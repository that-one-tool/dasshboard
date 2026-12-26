use super::TestServerHandler;
use russh::keys::{HashAlg, PrivateKey};
use russh::server::{self, Auth};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

/* ------------------------------------------------------------------------- *
 * In-process russh test server
 * ------------------------------------------------------------------------- */

/// Throwaway ed25519 host key for the in-process test server. Generated once
/// with `ssh-keygen -t ed25519 -N ""`; it exists only to give the test server
/// an identity so the host-key path can run. It guards nothing real.
pub(crate) const TEST_HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACBRJ4iDGzJs43jMYshJeoVYmLVyzKFUnuLM0lqnhikkMAAAAJhcQzNPXEMz
TwAAAAtzc2gtZWQyNTUxOQAAACBRJ4iDGzJs43jMYshJeoVYmLVyzKFUnuLM0lqnhikkMA
AAAEBJ+yZPhKmtZJdowQFduvg+YkS2ChSegtIL5qTB3NLAL1EniIMbMmzjeMxiyEl6hViY
tXLMoVSe4szSWqeGKSQwAAAAFGRhc3NoYm9hcmQtdGVzdC1ob3N0AQ==
-----END OPENSSH PRIVATE KEY-----
";

pub(crate) const TEST_USER: &str = "tester";
pub(crate) const TEST_PASSWORD: &str = "correct-horse";
/// A `direct-tcpip` target the test server refuses (`ConnectFailed`).
pub(crate) const REFUSED_HOST: &str = "refused.test";

/// SHA256 fingerprint of [`TEST_HOST_KEY`], as russh renders it.
pub(crate) fn server_fingerprint() -> String {
    let key = PrivateKey::from_openssh(TEST_HOST_KEY).expect("valid test host key");
    key.public_key().fingerprint(HashAlg::Sha256).to_string()
}

#[derive(Clone)]
pub(crate) struct TestServer {
    pub(crate) password: String,
    /// When true, a `direct-tcpip` channel is bridged to a real TCP connection
    /// to the requested target (a working jump host for the ProxyJump test);
    /// when false, the channel is left to the echo `data` handler (the tunnel
    /// test's simple "remote service").
    pub(crate) bridge_direct_tcpip: bool,
    /// When set, the server opens an `auth-agent@openssh.com` channel back to the
    /// client on shell request and reports (via this sender) whether the client
    /// accepted it — used by the agent-forwarding tests to observe the client's
    /// accept/reject gate. `None` for every other test.
    pub(crate) agent_probe: Option<mpsc::UnboundedSender<bool>>,
    /// When set, echoed bytes go back in packets of at most this many bytes
    /// (a chatty remote); `None` echoes each received chunk as one packet.
    pub(crate) echo_chunk: Option<usize>,
    /// `ssh -R` misbehaviours: listen but answer "refused" (as a grant that
    /// arrives after the client gave up looks), never answer a cancel, and
    /// never answer a listen.
    pub(crate) refuse_remote_listen: bool,
    pub(crate) stall_cancel: bool,
    pub(crate) stall_listen: bool,
    /// When set, the server opens a `forwarded-tcpip` channel the client never
    /// asked for (on shell request, or for the port after a granted one) and
    /// reports whether the client accepted it.
    pub(crate) forward_probe: Option<mpsc::UnboundedSender<bool>>,
    /// A shell that stops reading: `data` never returns, so the server sends
    /// no more window adjusts and the client's writes block for good.
    pub(crate) stall_reads: bool,
    /// Receives every connection that ended in an error — as a client
    /// dropping the socket without an SSH disconnect does.
    pub(crate) session_errors: Option<mpsc::UnboundedSender<String>>,
    /// When set, the server opens every channel type a client never asks the
    /// server for (on shell request) and reports each type and whether the
    /// client accepted it.
    pub(crate) stray_probe: Option<mpsc::UnboundedSender<(&'static str, bool)>>,
    /// How the server uses keyboard-interactive auth, if at all.
    pub(crate) kbd: Option<KbdScenario>,
    /// When set, reports on shell request the X11 cookie the client asked
    /// for (`None` without an `x11-req`), then opens an X11 channel with it.
    pub(crate) x11_probe: Option<mpsc::UnboundedSender<Option<String>>>,
    /// When set, opens this many X11 channels on shell request (never sending
    /// a setup) and reports how many the client accepted.
    pub(crate) x11_flood: Option<(usize, mpsc::UnboundedSender<usize>)>,
    /// When set, a jump host opens an X11 channel back on each `direct-tcpip`
    /// and reports whether the client accepted it.
    pub(crate) jump_x11_probe: Option<mpsc::UnboundedSender<bool>>,
    /// When set, a jump host is slow to close a finished `direct-tcpip` channel
    /// and reports whether the client was still connected by then.
    pub(crate) jump_close_probe: Option<mpsc::UnboundedSender<bool>>,
    /// When set, a jump host never closes a `direct-tcpip` channel, and is told
    /// when the client's connection ended.
    pub(crate) jump_keeps_channel: Option<mpsc::UnboundedSender<()>>,
    /// A jump host that stops reading once it forwarded this many bytes.
    pub(crate) stall_jump_after: Option<usize>,
    /// Told each time a stalled server (`stall_reads`, `stall_jump_after`)
    /// stops reading.
    pub(crate) frozen: Option<mpsc::UnboundedSender<()>>,
    /// Told each PTY size the client asks for: on open, then on each resize.
    pub(crate) pty_sizes: Option<mpsc::UnboundedSender<PtySize>>,
}

/// A PTY size a client asked the server for, `(cols, rows)`.
#[derive(Debug, PartialEq)]
pub(crate) enum PtySize {
    Opened(u32, u32),
    Resized(u32, u32),
}

/// The one-time code a keyboard-interactive test server expects.
pub(crate) const TEST_CODE: &str = "424242";

/// Plain `password` auth is refused; keyboard-interactive asks for the
/// password, then (PAM + one-time code) for a code. russh's server can't
/// report a partial success, so the two factors share one conversation.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum KbdScenario {
    PasswordThroughKbd,
    PasswordThenCode,
}

pub(crate) const PASSWORD_QUESTION: &str = "Password: ";
pub(crate) const CODE_QUESTION: &str = "Verification code: ";

pub(crate) fn kbd_question(question: &'static str) -> Auth {
    Auth::Partial {
        name: "".into(),
        instructions: "".into(),
        prompts: vec![(question.into(), false)].into(),
    }
}

impl TestServer {
    pub(crate) fn new(password: &str) -> Self {
        TestServer {
            password: password.to_string(),
            bridge_direct_tcpip: false,
            agent_probe: None,
            echo_chunk: None,
            refuse_remote_listen: false,
            stall_cancel: false,
            stall_listen: false,
            forward_probe: None,
            stall_reads: false,
            session_errors: None,
            stray_probe: None,
            kbd: None,
            x11_probe: None,
            x11_flood: None,
            jump_x11_probe: None,
            jump_close_probe: None,
            jump_keeps_channel: None,
            stall_jump_after: None,
            frozen: None,
            pty_sizes: None,
        }
    }
}

impl server::Server for TestServer {
    type Handler = TestServerHandler;
    fn new_client(&mut self, _peer: Option<std::net::SocketAddr>) -> TestServerHandler {
        TestServerHandler {
            password: self.password.clone(),
            bridge_direct_tcpip: self.bridge_direct_tcpip,
            agent_probe: self.agent_probe.clone(),
            echo_chunk: self.echo_chunk,
            refuse_remote_listen: self.refuse_remote_listen,
            stall_cancel: self.stall_cancel,
            stall_listen: self.stall_listen,
            forward_probe: self.forward_probe.clone(),
            stall_reads: self.stall_reads,
            stray_probe: self.stray_probe.clone(),
            kbd: self.kbd,
            x11_probe: self.x11_probe.clone(),
            x11_flood: self.x11_flood.clone(),
            jump_x11_probe: self.jump_x11_probe.clone(),
            jump_close_probe: self.jump_close_probe.clone(),
            jump_keeps_channel: self.jump_keeps_channel.clone(),
            stall_jump_after: self.stall_jump_after,
            frozen: self.frozen.clone(),
            pty_sizes: self.pty_sizes.clone(),
            jump_bytes: 0,
            x11_cookie: None,
            kbd_answers: 0,
            remote_listeners: HashMap::new(),
            forwarded: Arc::default(),
        }
    }

    fn handle_session_error(&mut self, error: russh::Error) {
        if let Some(tx) = &self.session_errors {
            let _ = tx.send(error.to_string());
        }
    }
}
