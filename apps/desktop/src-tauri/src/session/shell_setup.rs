//! A ready shell channel: the PTY, the shell, the forwarding and locale
//! requests, and the connect snippet typed into it.

use russh::client;
use russh::Pty;

use crate::error::AppError;
use crate::ssh::handler::SshHandler;
use crate::x11::X11Request;

/// PTY terminal type requested from the server — SPEC.md §6.
const TERM: &str = "xterm-256color";
/// PTY terminal modes sent with the `pty-req`. `IUTF8` (RFC-8160, opcode 42)
/// tells the server's line discipline the terminal is UTF-8, so cooked-mode
/// erase (backspace/word-kill) deletes a whole multibyte character instead of a
/// single byte — otherwise a dangling partial sequence renders as `�` in the
/// terminal. `1` = enabled.
const PTY_MODES: &[(Pty, u32)] = &[(Pty::IUTF8, 1)];
/// UTF-8 locale forwarded to the remote so programs emit UTF-8 output (e.g.
/// `ls` of accented filenames, `man`, ncurses box-drawing) instead of legacy
/// 8-bit bytes that render as `�`. Sent as `LANG` + `LC_CTYPE`; `LC_CTYPE`
/// is the piece that governs character encoding. `C.UTF-8` is used because
/// glibc guarantees it without installed locale data — unlike `en_US.UTF-8`,
/// which is absent on many minimal images and would fall back to non-UTF-8.
/// Best-effort: a server whose `AcceptEnv` doesn't allow these silently drops
/// them (we send `want_reply = false`), which is why `IUTF8` above is the
/// primary fix and this is the complement for program *output*.
const LOCALE_ENV: &[(&str, &str)] = &[("LANG", "C.UTF-8"), ("LC_CTYPE", "C.UTF-8")];

/// How `run_shell` sets up the session channel: the PTY's `(cols, rows)` and
/// the requests besides the PTY and shell.
pub(super) struct ShellSetup {
    pub(super) pty_size: (u32, u32),
    pub(super) forward_agent: bool,
    pub(super) x11: Option<X11Request>,
    pub(super) connect_snippet: Option<String>,
}

/// Open a shell and type the device's connect snippet into it.
pub(super) async fn open_ready_shell(
    handle: &client::Handle<SshHandler>,
    setup: &ShellSetup,
) -> Result<russh::Channel<client::Msg>, AppError> {
    let channel = open_shell(handle, setup).await?;
    type_connect_snippet(&channel, setup).await;
    Ok(channel)
}

/// Open a session channel and start a shell on a PTY, sending the forwarding
/// and locale requests first.
async fn open_shell(
    handle: &client::Handle<SshHandler>,
    setup: &ShellSetup,
) -> Result<russh::Channel<client::Msg>, AppError> {
    let (cols, rows) = setup.pty_size;
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| AppError::SshChannel(format!("could not open session channel: {e}")))?;
    channel
        .request_pty(false, TERM, cols, rows, 0, 0, PTY_MODES)
        .await
        .map_err(|e| AppError::SshChannel(format!("PTY request failed: {e}")))?;
    request_forwarding(&channel, setup).await;
    send_locale(&channel).await;
    channel
        .request_shell(true)
        .await
        .map_err(|e| AppError::SshChannel(format!("shell request failed: {e}")))?;
    Ok(channel)
}

/// Best-effort locale hint (see `LOCALE_ENV`). `want_reply = false` so a
/// server that rejects the vars via `AcceptEnv` doesn't fail the session.
async fn send_locale(channel: &russh::Channel<client::Msg>) {
    for (name, value) in LOCALE_ENV {
        let _ = channel.set_env(false, *name, *value).await;
    }
}

/// Connect snippet: type the device's saved commands into the fresh shell, as
/// if the user had. Best-effort — a write failure just means the first
/// keystrokes didn't land, not a reason to fail the whole session.
async fn type_connect_snippet(channel: &russh::Channel<client::Msg>, setup: &ShellSetup) {
    if let Some(bytes) = crate::device::connect_snippet_bytes(setup.connect_snippet.as_deref()) {
        let _ = channel.data(&bytes[..]).await;
    }
}

/// Best-effort agent (`auth-agent-req@openssh.com`) and X11 (`x11-req`)
/// forwarding requests. Sent with `want_reply = false` so a server that refuses
/// forwarding ignores them rather than failing the session; the handler then
/// relays the channels the server opens.
async fn request_forwarding(channel: &russh::Channel<client::Msg>, setup: &ShellSetup) {
    if setup.forward_agent {
        let _ = channel.agent_forward(false).await;
    }
    if let Some(x11) = &setup.x11 {
        let cookie = x11.cookie_hex.as_str();
        let _ = channel
            .request_x11(false, false, x11.protocol, cookie, x11.screen)
            .await;
    }
}
