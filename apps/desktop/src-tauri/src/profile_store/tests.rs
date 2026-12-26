use super::*;
use crate::profile::{Grid, Pane, ProfileTab};
use std::fs;
use tempfile::tempdir;

mod migration;

fn sample_tab(device_ids: [Option<&str>; 2]) -> ProfileTab {
    ProfileTab {
        name: "Tab".to_string(),
        grid: Grid {
            rows: 1,
            cols: 2,
            row_sizes: vec![1.0],
            col_sizes: vec![0.5, 0.5],
        },
        panes: device_ids
            .into_iter()
            .map(|id| Pane {
                device_id: id.map(str::to_string),
            })
            .collect(),
    }
}

fn sample_profile(name: &str) -> Profile {
    Profile {
        id: String::new(),
        name: name.to_string(),
        tabs: vec![sample_tab([None, None])],
    }
}

fn sample_profile_with_devices(name: &str, device_ids: [Option<&str>; 2]) -> Profile {
    Profile {
        tabs: vec![sample_tab(device_ids)],
        ..sample_profile(name)
    }
}

/// The first tab's pane device ids.
fn pane_ids(profile: &Profile) -> Vec<Option<String>> {
    profile.tabs[0]
        .panes
        .iter()
        .map(|p| p.device_id.clone())
        .collect()
}

#[test]
fn missing_file_yields_empty_store() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let list = store.list();
    assert!(list.profiles.is_empty());
    assert_eq!(list.default_profile_id, None);
    // No file should have been created just by loading.
    assert!(!dir.path().join(PROFILES_FILE).exists());
}

#[test]
fn crud_round_trip_persists_across_loads() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    assert!(!saved.id.is_empty());
    assert_eq!(store.list().profiles, vec![saved.clone()]);

    // Reload from disk into a fresh store to prove persistence, not just
    // in-memory state.
    let reloaded = ProfileStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.list().profiles, vec![saved]);
}

#[test]
fn upsert_with_empty_id_generates_a_valid_uuidv4() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    let parsed = Uuid::parse_str(&saved.id).expect("id should be a valid UUID");
    assert_eq!(parsed.get_version_num(), 4);
}

#[test]
fn upsert_with_existing_id_replaces_in_place_not_append() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();

    let mut updated = saved.clone();
    updated.name = "Homelab renamed".to_string();
    let saved_again = store.upsert(updated).unwrap();

    assert_eq!(saved_again.id, saved.id);
    let all = store.list().profiles;
    assert_eq!(all.len(), 1, "upsert must replace, not duplicate");
    assert_eq!(all[0].name, "Homelab renamed");
}

#[test]
fn upsert_with_unknown_nonempty_id_creates_with_that_id() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let mut profile = sample_profile("Homelab");
    profile.id = "11111111-1111-4111-8111-111111111111".to_string();
    let saved = store.upsert(profile).unwrap();
    assert_eq!(saved.id, "11111111-1111-4111-8111-111111111111");
    assert_eq!(store.list().profiles.len(), 1);
}

#[test]
fn upsert_validation_rejection_does_not_touch_disk() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let mut invalid = sample_profile("Homelab");
    invalid.name = String::new();

    let err = store.upsert(invalid).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(store.list().profiles.is_empty());
    assert!(
        !dir.path().join(PROFILES_FILE).exists(),
        "a rejected upsert must not create profiles.json"
    );
}

#[test]
fn delete_removes_profile() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    store.delete(&saved.id).unwrap();
    assert!(store.list().profiles.is_empty());
}

#[test]
fn delete_unknown_id_returns_not_found() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let err = store.delete("does-not-exist").unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)));
}

#[test]
fn atomic_write_leaves_no_leftover_temp_file_and_valid_content() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    store.upsert(sample_profile("Homelab")).unwrap();
    store.upsert(sample_profile("Office")).unwrap();

    let entries: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries,
        vec![PROFILES_FILE.to_string()],
        "only the final profiles.json should remain — no dangling .tmp- files"
    );

    let raw = fs::read_to_string(dir.path().join(PROFILES_FILE)).unwrap();
    let parsed: ProfilesFile = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed.version, 2);
    assert_eq!(parsed.profiles.len(), 2);
}

#[test]
fn a_stray_leftover_temp_file_does_not_break_loading() {
    // Simulates a crash between the temp-write and the rename in a
    // previous process: a `.tmp-*` file sits next to a valid
    // profiles.json. Loading must only ever consider profiles.json.
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    fs::write(dir.path().join("profiles.json.tmp-leftover"), "not json").unwrap();

    let reloaded = ProfileStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.list().profiles, vec![saved]);
}

#[test]
fn corrupt_file_is_backed_up_and_store_starts_empty() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join(PROFILES_FILE), "{ not valid json ").unwrap();

    let store = ProfileStore::load(dir.path().to_path_buf());
    assert!(store.list().profiles.is_empty());

    // Original corrupt file is gone from its original path...
    assert!(!dir.path().join(PROFILES_FILE).exists());

    // ...and a backup with the expected naming pattern exists containing
    // the original (corrupt) content, so nothing was silently destroyed.
    let backups: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("profiles.json.corrupt-"))
        .collect();
    assert_eq!(backups.len(), 1, "expected exactly one backup file");
    let backup_content = fs::read_to_string(dir.path().join(&backups[0])).unwrap();
    assert_eq!(backup_content, "{ not valid json ");

    // The store is still usable afterward.
    store.upsert(sample_profile("Homelab")).unwrap();
    assert!(dir.path().join(PROFILES_FILE).exists());
}

// -- persist failure must not diverge memory from disk ------------

/// Forces the store's next `persist()` to fail (see the identical helper
/// in `store.rs` for why a blocking file, not a permission bit, is used).
fn block_store_dir_with_a_file(dir: &Path) {
    if dir.is_dir() {
        fs::remove_dir_all(dir).unwrap();
    }
    fs::write(dir, "blocking file").unwrap();
}

#[test]
fn upsert_leaves_memory_unchanged_when_persist_fails() {
    let root = tempdir().unwrap();
    let store_dir = root.path().join("store");
    block_store_dir_with_a_file(&store_dir);
    let store = ProfileStore::load(store_dir);

    let err = store.upsert(sample_profile("Homelab")).unwrap_err();
    assert!(matches!(err, AppError::Io(_)));
    assert!(
        store.list().profiles.is_empty(),
        "a failed persist must not leave the upsert applied in memory"
    );
}

#[test]
fn delete_leaves_memory_unchanged_when_persist_fails() {
    let root = tempdir().unwrap();
    let store_dir = root.path().join("store");
    let store = ProfileStore::load(store_dir.clone());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();

    block_store_dir_with_a_file(&store_dir);

    let err = store.delete(&saved.id).unwrap_err();
    assert!(matches!(err, AppError::Io(_)));
    assert_eq!(
        store.list().profiles,
        vec![saved],
        "a failed persist must not leave the delete applied in memory"
    );
}

#[test]
fn set_default_leaves_memory_unchanged_when_persist_fails() {
    let root = tempdir().unwrap();
    let store_dir = root.path().join("store");
    let store = ProfileStore::load(store_dir.clone());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();

    block_store_dir_with_a_file(&store_dir);

    let err = store.set_default(Some(saved.id)).unwrap_err();
    assert!(matches!(err, AppError::Io(_)));
    assert_eq!(
        store.list().default_profile_id,
        None,
        "a failed persist must not leave the default applied in memory"
    );
}

#[test]
fn clear_device_leaves_memory_unchanged_when_persist_fails() {
    let root = tempdir().unwrap();
    let store_dir = root.path().join("store");
    let store = ProfileStore::load(store_dir.clone());
    let saved = store
        .upsert(sample_profile_with_devices(
            "Homelab",
            [Some("dev-1"), None],
        ))
        .unwrap();

    block_store_dir_with_a_file(&store_dir);

    let err = store.clear_device("dev-1").unwrap_err();
    assert!(matches!(err, AppError::Io(_)));
    assert_eq!(
        store.list().profiles,
        vec![saved],
        "a failed persist must not leave the referential cleanup applied in memory"
    );
}

#[test]
fn wire_format_wrapper_matches_spec_shape() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    store.set_default(Some(saved.id.clone())).unwrap();

    let raw = fs::read_to_string(dir.path().join(PROFILES_FILE)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["version"], 2);
    assert_eq!(value["defaultProfileId"], saved.id);
    assert!(value["profiles"].is_array());
    assert_eq!(value["profiles"][0]["id"], saved.id);
}

// -- defaultProfileId invariants ---------------

#[test]
fn deleting_the_default_profile_clears_default_profile_id() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    store.set_default(Some(saved.id.clone())).unwrap();
    assert_eq!(store.list().default_profile_id, Some(saved.id.clone()));

    store.delete(&saved.id).unwrap();

    assert_eq!(store.list().default_profile_id, None);

    // Also true after a reload, i.e. it was actually persisted.
    let reloaded = ProfileStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.list().default_profile_id, None);
}

#[test]
fn deleting_a_non_default_profile_leaves_default_unchanged() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let default = store.upsert(sample_profile("Homelab")).unwrap();
    let other = store.upsert(sample_profile("Office")).unwrap();
    store.set_default(Some(default.id.clone())).unwrap();

    store.delete(&other.id).unwrap();

    assert_eq!(store.list().default_profile_id, Some(default.id));
}

#[test]
fn set_default_to_nonexistent_id_is_not_found_and_does_not_change_state() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    store.set_default(Some(saved.id.clone())).unwrap();

    let err = store
        .set_default(Some("does-not-exist".to_string()))
        .unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)));

    // The previous default must survive the rejected call.
    assert_eq!(store.list().default_profile_id, Some(saved.id));
}

#[test]
fn set_default_to_none_clears_default() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    store.set_default(Some(saved.id)).unwrap();

    store.set_default(None).unwrap();

    assert_eq!(store.list().default_profile_id, None);
}

#[test]
fn set_default_persists_across_reload() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let saved = store.upsert(sample_profile("Homelab")).unwrap();
    store.set_default(Some(saved.id.clone())).unwrap();

    let reloaded = ProfileStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.list().default_profile_id, Some(saved.id));
}

// -- device-deletion referential cleanup -------

#[test]
fn clear_device_nulls_matching_panes_across_profiles() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let with_device = store
        .upsert(sample_profile_with_devices(
            "Homelab",
            [Some("dev-1"), Some("dev-2")],
        ))
        .unwrap();
    let also_with_device = store
        .upsert(sample_profile_with_devices("Office", [Some("dev-1"), None]))
        .unwrap();

    store.clear_device("dev-1").unwrap();

    let profiles = store.list().profiles;
    let updated = profiles.iter().find(|p| p.id == with_device.id).unwrap();
    assert_eq!(
        pane_ids(updated),
        vec![None, Some("dev-2".to_string())],
        "dev-1 pane nulled, dev-2 pane untouched"
    );
    let updated_other = profiles
        .iter()
        .find(|p| p.id == also_with_device.id)
        .unwrap();
    assert_eq!(pane_ids(updated_other)[0], None);

    // Persisted, not just in-memory.
    let reloaded = ProfileStore::load(dir.path().to_path_buf());
    let reloaded_profile = reloaded
        .list()
        .profiles
        .into_iter()
        .find(|p| p.id == with_device.id)
        .unwrap();
    assert_eq!(pane_ids(&reloaded_profile)[0], None);
}

#[test]
fn clear_device_nulls_matching_panes_in_every_tab() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let mut profile = sample_profile_with_devices("Homelab", [Some("dev-2"), None]);
    profile.tabs.push(sample_tab([None, Some("dev-1")]));
    let saved = store.upsert(profile).unwrap();

    store.clear_device("dev-1").unwrap();

    let updated = store
        .list()
        .profiles
        .into_iter()
        .find(|p| p.id == saved.id)
        .unwrap();
    assert_eq!(updated.tabs[1].panes[1].device_id, None);
    assert_eq!(pane_ids(&updated)[0], Some("dev-2".to_string()));
}

#[test]
fn clear_device_leaves_unreferenced_profiles_untouched() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    let unrelated = store
        .upsert(sample_profile_with_devices("Office", [Some("dev-2"), None]))
        .unwrap();

    store.clear_device("dev-1").unwrap();

    let profiles = store.list().profiles;
    let still = profiles.iter().find(|p| p.id == unrelated.id).unwrap();
    assert_eq!(pane_ids(still)[0], Some("dev-2".to_string()));
}

#[test]
fn clear_device_with_no_matches_does_not_write_the_file() {
    // An empty store (never saved anything) must not have profiles.json
    // conjured into existence by an unrelated device deletion.
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());

    store.clear_device("dev-1").unwrap();

    assert!(!dir.path().join(PROFILES_FILE).exists());
}

// -- reload: multi-instance sync ---------------------------------------

#[test]
fn reload_picks_up_profiles_and_default_written_by_another_instance() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    store.upsert(sample_profile("Homelab")).unwrap();
    assert_eq!(store.list().profiles.len(), 1);
    assert_eq!(store.list().default_profile_id, None);

    // A second instance adds a profile and marks it default.
    let other = ProfileStore::load(dir.path().to_path_buf());
    let added = other.upsert(sample_profile("Office")).unwrap();
    other.set_default(Some(added.id.clone())).unwrap();

    assert_eq!(store.list().profiles.len(), 1, "stale until reloaded");

    store.reload();

    let list = store.list();
    assert_eq!(list.profiles.len(), 2);
    assert_eq!(list.default_profile_id, Some(added.id));
}

#[test]
fn reload_recovers_to_empty_when_the_file_disappears() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    store.upsert(sample_profile("Homelab")).unwrap();
    store
        .set_default(Some(store.list().profiles[0].id.clone()))
        .unwrap();

    fs::remove_file(dir.path().join(PROFILES_FILE)).unwrap();
    store.reload();

    let list = store.list();
    assert!(list.profiles.is_empty());
    assert_eq!(list.default_profile_id, None);
}
