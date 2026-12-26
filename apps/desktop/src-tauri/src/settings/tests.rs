use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn missing_file_yields_defaults_without_creating_it() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    let s = store.get();
    assert_eq!(s.terminal.font_size, DEFAULT_FONT_SIZE);
    assert_eq!(s.terminal.theme, TerminalTheme::Dark);
    assert_eq!(s.last_profile_id, None);
    assert!(!dir.path().join(SETTINGS_FILE).exists());
}

#[test]
fn save_round_trips_across_loads() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    let mut s = store.get();
    s.terminal.font_size = 18;
    s.terminal.theme = TerminalTheme::Light;
    s.last_profile_id = Some("profile-123".to_string());
    s.language = Some("fr".to_string());
    store.save(s.clone()).unwrap();

    let reloaded = SettingsStore::load(dir.path().to_path_buf());
    let back = reloaded.get();
    assert_eq!(back.terminal.font_size, 18);
    assert_eq!(back.terminal.theme, TerminalTheme::Light);
    assert_eq!(back.last_profile_id, Some("profile-123".to_string()));
    assert_eq!(back.language, Some("fr".to_string()));
}

#[test]
fn save_clamps_font_size_and_defaults_empty_family() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    let mut s = store.get();
    s.terminal.font_size = 9999;
    s.terminal.font_family = "   ".to_string();
    let saved = store.save(s).unwrap();
    assert_eq!(saved.terminal.font_size, MAX_FONT_SIZE);
    assert_eq!(saved.terminal.font_family, DEFAULT_FONT_FAMILY);

    let mut s2 = store.get();
    s2.terminal.font_size = 1;
    let saved2 = store.save(s2).unwrap();
    assert_eq!(saved2.terminal.font_size, MIN_FONT_SIZE);
}

#[test]
fn atomic_write_leaves_no_temp_files() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    store.save(store.get()).unwrap();
    let entries: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec![SETTINGS_FILE.to_string()]);
}

#[test]
fn corrupt_file_is_backed_up_and_defaults_used() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join(SETTINGS_FILE), "{ not json").unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().terminal.font_size, DEFAULT_FONT_SIZE);
    assert!(!dir.path().join(SETTINGS_FILE).exists());
    let backups: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("settings.json.corrupt-"))
        .collect();
    assert_eq!(backups.len(), 1);
}

#[test]
fn deserializes_older_file_missing_new_fields_via_defaults() {
    // A settings.json written before `lastProfileId` existed must still load.
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 16, "fontFamily": "Consolas", "theme": "light" } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    let s = store.get();
    assert_eq!(s.terminal.font_size, 16);
    assert_eq!(s.last_profile_id, None);
}

#[test]
fn ignores_legacy_last_grid_field_from_older_files() {
    // A settings.json written when the retired `lastGrid` field still
    // existed must load cleanly (the now-unknown key is ignored) with
    // `last_profile_id` defaulting to None.
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" }, "lastGrid": { "rows": 2, "cols": 2, "rowSizes": [0.5, 0.5], "colSizes": [0.5, 0.5] } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    let s = store.get();
    assert_eq!(s.terminal.font_size, 14);
    assert_eq!(s.last_profile_id, None);
}

// -- persist failure must not diverge memory from disk ------------

#[test]
fn save_leaves_memory_unchanged_when_persist_fails() {
    let root = tempdir().unwrap();
    let store_dir = root.path().join("store");
    // Block the store's target directory with a plain file so
    // `persist`'s `create_dir_all` fails deterministically (see the
    // identical technique in `store.rs`/`profile_store.rs`).
    fs::write(&store_dir, "blocking file").unwrap();
    let store = SettingsStore::load(store_dir);

    let mut s = store.get();
    s.terminal.font_size = 20;
    let err = store.save(s).unwrap_err();
    assert!(matches!(err, AppError::Io(_)));
    assert_eq!(
        store.get().terminal.font_size,
        DEFAULT_FONT_SIZE,
        "a failed persist must not leave the save applied in memory"
    );
}

#[test]
fn save_clamps_scrollback_and_defaults_when_field_absent() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    // Default is applied when nothing is set.
    assert_eq!(store.get().terminal.scrollback, DEFAULT_SCROLLBACK);

    // Clamp an absurdly high value down to the cap.
    let mut s = store.get();
    s.terminal.scrollback = 10_000_000;
    let saved = store.save(s).unwrap();
    assert_eq!(saved.terminal.scrollback, MAX_SCROLLBACK);

    // 0 (no scrollback) is valid and preserved.
    let mut s2 = store.get();
    s2.terminal.scrollback = 0;
    let saved2 = store.save(s2).unwrap();
    assert_eq!(saved2.terminal.scrollback, 0);
}

#[test]
fn deserializes_older_file_missing_scrollback_field() {
    // A settings.json written before `scrollback` existed must still load,
    // defaulting to DEFAULT_SCROLLBACK.
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().terminal.scrollback, DEFAULT_SCROLLBACK);
}

#[test]
fn save_clamps_keepalive_and_defaults_when_group_absent() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    // Defaults applied when nothing is set.
    assert_eq!(
        store.get().keepalive.interval_secs,
        DEFAULT_KEEPALIVE_INTERVAL
    );
    assert_eq!(store.get().keepalive.count_max, DEFAULT_KEEPALIVE_COUNT_MAX);

    // Interval clamps to the cap; 0 (disabled) is valid and preserved.
    let mut s = store.get();
    s.keepalive.interval_secs = 999_999;
    s.keepalive.count_max = 0; // below min → clamps up to 1
    let saved = store.save(s).unwrap();
    assert_eq!(saved.keepalive.interval_secs, MAX_KEEPALIVE_INTERVAL);
    assert_eq!(saved.keepalive.count_max, MIN_KEEPALIVE_COUNT_MAX);

    let mut s2 = store.get();
    s2.keepalive.interval_secs = 0;
    s2.keepalive.count_max = 100; // above max → clamps down
    let saved2 = store.save(s2).unwrap();
    assert_eq!(saved2.keepalive.interval_secs, 0);
    assert_eq!(saved2.keepalive.count_max, MAX_KEEPALIVE_COUNT_MAX);
}

#[test]
fn deserializes_older_file_missing_keepalive_group() {
    // A settings.json written before `keepalive` existed must still load,
    // defaulting the whole group.
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().keepalive, KeepaliveSettings::default());
}

#[test]
fn save_clamps_sftp_idle_and_defaults_when_group_absent() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    // Default applied when nothing is set.
    assert_eq!(
        store.get().sftp.idle_disconnect_mins,
        DEFAULT_SFTP_IDLE_DISCONNECT_MINS
    );

    // Above the cap clamps down; 0 (disabled) is valid and preserved.
    let mut s = store.get();
    s.sftp.idle_disconnect_mins = 999_999;
    let saved = store.save(s).unwrap();
    assert_eq!(
        saved.sftp.idle_disconnect_mins,
        MAX_SFTP_IDLE_DISCONNECT_MINS
    );

    let mut s2 = store.get();
    s2.sftp.idle_disconnect_mins = 0;
    let saved2 = store.save(s2).unwrap();
    assert_eq!(saved2.sftp.idle_disconnect_mins, 0);
}

#[test]
fn deserializes_older_file_missing_sftp_group() {
    // A settings.json written before `sftp` existed must still load,
    // defaulting the whole group.
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().sftp, SftpSettings::default());
}

#[test]
fn the_editor_command_defaults_to_empty_and_is_trimmed_on_save() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "sftp": { "idleDisconnectMins": 5 } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().sftp.editor_command, "");

    let mut s = store.get();
    s.sftp.editor_command = "  code --new-window  ".to_string();
    let saved = store.save(s).unwrap();
    assert_eq!(saved.sftp.editor_command, "code --new-window");
    let value = serde_json::to_value(&saved).unwrap();
    assert_eq!(value["sftp"]["editorCommand"], "code --new-window");
}

#[test]
fn wire_format_is_camel_case() {
    let s = Settings::default();
    let value = serde_json::to_value(&s).unwrap();
    assert_eq!(value["terminal"]["fontSize"], DEFAULT_FONT_SIZE);
    assert_eq!(value["terminal"]["scrollback"], DEFAULT_SCROLLBACK);
    assert_eq!(value["terminal"]["theme"], "dark");
    assert_eq!(
        value["keepalive"]["intervalSecs"],
        DEFAULT_KEEPALIVE_INTERVAL
    );
    assert_eq!(value["keepalive"]["countMax"], DEFAULT_KEEPALIVE_COUNT_MAX);
    assert_eq!(
        value["sftp"]["idleDisconnectMins"],
        DEFAULT_SFTP_IDLE_DISCONNECT_MINS
    );
    assert!(value.get("lastProfileId").is_some()); // present as null
    assert!(value.get("language").is_some()); // present as null
    assert!(value["language"].is_null());
}

#[test]
fn update_check_on_launch_is_off_by_default_and_round_trips() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert!(!store.get().updates.check_on_launch);

    let mut s = store.get();
    s.updates.check_on_launch = true;
    store.save(s).unwrap();

    let reloaded = SettingsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get().updates.check_on_launch);
    let value = serde_json::to_value(reloaded.get()).unwrap();
    assert_eq!(value["updates"]["checkOnLaunch"], true);
}

#[test]
fn deserializes_older_file_missing_updates_group() {
    // A settings.json written before `updates` existed must still load,
    // with the launch check off (the app never contacts a server unasked).
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().updates, UpdateSettings::default());
}

#[test]
fn close_to_tray_is_off_by_default_and_round_trips() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert!(!store.get().tray.close_to_tray);

    let mut s = store.get();
    s.tray.close_to_tray = true;
    store.save(s).unwrap();

    let reloaded = SettingsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get().tray.close_to_tray);
    let value = serde_json::to_value(reloaded.get()).unwrap();
    assert_eq!(value["tray"]["closeToTray"], true);
}

#[test]
fn deserializes_older_file_missing_tray_group() {
    // A settings.json written before `tray` existed must still load, with
    // close-to-tray off (closing the window keeps quitting the app).
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" } }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().tray, TraySettings::default());
}

#[test]
fn deserializes_older_file_missing_language_field() {
    // A settings.json written before `language` existed must still load,
    // defaulting the language to None ("follow the OS").
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(SETTINGS_FILE),
        r#"{ "version": 1, "terminal": { "fontSize": 14, "fontFamily": "Consolas", "theme": "dark" }, "lastProfileId": null }"#,
    )
    .unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().language, None);
}

// -- reload: multi-instance sync ---------------------------------------

#[test]
fn reload_picks_up_settings_written_by_another_instance() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    assert_eq!(store.get().terminal.font_size, DEFAULT_FONT_SIZE);

    // A second instance changes the terminal appearance.
    let other = SettingsStore::load(dir.path().to_path_buf());
    let mut s = other.get();
    s.terminal.font_size = 22;
    s.terminal.theme = TerminalTheme::Light;
    other.save(s).unwrap();

    assert_eq!(
        store.get().terminal.font_size,
        DEFAULT_FONT_SIZE,
        "stale until reloaded"
    );

    store.reload();

    assert_eq!(store.get().terminal.font_size, 22);
    assert_eq!(store.get().terminal.theme, TerminalTheme::Light);
}

#[test]
fn reload_recovers_to_defaults_when_the_file_disappears() {
    let dir = tempdir().unwrap();
    let store = SettingsStore::load(dir.path().to_path_buf());
    let mut s = store.get();
    s.terminal.font_size = 20;
    store.save(s).unwrap();

    fs::remove_file(dir.path().join(SETTINGS_FILE)).unwrap();
    store.reload();

    assert_eq!(store.get().terminal.font_size, DEFAULT_FONT_SIZE);
}
