//! Export: DaSSHboard devices → OpenSSH client config (the reverse of import).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use super::SshExportSummary;
use crate::device::{Auth, Connection, Device, X11Mode};
use crate::error::AppError;
use crate::state::AppState;

/// Characters OpenSSH reads as more than a name in a `Host` alias: pattern
/// wildcards and negation (`Host *` would apply the block to every host), the
/// `ProxyJump` hop separator and its `[user@]host[:port]` / `[addr]` syntax, a
/// comment start, and the quote/escape characters.
const ALIAS_SPECIAL_CHARS: [char; 11] = ['*', '?', '!', ',', '@', ':', '[', ']', '#', '\'', '\\'];

/// Turn a device name into a safe `Host` alias token: SSH config splits `Host`
/// patterns on whitespace, so a name with spaces (`"My NAS"`) would become two
/// patterns. Collapse whitespace runs and special characters to `-`, trim
/// `-` from both ends, and fall back to `"device"` for a name left empty
/// (`"*"`).
pub(super) fn sanitize_alias(name: &str) -> String {
    let joined = name.split_whitespace().collect::<Vec<_>>().join("-");
    // Drop any remaining control chars / double-quotes so the `Host` line is a
    // single safe token even for a name that arrived via JSON import (which
    // bypasses the UI's single-line inputs).
    let cleaned: String = joined
        .chars()
        .filter(|c| !c.is_control() && *c != '"')
        .map(|c| {
            if ALIAS_SPECIAL_CHARS.contains(&c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    match cleaned.trim_matches('-') {
        "" => "device".to_string(),
        alias => alias.to_string(),
    }
}

/// Render a keyword's value as a single safe OpenSSH-config token. Two layers:
/// (1) strip control characters and embedded double-quotes — a newline would
/// terminate the line and let the remainder inject a directive (e.g.
/// `ProxyCommand`) into a file the system `ssh` executes, and OpenSSH's
/// quoted-token parser can't represent an embedded `"`; (2) wrap the result in
/// double quotes when it contains whitespace, `#` or `=` (or is empty) so a path
/// with spaces (`C:\Users\John Doe\...`, common on Windows) parses as one token.
/// `Device::validate` already rejects control chars in these fields for saved
/// devices; this is the belt-and-suspenders at the file-writing boundary.
fn quote_config_value(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .filter(|c| !c.is_control() && *c != '"')
        .collect();
    let needs_quotes = cleaned.is_empty()
        || cleaned
            .chars()
            .any(|c| c.is_whitespace() || c == '#' || c == '=');
    if needs_quotes {
        format!("\"{cleaned}\"")
    } else {
        cleaned
    }
}

/// Assign each SSH device a unique `Host` alias, keyed by device id. Aliases are
/// sanitized names (see [`sanitize_alias`]); a collision — ignoring case, as
/// OpenSSH matches `Host` — gets a `-2`, `-3`, … suffix so every block names a
/// distinct host and `ProxyJump` references resolve unambiguously. Non-SSH devices get no alias (they aren't exported).
fn assign_aliases(devices: &[Device]) -> HashMap<String, String> {
    let mut used: HashSet<String> = HashSet::new();
    let mut by_id: HashMap<String, String> = HashMap::new();
    for device in devices {
        if !matches!(device.connection, Connection::Ssh { .. }) {
            continue;
        }
        let base = sanitize_alias(&device.name);
        let mut alias = base.clone();
        let mut n = 2;
        while !used.insert(alias.to_lowercase()) {
            alias = format!("{base}-{n}");
            n += 1;
        }
        by_id.insert(device.id.clone(), alias);
    }
    by_id
}

/// Render one SSH device as an OpenSSH `Host` block, appending to `out`. Emits
/// only the keywords our model carries and the importer round-trips: `HostName`,
/// `Port` (only when non-default), `User`, `IdentityFile` (for key auth),
/// `ProxyJump` (as the jump host's alias, when it resolves to an exported SSH
/// device), `ForwardAgent yes` and `ForwardX11`/`ForwardX11Trusted` (when
/// enabled). A password never appears — it lives only in the OS keyring, never
/// in the device — so an exported host with password auth simply has no
/// credential line, exactly like a fresh `ssh` config entry.
fn write_host_block(
    out: &mut String,
    device: &Device,
    alias: &str,
    aliases: &HashMap<String, String>,
) {
    let Connection::Ssh {
        host,
        port,
        username,
        auth,
        proxy_jump,
        forward_agent,
        x11_forwarding,
        ..
    } = &device.connection
    else {
        return;
    };

    let _ = writeln!(out, "Host {alias}");
    let _ = writeln!(out, "    HostName {}", quote_config_value(host));
    if *port != 22 {
        let _ = writeln!(out, "    Port {port}");
    }
    if !username.is_empty() {
        let _ = writeln!(out, "    User {}", quote_config_value(username));
    }
    if let Auth::Key { key_path } = auth {
        let _ = writeln!(out, "    IdentityFile {}", quote_config_value(key_path));
    }
    // A ProxyJump only round-trips if the referenced device is itself an exported
    // SSH device; a jump pointing at a since-deleted or non-SSH device is dropped
    // (an unresolvable `ProxyJump` alias would make `ssh` fail on this host).
    if let Some(jump_id) = proxy_jump {
        if let Some(jump_alias) = aliases.get(jump_id) {
            let _ = writeln!(out, "    ProxyJump {jump_alias}");
        }
    }
    if *forward_agent {
        let _ = writeln!(out, "    ForwardAgent yes");
    }
    write_x11(out, *x11_forwarding);
}

/// `ForwardX11Trusted` is always written: some distributions default it to
/// `yes`, which would turn an untrusted host trusted.
fn write_x11(out: &mut String, mode: X11Mode) {
    let Some(trusted) = mode.trusted() else {
        return;
    };
    let trusted = if trusted { "yes" } else { "no" };
    let _ = writeln!(out, "    ForwardX11 yes");
    let _ = writeln!(out, "    ForwardX11Trusted {trusted}");
}

/// Serialize every SSH device to OpenSSH client-config text. Non-SSH devices are
/// skipped (they have no `ssh` representation). Blocks are separated by a blank
/// line and preceded by a provenance header comment. Pure (no disk/env), so the
/// formatting is unit-testable in isolation.
fn devices_to_ssh_config(devices: &[Device]) -> String {
    let aliases = assign_aliases(devices);
    let mut out = String::from("# Written by DaSSHboard — OpenSSH client config export\n");
    for device in devices {
        if let Some(alias) = aliases.get(&device.id) {
            out.push('\n');
            write_host_block(&mut out, device, alias, &aliases);
        }
    }
    out
}

/// Write every SSH device to `path` as OpenSSH client-config text (overwriting
/// any existing file), skipping non-SSH devices. Returns the exported/skipped
/// counts. A write failure surfaces as `AppError::Io`.
pub(crate) fn export_ssh_config_impl(
    state: &AppState,
    path: &Path,
) -> Result<SshExportSummary, AppError> {
    let devices = state.device_store.list();
    let exported = devices
        .iter()
        .filter(|d| matches!(d.connection, Connection::Ssh { .. }))
        .count() as u32;
    let skipped = devices.len() as u32 - exported;
    fs::write(path, devices_to_ssh_config(&devices))?;
    // The file lists hosts/users/key paths and typically lands under `~/.ssh`;
    // make it owner-only on Unix, matching how `ssh` treats its own config.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(SshExportSummary { exported, skipped })
}

#[cfg(test)]
mod tests;
