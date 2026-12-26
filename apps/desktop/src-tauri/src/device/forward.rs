//! Port-forwards, and the rules a device's set of them must satisfy.

use serde::{Deserialize, Serialize};

use super::require_non_empty;
use crate::error::AppError;

/// One port-forward. `local_*` is always this machine's end and `remote_*`
/// the SSH server's. A [`ForwardKind::Local`] forward (`ssh -L`) binds
/// `local_addr:local_port` and sends each connection to `remote_host:remote_port`
/// as resolved *from the SSH server*; a [`ForwardKind::Dynamic`] one (`ssh -D`)
/// is a SOCKS proxy whose client names the target per connection, so its remote
/// fields are unused. For both, validation only accepts a loopback `local_addr`,
/// so what they bind is only reachable from this machine. A
/// [`ForwardKind::Remote`] one (`ssh -R`) is the reverse: the server listens on
/// `remote_host:remote_port` and each connection is dialed from here to
/// `local_addr:local_port` (any host this machine reaches, like `ssh -R`).
/// Carries no secret material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    /// Stable UUIDv4, assigned by the editor so a forward keeps its identity
    /// across edits (used later to key per-forward runtime status).
    pub id: String,
    /// Human label shown in the Tunnels UI, e.g. `"Postgres"`.
    pub name: String,
    /// `#[serde(default)]` loads forwards saved before dynamic ones existed as
    /// local forwards.
    #[serde(default)]
    pub kind: ForwardKind,
    /// Local bind address; defaults to `127.0.0.1`. Must be a loopback IP,
    /// except on a remote forward, where it is the host dialed.
    #[serde(default = "default_local_addr")]
    pub local_addr: String,
    pub local_port: u16,
    /// Host the SSH server dials on our behalf (e.g. `127.0.0.1`, `db.internal`),
    /// or, on a remote forward, the address the server listens on. Empty for a
    /// dynamic forward.
    #[serde(default)]
    pub remote_host: String,
    /// `0` for a dynamic forward.
    #[serde(default)]
    pub remote_port: u16,
}

/// How a forward picks its destination. Serializes to
/// `"local"`/`"dynamic"`/`"remote"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ForwardKind {
    /// `ssh -L`: one fixed `remote_host:remote_port`.
    #[default]
    Local,
    /// `ssh -D`: a SOCKS4/4a/5 proxy; each connection names its own target.
    Dynamic,
    /// `ssh -R`: the server listens; connections come back to a local target.
    Remote,
    /// A kind written by a newer version. Loading it as this (rather than
    /// failing) keeps one unknown forward from making the whole `devices.json`
    /// unreadable after a downgrade; such a forward fails validation and is
    /// never bound.
    #[serde(other)]
    Unsupported,
}

/// Default local bind address for a forward: IPv4 loopback.
fn default_local_addr() -> String {
    "127.0.0.1".to_string()
}

/// The ports a device's forwards claim: local binds (`-L`/`-D`) and server
/// ports (`-R`, which the incoming connections are routed by).
#[derive(Default)]
struct ClaimedPorts<'a> {
    local_binds: std::collections::HashSet<(&'a str, u16)>,
    server_ports: std::collections::HashSet<u16>,
}

impl<'a> ClaimedPorts<'a> {
    fn claim(&mut self, forward: &'a Forward) -> Result<(), AppError> {
        match forward.kind {
            ForwardKind::Remote => self.claim_server_port(forward.remote_port),
            _ => self.claim_local_bind(&forward.local_addr, forward.local_port),
        }
    }

    fn claim_server_port(&mut self, port: u16) -> Result<(), AppError> {
        if self.server_ports.insert(port) {
            return Ok(());
        }
        Err(AppError::Validation(format!(
            "two remote forwards both use server port {port}"
        )))
    }

    fn claim_local_bind(&mut self, addr: &'a str, port: u16) -> Result<(), AppError> {
        if self.local_binds.insert((addr, port)) {
            return Ok(());
        }
        Err(AppError::Validation(format!(
            "two forwards both bind {addr}:{port}"
        )))
    }
}

/// Port-forward validation: every forward must have a non-empty name, non-zero
/// ports, a loopback `local_addr` unless it is remote, a destination
/// unless it is dynamic, and no two forwards may claim the same
/// `(local_addr, local_port)` bind pair, or the same server port, or share an
/// id (a tunnel keys its forwards by id).
pub(super) fn validate_forwards(forwards: &[Forward]) -> Result<(), AppError> {
    let mut claimed = ClaimedPorts::default();
    let mut ids = std::collections::HashSet::new();
    for forward in forwards {
        validate_one_forward(forward)?;
        claim_forward_id(&mut ids, &forward.id)?;
        claimed.claim(forward)?;
    }
    Ok(())
}

fn claim_forward_id<'a>(
    ids: &mut std::collections::HashSet<&'a str>,
    id: &'a str,
) -> Result<(), AppError> {
    if ids.insert(id) {
        return Ok(());
    }
    Err(AppError::Validation(
        "two forwards share the same id".to_string(),
    ))
}

/// Field-level checks for a single forward. Split out so
/// `validate_forwards` stays a simple iterate-and-dedupe loop.
fn validate_one_forward(forward: &Forward) -> Result<(), AppError> {
    require_non_empty(&forward.id, "forward id must not be empty")?;
    require_non_empty(&forward.name, "forward name must not be empty")?;
    require_forward_port(forward.local_port)?;
    validate_forward_destination(forward)?;
    validate_forward_local_side(forward)
}

/// A local forward needs a fixed `remote_host:remote_port`, and a remote one
/// the server address and port to listen on; a dynamic one gets its target
/// from the SOCKS client, so its remote fields are ignored.
fn validate_forward_destination(forward: &Forward) -> Result<(), AppError> {
    match forward.kind {
        ForwardKind::Dynamic => Ok(()),
        ForwardKind::Unsupported => Err(AppError::Validation(
            "this forward's type needs a newer version of DaSSHboard".to_string(),
        )),
        ForwardKind::Local | ForwardKind::Remote => {
            require_non_empty(&forward.remote_host, "forward remoteHost must not be empty")?;
            require_forward_port(forward.remote_port)
        }
    }
}

/// What a forward binds must be loopback; a remote forward binds nothing here,
/// it dials its `local_addr`.
fn validate_forward_local_side(forward: &Forward) -> Result<(), AppError> {
    match forward.kind {
        ForwardKind::Remote => {
            require_non_empty(&forward.local_addr, "forward localAddr must not be empty")
        }
        _ => validate_forward_local_addr(&forward.local_addr),
    }
}

fn require_forward_port(port: u16) -> Result<(), AppError> {
    if port == 0 {
        return Err(AppError::Validation(
            "forward ports must be between 1 and 65535".to_string(),
        ));
    }
    Ok(())
}

fn validate_forward_local_addr(local_addr: &str) -> Result<(), AppError> {
    match local_addr.parse::<std::net::IpAddr>() {
        Ok(addr) if addr.is_loopback() => Ok(()),
        Ok(_) => Err(AppError::Validation(
            "forward localAddr must be a loopback address".to_string(),
        )),
        Err(_) => Err(AppError::Validation(
            "forward localAddr must be a valid IP address".to_string(),
        )),
    }
}
