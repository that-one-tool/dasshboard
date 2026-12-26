use super::*;

#[test]
fn export_profiles_writes_expected_envelope_without_default() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    state
        .profile_store
        .upsert(sample_profile("Homelab"))
        .unwrap();

    let out = dir.path().join("out.json");
    let count = export_profiles_impl(&state, &out).unwrap();
    assert_eq!(count, 1);

    let raw = fs::read_to_string(&out).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["kind"], "dasshboard.profiles");
    assert_eq!(value["version"], 2);
    assert_eq!(value["profiles"].as_array().unwrap().len(), 1);
    assert!(
        value.get("defaultProfileId").is_none(),
        "profiles export must not include defaultProfileId"
    );
}

#[test]
fn profiles_round_trip_export_then_import_restores_them() {
    let src_dir = tempdir().unwrap();
    let src = test_state(src_dir.path());
    src.profile_store.upsert(sample_profile("Homelab")).unwrap();
    src.profile_store.upsert(sample_profile("Office")).unwrap();
    let original = src.profile_store.list().profiles;

    let file = src_dir.path().join("profiles-export.json");
    export_profiles_impl(&src, &file).unwrap();

    let dst_dir = tempdir().unwrap();
    let dst = test_state(dst_dir.path());
    let count = import_profiles_impl(&dst, &file).unwrap();

    assert_eq!(count, 2);
    assert_eq!(dst.profile_store.list().profiles, original);
}

#[test]
fn profiles_import_accepts_a_file_exported_before_multi_tab_profiles() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let file = dir.path().join("legacy.json");
    fs::write(
        &file,
        serde_json::json!({
            "kind": "dasshboard.profiles",
            "version": 1,
            "profiles": [{
                "id": "p1",
                "name": "Homelab",
                "grid": { "rows": 1, "cols": 2, "rowSizes": [1.0], "colSizes": [0.5, 0.5] },
                "panes": [{ "deviceId": null }, { "deviceId": null }]
            }]
        })
        .to_string(),
    )
    .unwrap();

    assert_eq!(import_profiles_impl(&state, &file).unwrap(), 1);
    let imported = &state.profile_store.list().profiles[0];
    assert_eq!(imported.tabs.len(), 1);
    assert_eq!(imported.tabs[0].name, "Homelab");
}

#[test]
fn profiles_import_leaves_default_profile_id_untouched() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    // A local profile that is the current default.
    let local = state.profile_store.upsert(sample_profile("Local")).unwrap();
    state
        .profile_store
        .set_default(Some(local.id.clone()))
        .unwrap();

    // Import a different profile from a file.
    let other_dir = tempdir().unwrap();
    let other = test_state(other_dir.path());
    other
        .profile_store
        .upsert(sample_profile("Imported"))
        .unwrap();
    let file = other_dir.path().join("profiles-export.json");
    export_profiles_impl(&other, &file).unwrap();

    import_profiles_impl(&state, &file).unwrap();

    assert_eq!(
        state.profile_store.list().default_profile_id,
        Some(local.id),
        "import must not touch defaultProfileId"
    );
}

#[test]
fn profiles_import_rejects_malformed_json_and_writes_nothing() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let file = dir.path().join("bad.json");
    fs::write(&file, "not json at all").unwrap();

    let err = import_profiles_impl(&state, &file).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.profile_store.list().profiles.is_empty());
}

#[test]
fn profiles_import_rejects_wrong_kind_and_writes_nothing() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let file = dir.path().join("wrong-kind.json");
    fs::write(
        &file,
        serde_json::json!({
            "kind": "dasshboard.devices",
            "version": 1,
            "profiles": []
        })
        .to_string(),
    )
    .unwrap();

    let err = import_profiles_impl(&state, &file).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.profile_store.list().profiles.is_empty());
}

/* -- command library ------------------------------------------------ */
