//! `KnownHostsStore`: a trust-on-first-use (TOFU) record of
//! server host keys, persisted to `known_hosts.json`.
//!
//! On-disk shape:
//! ```jsonc
//! { "version": 1, "hosts": { "192.168.1.10:22": { "keyType": "ssh-ed25519", "fingerprint": "SHA256:..." } } }
//! ```
//!
//! A damaged file is backed up and replaced by an empty one marked
//! `"resetAt": <unix-seconds>`: until the user dismisses that, a host with no
//! record may be one the lost file trusted, so it is [`Verdict::Unverifiable`]
//! rather than a plain first contact. (A 1.33 instance reads the file but
//! drops the mark when it writes.)
//!
//! A file that can't be read at launch (e.g. locked by an antivirus) is never
//! overwritten: the store retries it before each write and refuses the write
//! while it stays unreadable, and unknown hosts are `Unverifiable` meanwhile.
//!
//! The matching decision (`Verdict`) is a pure function of the stored record
//! and the presented fingerprint, so it is unit-tested without any filesystem
//! or network. Persistence uses the same atomic write-then-rename strategy as
//! `DeviceStore`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::atomic_file::{self, ReadOutcome};
use crate::error::AppError;
use crate::store_cell::StoreCell;

const KNOWN_HOSTS_FILE: &str = "known_hosts.json";
const CURRENT_VERSION: u32 = 1;

/// A single stored host key record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownHost {
    pub key_type: String,
    pub fingerprint: String,
}

/// One trusted-host row surfaced to the management UI (`list_known_hosts`).
/// Carries the composite `host:port` map key verbatim as `id` (which is also
/// its display label and the handle `forget_host` takes back), so the frontend
/// never has to re-parse or re-join host/port — and IPv6 hosts, which contain
/// colons, stay unambiguous. Serialize-only: it is never read back from disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownHostEntry {
    pub id: String,
    pub key_type: String,
    pub fingerprint: String,
}

/// On-disk shape of `known_hosts.json`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnownHostsFile {
    version: u32,
    hosts: HashMap<String, KnownHost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reset_at: Option<u64>,
}

/// The trust map, plus when a damaged file was replaced (unix seconds) if the
/// user hasn't dismissed that yet. The map started empty then, so every host
/// in it was trusted since.
#[derive(Default, Clone)]
struct TrustState {
    hosts: HashMap<String, KnownHost>,
    reset_at: Option<u64>,
    /// The file couldn't be read: the map is empty, not the file.
    unreadable: bool,
}

impl TrustState {
    fn unreadable() -> Self {
        TrustState {
            unreadable: true,
            ..TrustState::default()
        }
    }

    /// Whether a host with no record may still be one trusted before.
    fn may_miss_hosts(&self) -> bool {
        self.reset_at.is_some() || self.unreadable
    }
}

/// The outcome of comparing a presented host key against the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// No record exists for this host:port — first contact (TOFU prompt,
    /// `changed: false`).
    Unknown,
    /// A record exists and the fingerprint matches — proceed silently.
    Known,
    /// A record exists but the fingerprint differs — possible MITM
    /// (`changed: true`, loud warning).
    Changed,
    /// No record, but the store was reset after a damaged file, so this may
    /// be a host trusted before with a key that has since changed
    /// (`trustReset: true`, loud warning).
    Unverifiable,
}

/// Builds the `host:port` map key used both in memory and on disk.
pub fn host_key(host: &str, port: u16) -> String {
    format!("{host}:{port}")
}

/// Pure matching logic (unit-tested): decide the [`Verdict`] for a presented
/// fingerprint given the optionally-stored record.
pub fn verdict_for(stored: Option<&KnownHost>, presented_fingerprint: &str) -> Verdict {
    match stored {
        None => Verdict::Unknown,
        Some(known) if known.fingerprint == presented_fingerprint => Verdict::Known,
        Some(_) => Verdict::Changed,
    }
}

pub struct KnownHostsStore {
    dir: PathBuf,
    state: StoreCell<TrustState>,
}

impl KnownHostsStore {
    /// Loads `dir/known_hosts.json`. Never panics and never returns an error:
    /// a missing file yields an empty store, and a corrupt file is backed up
    /// to `known_hosts.json.corrupt-<unix-seconds>` and replaced by an empty,
    /// reset one (a corrupt trust store must not brick connecting — the user
    /// is re-prompted, with a warning). Neither the file nor these log lines
    /// ever contain secret material.
    pub fn load(dir: PathBuf) -> Self {
        let state = Self::read_from_disk(&dir).unwrap_or_else(TrustState::unreadable);
        KnownHostsStore {
            dir,
            state: StoreCell::new(state),
        }
    }

    /// Re-reads `known_hosts.json` from disk, replacing the in-memory trust
    /// map. Lets a second running app instance pick up host keys another
    /// instance trusted or forgot, so its next connection's TOFU check consults
    /// fresh data (see `reload_config`). Same recovery semantics as
    /// [`load`](Self::load): a corrupt file is backed up and replaced by a
    /// reset one; an unreadable one keeps the current state.
    pub fn reload(&self) {
        let turn = self.state.begin_write();
        if let Some(state) = Self::read_from_disk(&self.dir) {
            turn.commit(state);
        }
    }

    /// Reads and parses `dir/known_hosts.json`, applying the missing-file and
    /// corrupt-file recovery shared by `load` and `reload` (see
    /// [`atomic_file::read_or_backup`]); `None` when unreadable.
    fn read_from_disk(dir: &Path) -> Option<TrustState> {
        let outcome = atomic_file::read_or_backup::<KnownHostsFile>(dir, KNOWN_HOSTS_FILE)?;
        Some(match outcome {
            ReadOutcome::Parsed(file) => TrustState {
                hosts: file.hosts,
                reset_at: file.reset_at,
                ..TrustState::default()
            },
            ReadOutcome::Missing => TrustState::default(),
            ReadOutcome::Corrupt => Self::start_after_reset(dir),
        })
    }

    /// The damaged file was moved aside: start empty, and write the reset
    /// mark right away so it outlives this run even if nothing gets trusted.
    fn start_after_reset(dir: &Path) -> TrustState {
        let state = TrustState {
            reset_at: Some(unix_now()),
            ..TrustState::default()
        };
        if let Err(err) = write_state(dir, &state) {
            crate::app_log::error(format!("could not record the trusted hosts reset: {err}"));
        }
        state
    }

    /// Returns the [`Verdict`] for a presented host key without mutating the
    /// store. Locks only briefly, never waits for a write, and never holds a
    /// lock across an `.await`.
    pub fn verdict(&self, host: &str, port: u16, presented_fingerprint: &str) -> Verdict {
        let key = host_key(host, port);
        self.state.read(
            |state| match verdict_for(state.hosts.get(&key), presented_fingerprint) {
                Verdict::Unknown if state.may_miss_hosts() => Verdict::Unverifiable,
                verdict => verdict,
            },
        )
    }

    /// When the trusted hosts were reset after a damaged file (unix seconds),
    /// unless the user dismissed it.
    pub fn reset_at(&self) -> Option<u64> {
        self.state.read(|state| state.reset_at)
    }

    /// The user acknowledged the reset: hosts without a record are plain
    /// first contacts again.
    pub fn dismiss_reset(&self) -> Result<(), AppError> {
        let turn = self.state.begin_write();
        let mut state = turn.current();
        if state.reset_at.take().is_none() {
            return Ok(());
        }
        self.persist(&state)?;
        turn.commit(state);
        Ok(())
    }

    /// Records (TOFU) or overwrites (accepted key change) the host key for
    /// `host:port`, persisting the whole store atomically. Trusted for this
    /// run even when the write fails, and from before the write, so a connect
    /// meanwhile isn't asked again.
    pub fn trust(&self, host: &str, port: u16, entry: KnownHost) -> Result<(), AppError> {
        let turn = self.state.begin_write();
        let mut state = turn.current();
        self.ensure_loaded(&mut state)?;
        state.hosts.insert(host_key(host, port), entry);
        turn.publish(state.clone());
        self.persist(&state)
    }

    /// Test/introspection helper: the stored record for a host, if any.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn get(&self, host: &str, port: u16) -> Option<KnownHost> {
        self.state
            .read(|state| state.hosts.get(&host_key(host, port)).cloned())
    }

    /// Snapshot of every trusted host for the management UI, sorted by `id`
    /// (`host:port`) so the list has a stable order across calls. Locks only
    /// to clone the map out; never across I/O.
    pub fn list(&self) -> Vec<KnownHostEntry> {
        let mut entries: Vec<KnownHostEntry> = self.state.read(|state| {
            state
                .hosts
                .iter()
                .map(|(id, host)| KnownHostEntry {
                    id: id.clone(),
                    key_type: host.key_type.clone(),
                    fingerprint: host.fingerprint.clone(),
                })
                .collect()
        });
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        entries
    }

    /// Forget a trusted host by its composite `id` (`host:port`), persisting
    /// the store afterwards. Returns whether an entry was actually removed, so
    /// forgetting an id that is already gone is a harmless `Ok(false)` (the row
    /// the user clicked simply no longer exists) rather than an error. The
    /// store is only rewritten when something changed.
    pub fn forget(&self, id: &str) -> Result<bool, AppError> {
        let turn = self.state.begin_write();
        let mut state = turn.current();
        self.ensure_loaded(&mut state)?;
        let removed = state.hosts.remove(id).is_some();
        let persisted = if removed {
            self.persist(&state)
        } else {
            Ok(())
        };
        turn.commit(state);
        persisted.map(|()| removed)
    }

    /// Read a file that was unreadable at launch before changing it, so a
    /// write never replaces what it holds.
    fn ensure_loaded(&self, state: &mut TrustState) -> Result<(), AppError> {
        if !state.unreadable {
            return Ok(());
        }
        *state = Self::read_from_disk(&self.dir).ok_or_else(|| {
            AppError::Io("the trusted hosts file can't be read; it was left untouched".to_string())
        })?;
        Ok(())
    }

    /// Atomically persists the trust state (see [`atomic_file::write_json`]).
    /// Callers hold their write turn while writing, so two writes can't land
    /// out of order and drop the newer one from disk.
    fn persist(&self, state: &TrustState) -> Result<(), AppError> {
        write_state(&self.dir, state)
    }
}

fn write_state(dir: &Path, state: &TrustState) -> Result<(), AppError> {
    let file = KnownHostsFile {
        version: CURRENT_VERSION,
        hosts: state.hosts.clone(),
        reset_at: state.reset_at,
    };
    atomic_file::write_json(dir, KNOWN_HOSTS_FILE, &file)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
