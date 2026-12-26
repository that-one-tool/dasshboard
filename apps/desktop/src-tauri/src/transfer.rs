//! Import/export of devices and profiles as self-describing JSON files.
//! The frontend obtains a path from the native
//! dialog plugin; the `pub(crate)` `*_impl(&AppState, &Path)` functions here do
//! the actual file read/write and are what the `#[tauri::command]` wrappers in
//! `commands/transfer.rs` call. The JSON shaping is factored into pure (no-disk) helpers
//! so the envelope and validation logic can be unit-tested without touching the
//! filesystem.
//!
//! Security note: devices never carry secret material — `Device` has no
//! secret field (secrets live in the OS keyring, keyed by device id), so
//! exporting `Device`s structurally excludes all passwords/passphrases. The
//! export tests assert on the serialized bytes anyway, as a trip-wire.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::command_library::SavedCommand;
use crate::device::{Auth, Connection, Device};
use crate::error::AppError;
use crate::profile::Profile;
use crate::state::AppState;

mod risks;

use risks::risks_of;
// Outside tests, `ImportRisk` is only reached through `DeviceRisks`.
#[cfg_attr(not(test), allow(unused_imports))]
pub use risks::{DeviceRisks, ImportRisk};

/// `kind` discriminant of a devices export file.
const DEVICES_KIND: &str = "dasshboard.devices";
/// `kind` discriminant of a profiles export file.
const PROFILES_KIND: &str = "dasshboard.profiles";
/// Envelope schema version written on export (reserved for future migrations;
/// import currently accepts any version).
const EXPORT_VERSION: u32 = 1;
/// `kind` discriminant of a command library export file.
const COMMANDS_KIND: &str = "dasshboard.commands";
/// Profiles envelope version: 2 = multi-tab profiles. Version-1 files (and
/// version-1 readers, via the legacy fields each profile also carries) still
/// work; see `Profile`'s wire format.
const PROFILES_EXPORT_VERSION: u32 = 2;

/// Self-describing devices file: `{ kind, version, devices: [Device…] }`.
/// `Device` serializes exactly as it does in `devices.json` (camelCase,
/// tagged `auth`). `version` defaults on import so a hand-authored file that
/// omits it still loads; it is always written on export.
#[derive(Debug, Serialize, Deserialize)]
struct DevicesEnvelope {
    kind: String,
    #[serde(default)]
    version: u32,
    devices: Vec<Device>,
}

/// Self-describing profiles file: `{ kind, version, profiles: [Profile…] }`.
/// Deliberately has no `defaultProfileId` — the default is a per-machine
/// choice and is neither exported nor touched on import.
#[derive(Debug, Serialize, Deserialize)]
struct ProfilesEnvelope {
    kind: String,
    #[serde(default)]
    version: u32,
    profiles: Vec<Profile>,
}

/// Self-describing command library file: `{ kind, version, commands: [...] }`.
#[derive(Debug, Serialize, Deserialize)]
struct CommandsEnvelope {
    kind: String,
    #[serde(default)]
    version: u32,
    commands: Vec<SavedCommand>,
}

/* ============================================================================
 * Pure helpers (no disk I/O) — the envelope + validation logic.
 * ============================================================================ */

/// Serialize devices into the pretty-printed export envelope. Serialization of
/// these plain structs is infallible in practice (no non-string map keys), so
/// the impossible error path falls back to an empty string rather than
/// panicking; the caller writes the result to the user-chosen path.
fn devices_to_export_json(devices: &[Device]) -> String {
    let envelope = DevicesEnvelope {
        kind: DEVICES_KIND.to_string(),
        version: EXPORT_VERSION,
        devices: devices.to_vec(),
    };
    serde_json::to_string_pretty(&envelope).unwrap_or_default()
}

/// Serialize profiles into the pretty-printed export envelope (see
/// [`devices_to_export_json`]).
fn profiles_to_export_json(profiles: &[Profile]) -> String {
    let envelope = ProfilesEnvelope {
        kind: PROFILES_KIND.to_string(),
        version: PROFILES_EXPORT_VERSION,
        profiles: profiles.to_vec(),
    };
    serde_json::to_string_pretty(&envelope).unwrap_or_default()
}

/// Parse + validate a devices import file. All-or-nothing: malformed JSON, a
/// wrong `kind`, or any single invalid device yields `AppError::Validation`
/// and no devices are returned (so the caller writes nothing). A serde parse
/// failure is mapped explicitly to `Validation` rather than going through the
/// `From<serde_json::Error>` → `Io` conversion, since a bad import file is a
/// validation problem, not a disk failure.
fn parse_devices_import(contents: &str) -> Result<Vec<Device>, AppError> {
    let envelope: DevicesEnvelope = serde_json::from_str(contents)
        .map_err(|e| AppError::Validation(format!("invalid devices file: {e}")))?;
    if envelope.kind != DEVICES_KIND {
        return Err(AppError::Validation(format!(
            "unexpected file kind {:?}; expected {DEVICES_KIND:?}",
            envelope.kind
        )));
    }
    for device in &envelope.devices {
        device.validate()?;
    }
    Ok(envelope.devices)
}

/// Parse + validate a profiles import file (see [`parse_devices_import`]).
fn parse_profiles_import(contents: &str) -> Result<Vec<Profile>, AppError> {
    let envelope: ProfilesEnvelope = serde_json::from_str(contents)
        .map_err(|e| AppError::Validation(format!("invalid profiles file: {e}")))?;
    if envelope.kind != PROFILES_KIND {
        return Err(AppError::Validation(format!(
            "unexpected file kind {:?}; expected {PROFILES_KIND:?}",
            envelope.kind
        )));
    }
    for profile in &envelope.profiles {
        profile.validate()?;
    }
    Ok(envelope.profiles)
}

fn commands_to_export_json(commands: &[SavedCommand]) -> String {
    let envelope = CommandsEnvelope {
        kind: COMMANDS_KIND.to_string(),
        version: EXPORT_VERSION,
        commands: commands.to_vec(),
    };
    serde_json::to_string_pretty(&envelope).unwrap_or_default()
}

/// Parse + validate a command library file (see [`parse_devices_import`]).
fn parse_commands_import(contents: &str) -> Result<Vec<SavedCommand>, AppError> {
    let envelope: CommandsEnvelope = serde_json::from_str(contents)
        .map_err(|e| AppError::Validation(format!("invalid commands file: {e}")))?;
    if envelope.kind != COMMANDS_KIND {
        return Err(AppError::Validation(format!(
            "unexpected file kind {:?}; expected {COMMANDS_KIND:?}",
            envelope.kind
        )));
    }
    let mut ids = std::collections::HashSet::new();
    if envelope
        .commands
        .iter()
        .any(|c| !c.id.trim().is_empty() && !ids.insert(c.id.as_str()))
    {
        return Err(AppError::Validation(
            "the file names the same command id twice".to_string(),
        ));
    }
    Ok(envelope.commands)
}

/* ============================================================================
 * Impl functions (disk I/O) — testable with a hand-built AppState.
 * ============================================================================ */

/// Write all devices to `path` as the export envelope (pretty JSON,
/// overwriting any existing file). Returns the count written.
pub(crate) fn export_devices_impl(state: &AppState, path: &Path) -> Result<u32, AppError> {
    let devices = state.device_store.list();
    fs::write(path, devices_to_export_json(&devices))?;
    Ok(devices.len() as u32)
}

/// Read/validate/upsert devices from `path`. Every device is validated before
/// anything is written (all-or-nothing); each keeps its `id` (empty ⇒ a fresh
/// UUID, existing ⇒ replaced in place), so re-importing the same file is
/// idempotent. Stored secrets an imported device must not inherit are dropped
/// first, for every device, so a keyring failure aborts the import before any
/// device is saved (see [`drop_inherited_secret`]). Returns the count imported.
///
/// `confirmed` is what the user agreed to from [`preview_devices_import_impl`]:
/// a file whose risky settings no longer match (it changed in between) is
/// refused.
pub(crate) fn import_devices_impl(
    state: &AppState,
    path: &Path,
    confirmed: &[DeviceRisks],
) -> Result<u32, AppError> {
    let contents = fs::read_to_string(path)?;
    let devices = parse_devices_import(&contents)?;
    let _edits = state.device_store.hold_edits();
    let saved = state.device_store.list();
    if risks_of(&devices, &saved) != confirmed {
        return Err(AppError::Validation(
            "the file changed since it was checked; import it again".to_string(),
        ));
    }
    let count = devices.len() as u32;
    for device in &devices {
        drop_inherited_secret(state, &saved, device)?;
    }
    for device in devices {
        state.device_store.upsert(device)?;
    }
    Ok(count)
}

/// Validate a devices import file (as the import will) and list the devices
/// whose settings the user should confirm first.
pub(crate) fn preview_devices_import_impl(
    state: &AppState,
    path: &Path,
) -> Result<Vec<DeviceRisks>, AppError> {
    let contents = fs::read_to_string(path)?;
    let devices = parse_devices_import(&contents)?;
    Ok(risks_of(&devices, &state.device_store.list()))
}

/// What a device's stored secret is sent to: the SSH endpoint, account, auth
/// method and jump host (`None` for kinds that store no secret).
type SecretTarget<'a> = Option<(&'a str, u16, &'a str, &'a Auth, Option<&'a str>)>;

fn secret_target(device: &Device) -> SecretTarget<'_> {
    match &device.connection {
        Connection::Ssh {
            host,
            port,
            username,
            auth,
            proxy_jump,
            ..
        } => Some((host, *port, username, auth, proxy_jump.as_deref())),
        _ => None,
    }
}

/// Keychain secrets are keyed by device id, so an import file reusing an id
/// would hand that id's secret to the imported device — e.g. a crafted "team
/// devices" file pointing a saved device at another host or jump host, which
/// gets the password after a mere first-contact host-key prompt.
///
/// - A saved device whose target changed: its secret is deleted, and a keyring
///   failure aborts the import (the user re-enters the secret).
/// - An id no saved device has: any orphaned secret (a failed keyring delete, a
///   reset devices.json) is deleted best-effort — a keyring that isn't there
///   (Linux without Secret Service) can't hold one, and must not block imports.
/// - An empty id gets a fresh UUID on save: nothing to inherit.
fn drop_inherited_secret(
    state: &AppState,
    saved: &[Device],
    incoming: &Device,
) -> Result<(), AppError> {
    match saved.iter().find(|d| d.id == incoming.id) {
        Some(existing) if secret_target(existing) == secret_target(incoming) => Ok(()),
        Some(_) => state.secret_store.delete(&incoming.id),
        None => {
            drop_orphaned_secret(state, &incoming.id);
            Ok(())
        }
    }
}

fn drop_orphaned_secret(state: &AppState, id: &str) {
    if id.is_empty() {
        return;
    }
    if let Err(err) = state.secret_store.delete(id) {
        crate::app_log::warn(format!("import: could not clear a stale secret ({err})"));
    }
}

/// Write all profiles to `path` as the export envelope (excludes
/// `defaultProfileId`). Returns the count written.
pub(crate) fn export_profiles_impl(state: &AppState, path: &Path) -> Result<u32, AppError> {
    let profiles = state.profile_store.list().profiles;
    fs::write(path, profiles_to_export_json(&profiles))?;
    Ok(profiles.len() as u32)
}

/// Read/validate/upsert profiles from `path` (all-or-nothing, upsert by id).
/// Does not touch `defaultProfileId`. Returns the count imported.
pub(crate) fn import_profiles_impl(state: &AppState, path: &Path) -> Result<u32, AppError> {
    let contents = fs::read_to_string(path)?;
    let profiles = parse_profiles_import(&contents)?;
    let count = profiles.len() as u32;
    for profile in profiles {
        state.profile_store.upsert(profile)?;
    }
    Ok(count)
}

/// Write the command library to `path`. Returns the count written.
pub(crate) fn export_commands_impl(state: &AppState, path: &Path) -> Result<u32, AppError> {
    let commands = state.command_store.list();
    fs::write(path, commands_to_export_json(&commands))?;
    Ok(commands.len() as u32)
}

/// Read/validate/upsert commands from `path` in one write (all-or-nothing,
/// upsert by id).
/// Nothing in it runs on import: a command is only ever sent when clicked.
pub(crate) fn import_commands_impl(state: &AppState, path: &Path) -> Result<u32, AppError> {
    let contents = fs::read_to_string(path)?;
    let commands = parse_commands_import(&contents)?;
    Ok(state.command_store.add_all(commands)? as u32)
}

#[cfg(test)]
mod tests;
