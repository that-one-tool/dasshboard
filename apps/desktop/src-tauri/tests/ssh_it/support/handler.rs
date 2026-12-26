use super::{
    flood_x11, kbd_question, open_x11_client, probe_forwarded, probe_stray_channels,
    serve_remote_forward, KbdScenario, PtySize, CODE_QUESTION, PASSWORD_QUESTION, REFUSED_HOST,
    TEST_CODE, TEST_USER,
};
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, ChannelOpenFailure, MethodKind, MethodSet};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

pub(crate) struct TestServerHandler {
    pub(crate) password: String,
    pub(crate) bridge_direct_tcpip: bool,
    pub(crate) agent_probe: Option<mpsc::UnboundedSender<bool>>,
    pub(crate) echo_chunk: Option<usize>,
    pub(crate) refuse_remote_listen: bool,
    pub(crate) stall_cancel: bool,
    pub(crate) stall_listen: bool,
    pub(crate) forward_probe: Option<mpsc::UnboundedSender<bool>>,
    pub(crate) stall_reads: bool,
    pub(crate) stray_probe: Option<mpsc::UnboundedSender<(&'static str, bool)>>,
    pub(crate) kbd: Option<KbdScenario>,
    pub(crate) x11_probe: Option<mpsc::UnboundedSender<Option<String>>>,
    pub(crate) x11_flood: Option<(usize, mpsc::UnboundedSender<usize>)>,
    pub(crate) jump_x11_probe: Option<mpsc::UnboundedSender<bool>>,
    pub(crate) jump_close_probe: Option<mpsc::UnboundedSender<bool>>,
    pub(crate) jump_keeps_channel: Option<mpsc::UnboundedSender<()>>,
    pub(crate) stall_jump_after: Option<usize>,
    pub(crate) frozen: Option<mpsc::UnboundedSender<()>>,
    pub(crate) pty_sizes: Option<mpsc::UnboundedSender<PtySize>>,
    /// Bytes forwarded so far as a jump host.
    pub(crate) jump_bytes: usize,
    /// The cookie of this connection's `x11-req`, if any.
    pub(crate) x11_cookie: Option<String>,
    /// Keyboard-interactive answers accepted so far on this connection.
    pub(crate) kbd_answers: usize,
    /// `ssh -R`: one real listener per granted `tcpip-forward`, by port.
    pub(crate) remote_listeners: HashMap<u32, tokio::task::JoinHandle<()>>,
    /// The `forwarded-tcpip` channels opened back to the client: their bytes
    /// are bridged to the server-side connection, never echoed.
    pub(crate) forwarded: Arc<Mutex<HashSet<ChannelId>>>,
}

impl TestServerHandler {
    fn report_pty_size(&self, size: PtySize) {
        if let Some(tx) = &self.pty_sizes {
            let _ = tx.send(size);
        }
    }
}

/// Like OpenSSH, stop listening for a client's remote forwards once it's gone.
impl Drop for TestServerHandler {
    fn drop(&mut self) {
        for listener in self.remote_listeners.values() {
            listener.abort();
        }
        if let Some(gone) = &self.jump_keeps_channel {
            let _ = gone.send(());
        }
    }
}

impl TestServerHandler {
    async fn stall_jump_once_past_limit(&mut self, received: usize) {
        let Some(limit) = self.stall_jump_after else {
            return;
        };
        self.jump_bytes += received;
        if self.jump_bytes > limit {
            self.freeze().await;
        }
    }

    /// Stop reading for good, telling the test so.
    async fn freeze(&self) {
        if let Some(frozen) = &self.frozen {
            let _ = frozen.send(());
        }
        std::future::pending::<()>().await;
    }
}

impl server::Handler for TestServerHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if self.kbd.is_some() {
            return Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::from(&[MethodKind::KeyboardInteractive][..])),
                partial_success: false,
            });
        }
        if user == TEST_USER && password == self.password {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(scenario) = self.kbd else {
            return Ok(Auth::reject());
        };
        let Some(mut response) = response else {
            self.kbd_answers = 0;
            return Ok(kbd_question(PASSWORD_QUESTION));
        };
        let expected = [self.password.as_str(), TEST_CODE][self.kbd_answers.min(1)];
        if response.next().as_deref() != Some(expected.as_bytes()) {
            return Ok(Auth::reject());
        }
        self.kbd_answers += 1;
        let wants_code = scenario == KbdScenario::PasswordThenCode && self.kbd_answers == 1;
        Ok(if wants_code {
            kbd_question(CODE_QUESTION)
        } else {
            Auth::Accept
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    /// Accept a `direct-tcpip` (local-forward) channel so the tunnel integration
    /// test can round-trip bytes. The default impl rejects by dropping the reply
    /// handle, so this override is required. Bytes sent on the channel are echoed
    /// back by the shared `data` handler below — enough to prove the tunnel
    /// carries traffic end to end (the "remote service" is a simple echo).
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // Lets the SOCKS tests see how a refused `direct-tcpip` is reported.
        if host_to_connect == REFUSED_HOST {
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        }
        reply.accept().await;
        if let Some(probe) = &self.jump_x11_probe {
            let (handle, probe) = (session.handle(), probe.clone());
            tokio::spawn(async move {
                let opened = handle.channel_open_x11("127.0.0.1", 40000).await.is_ok();
                let _ = probe.send(opened);
            });
        }
        if self.bridge_direct_tcpip {
            // Jump-host mode: actually connect to the requested target and pump
            // bytes both ways, so the client can complete a full SSH handshake
            // with the *target* server over this channel (that is what makes us
            // a real ProxyJump hop rather than an echo).
            let host = host_to_connect.to_string();
            let port = port_to_connect as u16;
            let (handle, id) = (session.handle(), channel.id());
            let close_probe = self.jump_close_probe.clone();
            let keeps_channel = self.jump_keeps_channel.is_some();
            tokio::spawn(async move {
                if let Ok(mut tcp) = TcpStream::connect((host.as_str(), port)).await {
                    let _ = tcp.set_nodelay(true);
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
                    if let Some(probe) = close_probe {
                        // A far jump host: its channel close comes well after its EOF.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let _ = probe.send(handle.eof(id).await.is_ok());
                    }
                    if keeps_channel {
                        // Holds `stream`: dropping it would close the channel.
                        std::future::pending::<()>().await;
                    }
                }
            });
        } else {
            // Echo mode: drop the channel; the shared `data` handler echoes the
            // bytes back (the tunnel integration test's "remote service").
            drop(channel);
        }
        Ok(())
    }

    /// A real `ssh -R` listen on loopback; a port already taken is refused.
    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if self.stall_listen {
            // Blocks this connection's server loop: a server that stopped answering.
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        let Ok(listener) = TcpListener::bind(("127.0.0.1", *port as u16)).await else {
            return Ok(false);
        };
        let task = tokio::spawn(serve_remote_forward(
            listener,
            session.handle(),
            address.to_string(),
            *port,
            Arc::clone(&self.forwarded),
        ));
        self.remote_listeners.insert(*port, task);
        if let Some(probe) = &self.forward_probe {
            probe_forwarded(session.handle(), *port + 1, probe.clone());
        }
        Ok(!self.refuse_remote_listen)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        _address: &str,
        port: u32,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if self.stall_cancel {
            // Blocks this connection's server loop: a server that stopped answering.
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        if let Some(listener) = self.remote_listeners.remove(&port) {
            listener.abort();
        }
        Ok(true)
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        cols: u32,
        rows: u32,
        _pw: u32,
        _ph: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.report_pty_size(PtySize::Opened(cols, rows));
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _channel: ChannelId,
        cols: u32,
        rows: u32,
        _pw: u32,
        _ph: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.report_pty_size(PtySize::Resized(cols, rows));
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        // For the agent-forwarding tests: open an agent channel back to the
        // client. If the client accepts it, `channel_open_confirmation` fires and
        // reports `true`; a rejecting client produces no confirmation, which the
        // test observes as a timeout (⇒ rejected).
        if self.agent_probe.is_some() {
            session.channel_open_agent()?;
        }
        if let Some(probe) = &self.forward_probe {
            probe_forwarded(session.handle(), 8080, probe.clone());
        }
        if let Some(probe) = &self.stray_probe {
            probe_stray_channels(session.handle(), probe.clone());
        }
        if let Some(probe) = &self.x11_probe {
            let _ = probe.send(self.x11_cookie.clone());
            if let Some(cookie) = &self.x11_cookie {
                open_x11_client(
                    session.handle(),
                    cookie.clone(),
                    Arc::clone(&self.forwarded),
                );
            }
        }
        if let Some((count, probe)) = &self.x11_flood {
            flood_x11(session.handle(), *count, probe.clone());
        }
        Ok(())
    }

    async fn x11_request(
        &mut self,
        _channel: ChannelId,
        _single_connection: bool,
        _protocol: &str,
        cookie: &str,
        _screen: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.x11_cookie = Some(cookie.to_string());
        Ok(())
    }

    async fn channel_open_confirmation(
        &mut self,
        _id: ChannelId,
        _max_packet_size: u32,
        _window_size: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        // The only channel the server itself opens is the agent-forward probe, so
        // a confirmation here means the client accepted agent forwarding.
        if let Some(tx) = &self.agent_probe {
            let _ = tx.send(true);
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // A jump host must NOT echo: its direct-tcpip bytes are forwarded to the
        // real target by the bridge task (via the held channel's stream), and
        // echoing them back here would loop the target's SSH handshake into the
        // client's stream and corrupt it. Only the plain (target) server echoes,
        // standing in for a shell's tty.
        self.stall_jump_once_past_limit(data.len()).await;
        if self.bridge_direct_tcpip || self.forwarded.lock().unwrap().contains(&channel) {
            return Ok(());
        }
        if self.stall_reads {
            self.freeze().await;
        }
        // Standing in for a shell's `exit [code]`: end the channel the way
        // OpenSSH does — EOF, then the exit status, then close.
        if let Some(code) = exit_code_of(data) {
            session.eof(channel)?;
            session.exit_status_request(channel, code)?;
            session.close(channel)?;
            return Ok(());
        }
        for chunk in data.chunks(self.echo_chunk.unwrap_or(data.len().max(1))) {
            session.data(channel, chunk.to_vec())?;
        }
        Ok(())
    }
}

/// The exit code a test shell ends with: `exit\n` → 0, `exit N\n` → N.
fn exit_code_of(data: &[u8]) -> Option<u32> {
    let line = std::str::from_utf8(data).ok()?.strip_suffix('\n')?;
    match line.strip_prefix("exit") {
        Some("") => Some(0),
        Some(rest) => rest.trim().parse().ok(),
        None => None,
    }
}
