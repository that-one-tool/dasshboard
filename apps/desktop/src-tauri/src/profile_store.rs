//! `ProfileStore`: loads/saves `profiles.json` with atomic
//! writes, recovering rather than crashing on a missing or corrupt file.
//! Mirrors `DeviceStore` (see `store.rs`) closely — same load/backup/persist
//! shape — plus the profile-specific `defaultProfileId` bookkeeping and the
//! device-deletion referential-cleanup method used by `delete_device`.
//!
//! Takes a directory path injected by the caller (not a hardcoded app dir)
//! so tests can point it at a temp dir.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::atomic_file;
use crate::error::AppError;
use crate::profile::Profile;
use crate::store_cell::{StoreCell, WriteTurn};

const PROFILES_FILE: &str = "profiles.json";
/// 2 = multi-tab profiles (`tabs`); version-1 profiles (one top-level `grid` +
/// `panes`) still load, as a single tab (see `Profile`'s deserializer).
const CURRENT_VERSION: u32 = 2;

/// On-disk shape of `profiles.json`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfilesFile {
    version: u32,
    default_profile_id: Option<String>,
    profiles: Vec<Profile>,
}

/// Return shape of `list_profiles`: `{ defaultProfileId, profiles }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileList {
    pub default_profile_id: Option<String>,
    pub profiles: Vec<Profile>,
    /// True when this run converted a version-1 (single-grid) `profiles.json`
    /// on load, until the next write: the frontend's cue to adopt the open
    /// tabs' names into the converted profiles, once.
    pub migrated_from_v1: bool,
}

#[derive(Default, Clone)]
struct ProfilesState {
    default_profile_id: Option<String>,
    profiles: Vec<Profile>,
    migrated_from_v1: bool,
}

pub struct ProfileStore {
    dir: PathBuf,
    state: StoreCell<ProfilesState>,
}

impl ProfileStore {
    /// Loads `dir/profiles.json`. Never panics and never returns an error to
    /// the caller:
    /// - missing file → empty store, no default (created on first save);
    /// - corrupt → backed up, empty store;
    /// - unreadable → empty store, never saved over unread.
    ///
    /// A version-1 file is rewritten in the current format right away (best
    /// effort, logged), so the conversion — and `migrated_from_v1` — happens
    /// on one launch only.
    pub fn load(dir: PathBuf) -> Self {
        let read = Self::read_from_disk(&dir);
        if let Some(state) = read.as_ref().filter(|state| state.migrated_from_v1) {
            if let Err(err) = write_file(&dir, state) {
                crate::app_log::error(format!("failed to convert {PROFILES_FILE}: {err}"));
            }
        }
        ProfileStore {
            dir,
            state: StoreCell::from_read(read, Default::default()),
        }
    }

    /// Re-reads `profiles.json` from disk, replacing the in-memory profile list
    /// and default id. Lets a second running app instance pick up profiles
    /// another instance saved, renamed, or deleted (see `reload_config`). Same
    /// recovery semantics as [`load`](Self::load), except an unreadable file
    /// keeps the current state.
    pub fn reload(&self) {
        let turn = self.state.begin_write();
        if let Some(state) = Self::read_from_disk(&self.dir) {
            turn.commit(state);
        }
    }

    /// The read shared by `load`, `reload` and saving (see
    /// [`atomic_file::reread_recovering`]); `None` when unreadable.
    fn read_from_disk(dir: &Path) -> Option<ProfilesState> {
        atomic_file::reread_recovering::<ProfilesFile, _>(
            dir,
            PROFILES_FILE,
            |file| ProfilesState {
                default_profile_id: file.default_profile_id,
                profiles: file.profiles,
                migrated_from_v1: file.version < CURRENT_VERSION,
            },
            ProfilesState::default,
        )
    }

    fn begin_save(&self) -> Result<WriteTurn<'_, ProfilesState>, AppError> {
        let reread = || Self::read_from_disk(&self.dir);
        self.state.begin_loaded_write(PROFILES_FILE, reread)
    }

    /// All profiles plus the current default id (`list_profiles`).
    pub fn list(&self) -> ProfileList {
        self.state.read(|state| ProfileList {
            default_profile_id: state.default_profile_id.clone(),
            profiles: state.profiles.clone(),
            migrated_from_v1: state.migrated_from_v1,
        })
    }

    /// Upserts by `id`: an empty/blank `id` creates a new profile with a
    /// fresh UUIDv4; a non-empty `id` matching an existing profile replaces
    /// it in place; a non-empty `id` matching nothing creates it with that
    /// id (mirrors `DeviceStore::upsert`). Validates before writing anything
    /// to disk.
    pub fn upsert(&self, mut profile: Profile) -> Result<Profile, AppError> {
        if profile.id.trim().is_empty() {
            profile.id = Uuid::new_v4().to_string();
        }
        profile.validate()?;

        // Persist-then-commit (mirrors `DeviceStore::upsert`): mutate a local
        // copy of the profile list, persist it, and only make it current
        // once `persist()` succeeds.
        let turn = self.begin_save()?;
        let current = turn.current();
        let mut profiles = current.profiles.clone();
        match profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(existing) => *existing = profile.clone(),
            None => profiles.push(profile.clone()),
        }
        let candidate = ProfilesState {
            default_profile_id: current.default_profile_id.clone(),
            profiles,
            migrated_from_v1: false,
        };
        self.persist(&candidate)?;
        turn.commit(candidate);
        Ok(profile)
    }

    /// Removes the profile with the given id. Returns `AppError::NotFound` if
    /// no profile with that id exists. If the deleted profile was the
    /// default, `defaultProfileId` is cleared to `null` so it
    /// never dangles.
    pub fn delete(&self, id: &str) -> Result<(), AppError> {
        let turn = self.begin_save()?;
        let current = turn.current();
        let index = current
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| AppError::NotFound(format!("profile '{id}' not found")))?;

        // Persist-then-commit (see `upsert`).
        let mut profiles = current.profiles.clone();
        profiles.remove(index);
        let default_profile_id = if current.default_profile_id.as_deref() == Some(id) {
            None
        } else {
            current.default_profile_id.clone()
        };
        let candidate = ProfilesState {
            default_profile_id,
            profiles,
            migrated_from_v1: false,
        };
        self.persist(&candidate)?;
        turn.commit(candidate);
        Ok(())
    }

    /// Sets (or clears, with `None`) the default profile id. Decision: a
    /// `Some(id)` that doesn't match any stored profile is rejected with
    /// `AppError::NotFound` rather than silently stored as a dangling
    /// reference — the frontend flow always saves a profile before pointing
    /// the default at it, so there's no legitimate case for setting a
    /// default to an id that doesn't exist yet.
    pub fn set_default(&self, profile_id: Option<String>) -> Result<(), AppError> {
        let turn = self.begin_save()?;
        let current = turn.current();
        if let Some(id) = &profile_id {
            if !current.profiles.iter().any(|p| &p.id == id) {
                return Err(AppError::NotFound(format!("profile '{id}' not found")));
            }
        }
        // Persist-then-commit (see `upsert`).
        let candidate = ProfilesState {
            default_profile_id: profile_id,
            profiles: current.profiles.clone(),
            migrated_from_v1: false,
        };
        self.persist(&candidate)?;
        turn.commit(candidate);
        Ok(())
    }

    /// Referential cleanup used by `delete_device`:
    /// nulls out `panes[].deviceId` for every pane, in every tab of every
    /// profile, that references `device_id`. Only persists if something actually changed,
    /// so deleting a device that no profile references doesn't rewrite
    /// `profiles.json` (or create it) needlessly.
    pub fn clear_device(&self, device_id: &str) -> Result<(), AppError> {
        let turn = self.begin_save()?;
        let current = turn.current();
        let mut profiles = current.profiles.clone();
        let mut changed = false;
        let panes = profiles
            .iter_mut()
            .flat_map(|profile| profile.tabs.iter_mut())
            .flat_map(|tab| tab.panes.iter_mut());
        for pane in panes {
            if pane.device_id.as_deref() == Some(device_id) {
                pane.device_id = None;
                changed = true;
            }
        }
        if changed {
            // Persist-then-commit (see `upsert`).
            let candidate = ProfilesState {
                default_profile_id: current.default_profile_id.clone(),
                profiles,
                migrated_from_v1: false,
            };
            self.persist(&candidate)?;
            turn.commit(candidate);
        }
        Ok(())
    }

    fn persist(&self, state: &ProfilesState) -> Result<(), AppError> {
        write_file(&self.dir, state)
    }
}

/// Atomically writes the whole profile state to `dir/profiles.json` in the
/// current format (see [`atomic_file::write_json`]).
fn write_file(dir: &Path, state: &ProfilesState) -> Result<(), AppError> {
    let file = ProfilesFile {
        version: CURRENT_VERSION,
        default_profile_id: state.default_profile_id.clone(),
        profiles: state.profiles.clone(),
    };
    atomic_file::write_json(dir, PROFILES_FILE, &file)
}

#[cfg(test)]
mod tests;
