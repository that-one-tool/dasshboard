//! Resolving a device (saved, or as edited for a test) into what a connection
//! needs: the device itself, its credentials (keyring read off the async
//! runtime), its jump host, and the keepalive settings — together, its
//! [`SshTarget`].

use std::sync::Arc;

use crate::device::{Auth, Connection, Device};
use crate::error::AppError;
pub(super) use crate::ssh::params::SshTarget;
use crate::ssh::params::{AuthCredentials, JumpHop, KeepaliveConfig};
use crate::state::AppState;

/// Look up a device by id (`NotFound` on miss).
pub(super) fn find_device(state: &AppState, device_id: &str) -> Result<Device, AppError> {
    state
        .device_store
        .list()
        .into_iter()
        .find(|d| d.id == device_id)
        .ok_or_else(|| AppError::NotFound(format!("no device with id {device_id}")))
}

/// Resolve a saved SSH device into its [`SshTarget`]. The jump host is
/// resolved up front, so a misconfigured one fails the connect rather than
/// leaving it half open.
pub(super) async fn ssh_target_of(
    state: &AppState,
    device: &Device,
) -> Result<SshTarget, AppError> {
    let (host, port, username) = ssh_endpoint_of(device)?;
    Ok(SshTarget {
        host: host.to_string(),
        port,
        username: username.to_string(),
        creds: resolve_credentials(state, device).await?,
        jump: resolve_jump_hop(state, device).await?,
        keepalive: keepalive_config(state),
    })
}

/// The [`SshTarget`] to test a device as edited (see
/// [`resolve_test_credentials`]). No keepalive: the test only connects and
/// closes.
pub(super) async fn test_target_of(
    state: &AppState,
    device: &Device,
    typed: Option<String>,
) -> Result<SshTarget, AppError> {
    let (host, port, username) = ssh_endpoint_of(device)?;
    Ok(SshTarget {
        host: host.to_string(),
        port,
        username: username.to_string(),
        creds: resolve_test_credentials(state, device, typed).await?,
        jump: resolve_jump_hop(state, device).await?,
        keepalive: KeepaliveConfig::disabled(),
    })
}

/// The SSH endpoint (host, port, username) of a device, or an error for any
/// other device kind.
fn ssh_endpoint_of(device: &Device) -> Result<(&str, u16, &str), AppError> {
    match &device.connection {
        Connection::Ssh {
            host,
            port,
            username,
            ..
        } => Ok((host, *port, username)),
        _ => Err(AppError::Validation(
            "only SSH devices can open an SSH connection".to_string(),
        )),
    }
}

/// The key file a typed key path names: trimmed, with a leading `~` expanded
/// as a shell would (the stored path keeps the `~`, so an exported device
/// still works on another machine).
fn key_file_path(key_path: &str) -> String {
    crate::ssh_config::expand_tilde(key_path.trim(), crate::ssh_config::home_dir().as_deref())
}

/// Pure part of credential-building: combine a device's auth method
/// with the secret already fetched from the keyring. No I/O — kept separate so
/// it is trivially unit-testable and so the blocking keyring read can happen
/// off the async runtime (see [`resolve_credentials`]). The secret never
/// leaves this function except inside the opaque [`AuthCredentials`], and never
/// appears in an error message.
fn credentials_from(auth: &Auth, stored: Option<String>) -> Result<AuthCredentials, AppError> {
    match auth {
        Auth::Password => {
            let password = stored.ok_or_else(|| {
                AppError::SshAuth(
                    "no password is stored for this device — open the device editor and re-enter it"
                        .to_string(),
                )
            })?;
            Ok(AuthCredentials::Password(password))
        }
        Auth::Key { key_path } => {
            // A missing keyring secret means an unencrypted key, which
            // is valid — not an error.
            Ok(AuthCredentials::Key {
                path: key_file_path(key_path),
                passphrase: stored,
            })
        }
        Auth::Agent { fingerprint } => {
            // Agent auth stores no keyring secret — the agent holds the key — so
            // `stored` is ignored. Only the (public) fingerprint identifies which
            // agent identity to use.
            Ok(AuthCredentials::Agent {
                fingerprint: fingerprint.clone(),
            })
        }
    }
}

/// Fetch the device's keyring secret and build its [`AuthCredentials`].
/// The keyring read is a blocking OS call (Windows Credential Manager), so
/// it runs on `tokio::task::spawn_blocking` rather than directly on the async
/// runtime — a slow/contended keyring must never stall other sessions' PTY I/O
/// or keepalives. No lock is held across the `.await` (the `Arc<dyn
/// SecretStore>` is cloned out first).
async fn resolve_credentials(
    state: &AppState,
    device: &Device,
) -> Result<AuthCredentials, AppError> {
    let auth = ssh_auth_of(device)?;
    credentials_from(auth, read_stored_secret(state, &device.id).await?)
}

async fn read_stored_secret(state: &AppState, device_id: &str) -> Result<Option<String>, AppError> {
    let secret_store = Arc::clone(&state.secret_store);
    let device_id = device_id.to_string();
    tokio::task::spawn_blocking(move || secret_store.get(&device_id))
        .await
        .map_err(|e| AppError::Keyring(format!("secret lookup task failed: {e}")))?
}

/// Credentials to test a device as edited, saved or not: the typed secret, else
/// the stored one — unless the auth method changed, as a password is no key
/// passphrase (the rule `save_device` follows).
async fn resolve_test_credentials(
    state: &AppState,
    device: &Device,
    typed: Option<String>,
) -> Result<AuthCredentials, AppError> {
    let auth = ssh_auth_of(device)?;
    let secret = match typed {
        Some(secret) => Some(secret),
        None => stored_secret_of_same_method(state, device).await?,
    };
    ensure_test_password(auth, secret.as_deref())?;
    credentials_from(auth, secret)
}

/// The test runs from the device editor, so `credentials_from`'s "open the
/// device editor" hint would mislead.
fn ensure_test_password(auth: &Auth, secret: Option<&str>) -> Result<(), AppError> {
    if secret.is_none() && matches!(auth, Auth::Password) {
        return Err(AppError::SshAuth(
            "enter the password to test this device".to_string(),
        ));
    }
    Ok(())
}

async fn stored_secret_of_same_method(
    state: &AppState,
    device: &Device,
) -> Result<Option<String>, AppError> {
    let same_method = find_device(state, &device.id)
        .is_ok_and(|saved| saved.secret_method() == device.secret_method());
    if !same_method {
        return Ok(None);
    }
    read_stored_secret(state, &device.id).await
}

/// Resolve a device's optional jump host (`ProxyJump`) into the connection
/// parameters a shell, tunnel or SFTP connection needs. `Ok(None)` for a device with no jump
/// configured. Errors (surfaced as a connect failure) when the referenced jump
/// device is missing or is a serial device, which cannot be a jump host. The
/// jump device's own keyring secret is read here, the same way the target's is.
pub(super) async fn resolve_jump_hop(
    state: &AppState,
    device: &Device,
) -> Result<Option<JumpHop>, AppError> {
    let Some(jump_id) = device.proxy_jump_id() else {
        return Ok(None);
    };
    let jump_device = find_device(state, jump_id).map_err(|_| {
        AppError::NotFound(format!(
            "this device's jump host (device {jump_id}) no longer exists"
        ))
    })?;
    match &jump_device.connection {
        Connection::Ssh {
            host,
            port,
            username,
            ..
        } => {
            let creds = resolve_credentials(state, &jump_device)
                .await
                .map_err(|e| name_jump_device(e, &jump_device.name))?;
            Ok(Some(JumpHop {
                host: host.clone(),
                port: *port,
                username: username.clone(),
                creds,
            }))
        }
        _ => Err(AppError::Validation(
            "the configured jump host is not an SSH device and cannot be used as a jump host"
                .to_string(),
        )),
    }
}

/// Prefix a jump device's credential error with its name, so the user fixes
/// that device rather than the one they connected to.
fn name_jump_device(err: AppError, name: &str) -> AppError {
    let prefix = format!("jump host \"{name}\": ");
    match err {
        AppError::SshAuth(m) => AppError::SshAuth(prefix + &m),
        AppError::Keyring(m) => AppError::Keyring(prefix + &m),
        other => other,
    }
}

/// The SSH `Auth` of a device, or an error for a serial device (which has no
/// credentials). `connect`/`test_connection` only call this on the SSH branch,
/// so the error is a defensive guard, never hit in the normal flow.
fn ssh_auth_of(device: &Device) -> Result<&Auth, AppError> {
    match &device.connection {
        Connection::Ssh { auth, .. } => Ok(auth),
        _ => Err(AppError::Validation(
            "this device kind has no SSH credentials".to_string(),
        )),
    }
}

/// Resolve the app-wide SSH keepalive settings into a [`KeepaliveConfig`] for a
/// new connection. Read fresh from the settings store on each connect, so a
/// changed keepalive applies to connections opened afterwards.
fn keepalive_config(state: &AppState) -> KeepaliveConfig {
    let k = state.settings_store.get().keepalive;
    KeepaliveConfig::from_secs(k.interval_secs, k.count_max)
}

#[cfg(test)]
mod tests;
