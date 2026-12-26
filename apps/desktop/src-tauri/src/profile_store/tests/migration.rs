use super::*;

#[test]
fn a_version_1_file_loads_each_profile_as_one_tab() {
    let dir = tempdir().unwrap();
    let legacy = r#"{
            "version": 1,
            "defaultProfileId": "p1",
            "profiles": [{
                "id": "p1",
                "name": "Homelab",
                "grid": { "rows": 1, "cols": 2, "rowSizes": [1.0], "colSizes": [0.5, 0.5] },
                "panes": [{ "deviceId": "dev-1" }, { "deviceId": null }]
            }]
        }"#;
    fs::write(dir.path().join(PROFILES_FILE), legacy).unwrap();

    let list = ProfileStore::load(dir.path().to_path_buf()).list();

    assert_eq!(list.default_profile_id, Some("p1".to_string()));
    let tabs = &list.profiles[0].tabs;
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].name, "Homelab");
    assert_eq!(tabs[0].panes[0].device_id, Some("dev-1".to_string()));
    assert!(list.migrated_from_v1);
}

#[test]
fn a_version_1_file_is_converted_on_load_once() {
    let dir = tempdir().unwrap();
    let legacy = serde_json::json!({
        "version": 1,
        "defaultProfileId": null,
        "profiles": [{
            "id": "p1",
            "name": "Homelab",
            "grid": { "rows": 1, "cols": 1, "rowSizes": [1.0], "colSizes": [1.0] },
            "panes": [{ "deviceId": null }]
        }]
    });
    fs::write(dir.path().join(PROFILES_FILE), legacy.to_string()).unwrap();

    ProfileStore::load(dir.path().to_path_buf());

    let raw = fs::read_to_string(dir.path().join(PROFILES_FILE)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["version"], 2);
    assert_eq!(value["profiles"][0]["tabs"][0]["name"], "Homelab");
    let again = ProfileStore::load(dir.path().to_path_buf()).list();
    assert!(
        !again.migrated_from_v1,
        "converted once, not on every launch"
    );
}

#[test]
fn the_migration_flag_clears_on_the_next_write() {
    let dir = tempdir().unwrap();
    let legacy = r#"{ "version": 1, "defaultProfileId": null, "profiles": [] }"#;
    fs::write(dir.path().join(PROFILES_FILE), legacy).unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    assert!(store.list().migrated_from_v1);

    store.upsert(sample_profile("Homelab")).unwrap();

    assert!(!store.list().migrated_from_v1);
}

#[test]
fn a_current_or_missing_file_is_not_flagged_as_migrated() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::load(dir.path().to_path_buf());
    assert!(!store.list().migrated_from_v1);
    store.upsert(sample_profile("Homelab")).unwrap();
    assert!(
        !ProfileStore::load(dir.path().to_path_buf())
            .list()
            .migrated_from_v1
    );
}
