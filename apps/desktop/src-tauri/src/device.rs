//! The `Device` model and its validation rules.
//!
//! A device is one of two connection kinds, discriminated on the wire by a
//! `kind` field flattened onto the device object (`"ssh"` / `"serial"`):
//! - **SSH** — the original target: `host`, `port`, `username`, `auth`.
//! - **Serial/COM** — a local serial port: `portName`, `baudRate`, plus the
//!   standard framing params (`dataBits`, `parity`, `stopBits`, `flowControl`).
//!   A serial device has NO host/username/auth and NO keyring secret.
//!
//! Backward compatibility: a `devices.json` written before serial support (and
//! therefore carrying no `kind`) still loads — `kind` defaults to `"ssh"`, so a
//! legacy record deserializes as an SSH device unchanged (mirrors the
//! `auto_reconnect` `#[serde(default)]` pattern). An older app reading a newer
//! file simply ignores the unknown `kind` field (serde does not deny unknown
//! fields), so the format round-trips in both directions.

use serde::{Deserialize, Serialize};

use crate::error::AppError;

mod connection;
mod forward;

pub use connection::{Connection, FlowControl, Parity, X11Mode};
use forward::validate_forwards;
pub use forward::{Forward, ForwardKind};

/// A saved device. Never carries secret material — passwords/passphrases live
/// in the OS keyring, keyed by `id` (see `crate::secret`); serial devices have
/// no secret at all.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// UUIDv4 string. Empty string on input means "not yet assigned" —
    /// `DeviceStore::upsert` generates a fresh id in that case.
    pub id: String,
    pub name: String,
    /// The connection kind + its kind-specific parameters, flattened onto the
    /// device object so `kind`/`host`/`portName`/… sit at the top level (the
    /// wire shape SSH records have always had).
    #[serde(flatten)]
    pub connection: Connection,
    /// Reconnect automatically on an *unexpected* drop, off by
    /// default. `#[serde(default)]` keeps devices.json written before this field
    /// existed loadable (they read back as `false`).
    #[serde(default)]
    pub auto_reconnect: bool,
    /// Free-form labels for organizing and filtering the device list (both
    /// kinds). Stored verbatim; the frontend normalizes (trim/dedupe) before
    /// saving. `#[serde(default)]` keeps a devices.json written before tags
    /// existed loadable (a missing `tags` reads back as `[]`), and the field is
    /// always emitted so the frontend can rely on it — the same pattern as
    /// `auto_reconnect` / `forwards`.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional commands to run automatically right after the session's shell is
    /// ready (all kinds: SSH, serial, local shell). The snippet is typed into the
    /// terminal verbatim — each line is sent followed by a carriage return, as if
    /// the user pressed Enter — to automate a repetitive login routine (e.g.
    /// `cd /var/log && tail -f app.log`). `None`/empty ⇒ nothing is sent.
    /// `#[serde(default)]` keeps a devices.json written before this field existed
    /// loadable (reads back as `None`), and the field is always emitted (as `null`
    /// when absent) — the same pattern as `proxy_jump`.
    #[serde(default)]
    pub connect_snippet: Option<String>,
}

/// Turn a saved connect snippet into the bytes to send to a freshly-opened shell:
/// each line is terminated with a carriage return (`\r`) — what pressing Enter
/// sends in a terminal — so every command is executed, including the last.
/// Line endings in the stored text (`\n` or `\r\n`) are normalized to `\r`.
/// Returns `None` for an absent or all-whitespace snippet, so callers send
/// nothing in that case.
pub fn connect_snippet_bytes(snippet: Option<&str>) -> Option<Vec<u8>> {
    let snippet = snippet?;
    if snippet.trim().is_empty() {
        return None;
    }
    let mut out = String::new();
    for line in snippet.lines() {
        out.push_str(line);
        out.push('\r');
    }
    Some(out.into_bytes())
}

/// Tagged on the wire by `method`: `{ "method": "password" }` or
/// `{ "method": "key", "keyPath": "..." }`.
///
/// Note: serde's container-level `rename_all` only renames variant names,
/// not the fields of struct variants — each struct variant needs its own
/// `rename_all` (or per-field `rename`) to get `keyPath` instead of
/// `key_path`. Caught by `wire_format_matches_spec_key_example`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum Auth {
    Password,
    #[serde(rename_all = "camelCase")]
    Key {
        key_path: String,
    },
    /// Authenticate through the local SSH agent using the identity whose SHA256
    /// fingerprint is `fingerprint` (e.g. `SHA256:…`). The agent — which may be
    /// a hardware token — holds the private key; no secret is stored in the
    /// keyring for this method.
    #[serde(rename_all = "camelCase")]
    Agent {
        fingerprint: String,
    },
}

impl Auth {
    /// The wire-level `method` discriminant (`"password"` / `"key"` / `"agent"`).
    /// Used by `save_device` to detect an auth-method change so a now-meaningless
    /// secret (a password kept as if it were a key passphrase, or vice versa)
    /// is not left stranded in the keyring.
    pub fn method_name(&self) -> &'static str {
        match self {
            Auth::Password => "password",
            Auth::Key { .. } => "key",
            Auth::Agent { .. } => "agent",
        }
    }
}

impl Device {
    /// The keyring "slot" identity for this device: the SSH auth method
    /// (`"password"`/`"key"`) or `"serial"` for a serial device (which never
    /// stores a secret). `save_device` compares the previous vs incoming value
    /// to clear a now-stale secret when the kind/method changes.
    pub fn secret_method(&self) -> &'static str {
        match &self.connection {
            Connection::Ssh { auth, .. } => auth.method_name(),
            Connection::Serial { .. } => "serial",
            Connection::LocalShell { .. } => "local",
        }
    }

    /// True when this device stores no secret at all — serial devices, always.
    /// SSH devices may or may not have a secret; that is the keyring's concern.
    pub fn is_serial(&self) -> bool {
        matches!(self.connection, Connection::Serial { .. })
    }

    /// Whether this device kind can store a secret in the keyring: only SSH.
    /// Serial and local-shell devices never do, so `save_device` drops any secret
    /// passed for them. (SSH "has a secret" in the sense of a keyring slot; the
    /// actual presence of a stored value is the keyring's concern.)
    pub fn has_secret(&self) -> bool {
        matches!(self.connection, Connection::Ssh { .. })
    }

    /// The connect snippet to run once the shell is ready, if any. `None` for a
    /// device with no snippet or an all-whitespace one.
    pub fn connect_snippet(&self) -> Option<&str> {
        self.connect_snippet.as_deref()
    }

    /// Whether this device forwards the local SSH agent (`ssh -A`). Always
    /// `false` for a non-SSH device.
    pub fn forward_agent_enabled(&self) -> bool {
        matches!(
            &self.connection,
            Connection::Ssh {
                forward_agent: true,
                ..
            }
        )
    }

    /// How this device forwards X11. Always `Off` for a non-SSH device.
    pub fn x11_mode(&self) -> X11Mode {
        match &self.connection {
            Connection::Ssh { x11_forwarding, .. } => *x11_forwarding,
            _ => X11Mode::Off,
        }
    }

    /// The id of this device's jump host (`ProxyJump`), if any. `None` for a
    /// serial device or an SSH device with a direct connection.
    pub fn proxy_jump_id(&self) -> Option<&str> {
        match &self.connection {
            Connection::Ssh {
                proxy_jump: Some(id),
                ..
            } => Some(id.as_str()),
            _ => None,
        }
    }

    /// If this device jumps through `jump_id`, drop that reference (back to a
    /// direct connection) and return `true`; otherwise leave it and return
    /// `false`. Used by the device store to sweep dangling `proxyJump`s when the
    /// referenced jump-host device is deleted.
    pub fn clear_proxy_jump_to(&mut self, jump_id: &str) -> bool {
        if let Connection::Ssh { proxy_jump, .. } = &mut self.connection {
            if proxy_jump.as_deref() == Some(jump_id) {
                *proxy_jump = None;
                return true;
            }
        }
        false
    }

    /// Validation rules. Common: non-empty `name`. SSH: non-empty
    /// host/username, port in 1..=65535, and `key` auth requires a non-empty
    /// `keyPath`. Serial: non-empty `portName`, `baudRate` > 0. `port` is
    /// type-bounded to `u16`, so only its lower bound needs a check.
    pub fn validate(&self) -> Result<(), AppError> {
        require_non_empty(&self.name, "name must not be empty")?;
        match &self.connection {
            Connection::Ssh {
                host,
                port,
                username,
                auth,
                forwards,
                tunnel_auto_start: _,
                proxy_jump,
                forward_agent: _,
                x11_forwarding: _,
            } => validate_ssh(host, *port, username, auth, forwards, proxy_jump, &self.id),
            Connection::Serial {
                port_name,
                baud_rate,
                ..
            } => validate_serial(port_name, *baud_rate),
            // A local shell has only optional fields (shell/cwd), so a non-empty
            // name — already checked above — is all it needs.
            Connection::LocalShell { .. } => Ok(()),
        }
    }
}

/// SSH validation: non-empty host/username, a non-zero port, (for `key` auth) a
/// non-empty `keyPath`, and well-formed port-forwards. The secret itself lives
/// in the keyring.
fn validate_ssh(
    host: &str,
    port: u16,
    username: &str,
    auth: &Auth,
    forwards: &[Forward],
    proxy_jump: &Option<String>,
    id: &str,
) -> Result<(), AppError> {
    require_non_empty(host, "host must not be empty")?;
    require_non_empty(username, "username must not be empty")?;
    // Reject control characters (newlines especially) in the free-text fields.
    // These can enter via JSON import / a hand-edited devices.json (which bypass
    // the UI's single-line inputs), and a newline in one of these would let a
    // crafted device inject extra directives into an exported `ssh` config
    // (`export_ssh_config`) — a config file the system `ssh` then executes.
    reject_control_chars(host, "host")?;
    reject_control_chars(username, "username")?;
    if port == 0 {
        return Err(AppError::Validation(
            "port must be between 1 and 65535".to_string(),
        ));
    }
    if let Auth::Key { key_path } = auth {
        require_non_empty(key_path, "keyPath must not be empty for key auth")?;
        reject_control_chars(key_path, "keyPath")?;
    }
    if let Auth::Agent { fingerprint } = auth {
        require_non_empty(fingerprint, "fingerprint must not be empty for agent auth")?;
        reject_control_chars(fingerprint, "fingerprint")?;
    }
    // A device may not be its own jump host (the connect path only does a single
    // hop, so this never loops — but it is still nonsensical). A new device has
    // an empty id and its own not-yet-minted id can't be selected, so the check
    // only bites when editing an existing device.
    if let Some(jump) = proxy_jump {
        if !id.is_empty() && jump == id {
            return Err(AppError::Validation(
                "a device cannot use itself as its jump host".to_string(),
            ));
        }
    }
    validate_forwards(forwards)
}

/// Serial validation: non-empty `portName` and a non-zero `baudRate`.
fn validate_serial(port_name: &str, baud_rate: u32) -> Result<(), AppError> {
    require_non_empty(port_name, "portName must not be empty")?;
    if baud_rate == 0 {
        return Err(AppError::Validation(
            "baudRate must be greater than 0".to_string(),
        ));
    }
    Ok(())
}

/// Returns `AppError::Validation(message)` if `value` is empty once trimmed.
fn require_non_empty(value: &str, message: &str) -> Result<(), AppError> {
    if value.trim().is_empty() {
        return Err(AppError::Validation(message.to_string()));
    }
    Ok(())
}

/// Reject a value containing an ASCII control character (newline, carriage
/// return, tab, NUL, escape, …). Used for SSH free-text fields that are later
/// written verbatim into an OpenSSH client config on export: a newline there
/// would terminate the config line and let the remainder inject a new directive
/// (e.g. `ProxyCommand`). `field` names the offending field in the error.
fn reject_control_chars(value: &str, field: &str) -> Result<(), AppError> {
    if value.chars().any(|c| c.is_control()) {
        return Err(AppError::Validation(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
