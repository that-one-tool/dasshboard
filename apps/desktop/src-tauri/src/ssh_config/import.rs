//! Import: save the parsed hosts as devices, linking each jump to a device.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use uuid::Uuid;

use super::export::sanitize_alias;
use super::jump_spec::{JumpHopSpec, JumpSpec};
use super::mapping::{
    auth_of, current_username, dedup_key, home_dir, new_ssh_device, to_device, HostKey,
};
use super::parse::{parse_hosts, ParsedHost};
use super::SshImportSummary;
use crate::device::{Auth, Connection, Device};
use crate::error::AppError;
use crate::state::AppState;

/// Read `path`, parse the hosts, and upsert each into the device store,
/// skipping any that don't validate or that duplicate an existing/just-imported
/// device. A missing/unreadable file surfaces as `AppError::Io`; parsing itself
/// never fails. Returns the imported/skipped counts. Thin wrapper that resolves
/// the environment-derived defaults (login name, home dir) once and hands the
/// rest to [`import_hosts`], which takes them as parameters so it is testable
/// without mutating process-global environment variables.
pub(crate) fn import_ssh_config_impl(
    state: &AppState,
    path: &Path,
) -> Result<SshImportSummary, AppError> {
    let contents = fs::read_to_string(path)?;
    let hosts = parse_hosts(&contents);
    import_hosts(
        state,
        hosts,
        current_username().as_deref(),
        home_dir().as_deref(),
    )
}

/// Map each parsed host to a device and save it, skipping invalid hosts (e.g.
/// no resolvable username), duplicates, and hosts whose jump can't be linked
/// (see the module docs). Jump hosts created for a `ProxyJump` count as
/// imported. `default_user`/`home` are passed in (rather than read from the
/// environment here) so this — the part with the interesting branching — is
/// unit-testable with fixed inputs.
fn import_hosts(
    state: &AppState,
    hosts: Vec<ParsedHost>,
    default_user: Option<&str>,
    home: Option<&str>,
) -> Result<SshImportSummary, AppError> {
    let _edits = state.device_store.hold_edits();
    let mut book = ImportBook::seeded(&state.device_store.list(), default_user);
    book.remember_aliases(&hosts, home);
    let total = hosts.len();
    let admitted: Vec<Planned> = hosts
        .into_iter()
        .filter_map(|host| plan(host, default_user, home))
        .filter(|planned| book.admit(planned))
        .collect();
    let linked: Vec<Device> = admitted
        .into_iter()
        .filter_map(|planned| book.linked(planned))
        .collect();
    let skipped = (total - linked.len()) as u32;
    // Jump hosts first: a write failing part-way must not leave a saved device
    // pointing at a jump host that was never written.
    let to_save: Vec<Device> = std::mem::take(&mut book.created)
        .into_iter()
        .chain(linked)
        .collect();
    for device in &to_save {
        state.device_store.upsert(device.clone())?;
    }
    Ok(SshImportSummary {
        imported: to_save.len() as u32,
        skipped,
    })
}

/// A valid host from the file, its id minted up front so another host's jump
/// can reference it before anything is saved.
struct Planned {
    device: Device,
    jump: JumpSpec,
}

/// `None` for a host that can't become a valid device.
fn plan(host: ParsedHost, default_user: Option<&str>, home: Option<&str>) -> Option<Planned> {
    let jump = host.jump.clone();
    let mut device = to_device(host, default_user, home);
    device.validate().ok()?;
    device.id = Uuid::new_v4().to_string();
    Some(Planned { device, jump })
}

/// What a name used in a `ProxyJump` stands for, before the hop's own user and
/// port override it. `user: None` falls back to the local login name.
#[derive(Clone)]
struct HopBase {
    host: String,
    port: u16,
    user: Option<String>,
    auth: Auth,
}

impl HopBase {
    fn of_parsed(host: &ParsedHost, home: Option<&str>) -> Self {
        HopBase {
            host: host.host_name.clone().unwrap_or_else(|| host.name.clone()),
            port: host.port.unwrap_or(22),
            user: host.user.clone(),
            auth: auth_of(host.identity_file.as_deref(), home),
        }
    }

    fn of_saved(device: &Device) -> Option<Self> {
        let Connection::Ssh {
            host,
            port,
            username,
            auth,
            ..
        } = &device.connection
        else {
            return None;
        };
        Some(HopBase {
            host: host.clone(),
            port: *port,
            user: Some(username.clone()),
            auth: auth.clone(),
        })
    }

    /// A hop naming no known host: that address, on port 22, by password.
    fn literal(host: &str) -> Self {
        HopBase {
            host: host.to_string(),
            port: 22,
            user: None,
            auth: Auth::Password,
        }
    }
}

/// A device a jump can be linked to, saved or about to be.
#[derive(Clone)]
struct JumpCandidate {
    id: String,
    /// It has a jump host of its own, so linking to it would make a chain.
    jumps: bool,
}

/// What the import knows while linking jumps: every SSH device by host/port/
/// user (saved ones, then the ones this import adds), the names a `ProxyJump`
/// may use for one (lowercased; the file's aliases take precedence over saved
/// devices' exported aliases), and the jump-host devices it had to create.
struct ImportBook<'a> {
    by_key: HashMap<HostKey, JumpCandidate>,
    file_aliases: HashMap<String, HopBase>,
    saved_aliases: HashMap<String, HopBase>,
    created: Vec<Device>,
    default_user: Option<&'a str>,
}

impl<'a> ImportBook<'a> {
    fn seeded(saved: &[Device], default_user: Option<&'a str>) -> Self {
        let mut book = ImportBook {
            by_key: HashMap::new(),
            file_aliases: HashMap::new(),
            saved_aliases: HashMap::new(),
            created: Vec::new(),
            default_user,
        };
        for device in saved {
            book.remember_saved(device);
        }
        book
    }

    fn remember_saved(&mut self, device: &Device) {
        let (Some(key), Some(base)) = (dedup_key(device), HopBase::of_saved(device)) else {
            return;
        };
        let candidate = JumpCandidate {
            id: device.id.clone(),
            jumps: device.proxy_jump_id().is_some(),
        };
        self.by_key.entry(key).or_insert(candidate);
        let alias = sanitize_alias(&device.name).to_ascii_lowercase();
        self.saved_aliases.entry(alias).or_insert(base);
    }

    /// Every alias in the file, including those of hosts that end up skipped:
    /// a hop through one still means that block's address, not a DNS name.
    fn remember_aliases(&mut self, hosts: &[ParsedHost], home: Option<&str>) {
        for host in hosts {
            let base = HopBase::of_parsed(host, home);
            for alias in &host.aliases {
                self.file_aliases
                    .entry(alias.to_ascii_lowercase())
                    .or_insert_with(|| base.clone());
            }
        }
    }

    /// Register a host as a jump candidate; `false` when it duplicates a known
    /// device (its alias then still leads to that device).
    fn admit(&mut self, planned: &Planned) -> bool {
        let key = dedup_key(&planned.device).expect("an imported host is an SSH device");
        if self.by_key.contains_key(&key) {
            return false;
        }
        let candidate = JumpCandidate {
            id: planned.device.id.clone(),
            jumps: planned.jump != JumpSpec::Direct,
        };
        self.by_key.insert(key, candidate);
        true
    }

    /// The host's device with its jump linked; `None` when it can't be.
    fn linked(&mut self, planned: Planned) -> Option<Device> {
        let jump_id = self.jump_id_for(&planned.jump)?;
        let mut device = planned.device;
        if let Connection::Ssh { proxy_jump, .. } = &mut device.connection {
            *proxy_jump = jump_id;
        }
        Some(device)
    }

    /// `Some(None)` for a direct host; `None` when its jump can't be linked.
    fn jump_id_for(&mut self, jump: &JumpSpec) -> Option<Option<String>> {
        match jump {
            JumpSpec::Direct => Some(None),
            JumpSpec::Hop(hop) => self.jump_host_for(hop).map(Some),
            JumpSpec::Unsupported => None,
        }
    }

    /// The id of the device a hop names, created if need be; `None` when that
    /// device jumps itself (a chain, or the host jumping through itself), or no
    /// valid device can stand for the hop.
    fn jump_host_for(&mut self, hop: &JumpHopSpec) -> Option<String> {
        let (key, auth) = self.hop_target(hop)?;
        let candidate = match self.by_key.get(&key) {
            Some(known) => known.clone(),
            None => self.create_jump_host(&hop.host, key, auth)?,
        };
        (!candidate.jumps).then_some(candidate.id)
    }

    /// The host/port/user a hop connects to, and the auth a device created for
    /// it gets: what its name stands for, with the hop's user and port first.
    fn hop_target(&self, hop: &JumpHopSpec) -> Option<(HostKey, Auth)> {
        let name = hop.host.to_ascii_lowercase();
        let known = self
            .file_aliases
            .get(&name)
            .or_else(|| self.saved_aliases.get(&name));
        let base = known.cloned().unwrap_or_else(|| HopBase::literal(&name));
        let user = hop.user.clone().or(base.user);
        let user = user.or_else(|| self.default_user.map(str::to_string))?;
        let key = (
            base.host.to_ascii_lowercase(),
            hop.port.unwrap_or(base.port),
            user,
        );
        Some((key, base.auth))
    }

    /// Queue a device for a jump host no known device matches.
    fn create_jump_host(&mut self, name: &str, key: HostKey, auth: Auth) -> Option<JumpCandidate> {
        let mut device = new_ssh_device(name.to_string(), key.clone(), auth);
        device.validate().ok()?;
        device.id = Uuid::new_v4().to_string();
        let candidate = JumpCandidate {
            id: device.id.clone(),
            jumps: false,
        };
        self.by_key.insert(key, candidate.clone());
        self.created.push(device);
        Some(candidate)
    }
}

#[cfg(test)]
mod tests;
