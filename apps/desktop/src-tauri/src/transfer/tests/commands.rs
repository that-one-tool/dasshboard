use super::*;

fn sample_command(name: &str) -> SavedCommand {
    SavedCommand {
        id: String::new(),
        name: name.to_string(),
        text: format!("echo {name}"),
        run: true,
    }
}

#[test]
fn export_commands_writes_expected_envelope() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    state
        .command_store
        .upsert(sample_command("Uptime"))
        .unwrap();

    let out = dir.path().join("out.json");
    assert_eq!(export_commands_impl(&state, &out).unwrap(), 1);

    let raw = fs::read_to_string(&out).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["kind"], "dasshboard.commands");
    assert_eq!(value["version"], 1);
    assert_eq!(value["commands"][0]["name"], "Uptime");
}

#[test]
fn commands_round_trip_export_then_import_adds_copies_and_keeps_originals() {
    let src_dir = tempdir().unwrap();
    let src = test_state(src_dir.path());
    src.command_store.upsert(sample_command("A")).unwrap();
    src.command_store.upsert(sample_command("B")).unwrap();
    let file = src_dir.path().join("commands-export.json");
    export_commands_impl(&src, &file).unwrap();

    let dst_dir = tempdir().unwrap();
    let dst = test_state(dst_dir.path());
    assert_eq!(import_commands_impl(&dst, &file).unwrap(), 2);
    assert_eq!(dst.command_store.list(), src.command_store.list());

    import_commands_impl(&dst, &file).unwrap();
    let list = dst.command_store.list();
    assert_eq!(list.len(), 4);
    assert_eq!(list[..2], src.command_store.list()[..]);
}

#[test]
fn commands_import_is_all_or_nothing() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let file = dir.path().join("bad.json");
    fs::write(
        &file,
        serde_json::json!({
            "kind": "dasshboard.commands",
            "version": 1,
            "commands": [
                { "id": "c1", "name": "Ok", "text": "ls", "run": true },
                { "id": "c2", "name": "Bad", "text": "a\nb", "run": false }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let err = import_commands_impl(&state, &file).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.command_store.list().is_empty());
}

#[test]
fn commands_import_refuses_a_file_naming_one_id_twice() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let file = dir.path().join("dup.json");
    fs::write(
        &file,
        serde_json::json!({
            "kind": "dasshboard.commands",
            "commands": [
                { "id": "c1", "name": "A", "text": "a", "run": true },
                { "id": "c1", "name": "B", "text": "b", "run": true }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let err = import_commands_impl(&state, &file).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.command_store.list().is_empty());
}

#[test]
fn commands_import_rejects_wrong_kind_and_malformed_json() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let wrong = dir.path().join("wrong.json");
    fs::write(
        &wrong,
        serde_json::json!({ "kind": "dasshboard.profiles", "commands": [] }).to_string(),
    )
    .unwrap();
    let broken = dir.path().join("broken.json");
    fs::write(&broken, "not json").unwrap();

    for file in [wrong, broken] {
        let err = import_commands_impl(&state, &file).unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
    }
}
