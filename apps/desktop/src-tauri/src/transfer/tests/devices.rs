use super::*;

fn risky_devices() -> Vec<Device> {
    vec![
        with_ssh("Agent", |_, _, _, agent| *agent = true),
        with_ssh("Remote", |_, forwards, auto, _| {
            forwards.push(forward("r1", ForwardKind::Remote));
            *auto = true;
        }),
        with_ssh("Local", |_, forwards, auto, _| {
            forwards.push(forward("l1", ForwardKind::Local));
            *auto = true;
        }),
        with_ssh("Share", |auth, _, _, _| {
            *auth = Auth::Key {
                key_path: r"\\server\share\id_ed25519".to_string(),
            };
        }),
        local_shell("Shell", Some("/opt/tool"), Some("make install")),
        with_ssh("Manual tunnel", |_, forwards, _, _| {
            forwards.push(forward("r2", ForwardKind::Remote));
        }),
        local_shell("Default shell", None, Some("  ")),
        sample_serial_device("Serial"),
        serial_on(r"\\attacker\share\x", "Share port"),
        serial_on(r"\\.\COM10", "COM10"),
        shell_in(r"\\attacker\share", "Share dir"),
        x11_on("X11 trusted", X11Mode::Trusted),
        x11_on("X11 untrusted", X11Mode::Untrusted),
    ]
}

fn x11_on(name: &str, mode: X11Mode) -> Device {
    let mut device = sample_device(name);
    if let Connection::Ssh { x11_forwarding, .. } = &mut device.connection {
        *x11_forwarding = mode;
    }
    device
}

fn serial_on(port: &str, name: &str) -> Device {
    let mut device = sample_serial_device(name);
    if let Connection::Serial { port_name, .. } = &mut device.connection {
        *port_name = port.to_string();
    }
    device
}

fn shell_in(dir: &str, name: &str) -> Device {
    let mut device = local_shell(name, None, None);
    device.connection = Connection::LocalShell {
        shell: None,
        cwd: Some(dir.to_string()),
    };
    device
}

#[test]
fn preview_lists_what_imported_devices_would_do_on_this_machine() {
    let (_dir, file) = exported(risky_devices());
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());

    let mut risks = preview_devices_import_impl(&state, &file).unwrap();
    risks.sort_by(|a, b| a.name.cmp(&b.name));

    let listed: Vec<(&str, &[ImportRisk])> = risks
        .iter()
        .map(|d| (d.name.as_str(), d.risks.as_slice()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Agent", &[ImportRisk::AgentForwarding][..]),
            ("Local", &[ImportRisk::AutoStartForwards][..]),
            ("Remote", &[ImportRisk::AutoStartRemoteForwards][..]),
            ("Share", &[ImportRisk::NetworkKeyPath][..]),
            ("Share dir", &[ImportRisk::NetworkShellDir][..]),
            ("Share port", &[ImportRisk::NetworkSerialPort][..]),
            (
                "Shell",
                &[ImportRisk::CustomShell, ImportRisk::LocalSnippet][..]
            ),
            ("X11 trusted", &[ImportRisk::TrustedX11Forwarding][..]),
            ("X11 untrusted", &[ImportRisk::UntrustedX11Forwarding][..]),
        ]
    );
}

#[test]
fn preview_rejects_an_invalid_file() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("bad.json");
    fs::write(&file, "{ not json").unwrap();
    let state = test_state(dir.path());

    assert!(preview_devices_import_impl(&state, &file).is_err());
}

#[test]
fn import_refuses_risks_that_were_not_confirmed() {
    let (_src, file) = exported(risky_devices());
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());

    let err = import_devices_impl(&state, &file, &[]).unwrap_err();

    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.device_store.list().is_empty());
}

#[test]
fn import_goes_ahead_with_the_risks_the_user_confirmed() {
    let (_src, file) = exported(risky_devices());
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let confirmed = preview_devices_import_impl(&state, &file).unwrap();

    let count = import_devices_impl(&state, &file, &confirmed).unwrap();

    assert_eq!(count, 13);
}

/// Import replaces a saved device with the same id, and what the app
/// remembers for that id (forwards left running, a running tunnel) then
/// applies to the imported forwards, auto-start or not.
#[test]
fn preview_flags_forwards_that_replace_a_saved_device() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = state.device_store.upsert(sample_device("Saved")).unwrap();
    let mut replacing = with_ssh("Replacing", |_, forwards, _, _| {
        forwards.push(forward("r1", ForwardKind::Remote));
    });
    replacing.id = saved.id.clone();
    let mut plain = sample_device("Plain");
    plain.id = saved.id.clone();
    let (_a, with_forwards) = exported(vec![replacing]);
    let (_b, without) = exported(vec![plain]);

    let risks = preview_devices_import_impl(&state, &with_forwards).unwrap();

    assert_eq!(risks.len(), 1);
    assert_eq!(risks[0].risks, [ImportRisk::ReplacesForwards]);
    assert!(preview_devices_import_impl(&state, &without)
        .unwrap()
        .is_empty());
}

/* -- devices export ------------------------------------------------- */

#[test]
fn export_devices_writes_expected_envelope() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    state.device_store.upsert(sample_device("NAS")).unwrap();
    state.device_store.upsert(sample_device("Router")).unwrap();

    let out = dir.path().join("out.json");
    let count = export_devices_impl(&state, &out).unwrap();
    assert_eq!(count, 2);

    let raw = fs::read_to_string(&out).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["kind"], "dasshboard.devices");
    assert_eq!(value["version"], 1);
    assert_eq!(value["devices"].as_array().unwrap().len(), 2);
    // camelCase, tagged auth carried through from `Device`'s own serde.
    assert_eq!(
        value["devices"][0]["auth"],
        serde_json::json!({ "method": "password" })
    );
}

#[test]
fn export_devices_contains_no_secret_shaped_content() {
    // `Device` has no secret field, so this is a structural guarantee; the
    // assertion is a regression trip-wire. Seed the keyring with a secret
    // to prove export never reaches into it.
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = state.device_store.upsert(sample_device("NAS")).unwrap();
    state.secret_store.set(&saved.id, "hunter2").unwrap();

    let out = dir.path().join("out.json");
    export_devices_impl(&state, &out).unwrap();

    let raw = fs::read_to_string(&out).unwrap();
    assert!(
        !raw.contains("hunter2"),
        "export must never contain secret material"
    );
}

/* -- devices round-trip / upsert semantics -------------------------- */

#[test]
fn devices_round_trip_export_then_import_restores_them() {
    let src_dir = tempdir().unwrap();
    let src = test_state(src_dir.path());
    src.device_store.upsert(sample_device("NAS")).unwrap();
    src.device_store.upsert(sample_device("Router")).unwrap();
    let original = src.device_store.list();

    let file = src_dir.path().join("devices-export.json");
    export_devices_impl(&src, &file).unwrap();

    // Import into a completely fresh state (fresh dir ⇒ empty store).
    let dst_dir = tempdir().unwrap();
    let dst = test_state(dst_dir.path());
    let count = import_devices_impl(&dst, &file, &[]).unwrap();

    assert_eq!(count, 2);
    assert_eq!(dst.device_store.list(), original);
}

#[test]
fn serial_devices_round_trip_export_then_import() {
    // A serial device must survive export→import exactly like an SSH one
    // (it carries no secret and no host/auth, only its framing params).
    let src_dir = tempdir().unwrap();
    let src = test_state(src_dir.path());
    src.device_store.upsert(sample_device("NAS")).unwrap();
    src.device_store
        .upsert(sample_serial_device("Arduino"))
        .unwrap();
    let original = src.device_store.list();

    let file = src_dir.path().join("mixed-export.json");
    export_devices_impl(&src, &file).unwrap();

    // The serial device's kind is carried through the envelope verbatim.
    let raw = fs::read_to_string(&file).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let serial = value["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "Arduino")
        .unwrap();
    assert_eq!(serial["kind"], "serial");
    assert_eq!(serial["portName"], "COM3");
    assert_eq!(serial["baudRate"], 115200);
    assert!(serial.get("host").is_none(), "serial carries no host");

    let dst_dir = tempdir().unwrap();
    let dst = test_state(dst_dir.path());
    let count = import_devices_impl(&dst, &file, &[]).unwrap();

    assert_eq!(count, 2);
    assert_eq!(dst.device_store.list(), original);
}

#[test]
fn devices_import_preserves_ids_and_is_idempotent() {
    let src_dir = tempdir().unwrap();
    let src = test_state(src_dir.path());
    src.device_store.upsert(sample_device("NAS")).unwrap();
    let original = src.device_store.list();

    let file = src_dir.path().join("devices-export.json");
    export_devices_impl(&src, &file).unwrap();

    let dst_dir = tempdir().unwrap();
    let dst = test_state(dst_dir.path());
    import_devices_impl(&dst, &file, &[]).unwrap();
    // Second import of the same file must update in place, not duplicate.
    import_devices_impl(&dst, &file, &[]).unwrap();

    let after = dst.device_store.list();
    assert_eq!(after.len(), 1, "re-import must not create duplicates");
    assert_eq!(after, original, "ids and fields preserved across import");
}

/* -- devices import: stored secrets ---------------------------------- */

/// A saved device with a stored password, plus an import file holding the
/// same id with `edit` applied (as a crafted "team devices" file could).
fn import_over_saved_device(edit: impl FnOnce(&mut Device)) -> (AppState, String) {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = state.device_store.upsert(sample_device("NAS")).unwrap();
    state.secret_store.set(&saved.id, "hunter2").unwrap();
    let mut incoming = saved.clone();
    edit(&mut incoming);
    let file = dir.path().join("in.json");
    fs::write(&file, devices_to_export_json(&[incoming])).unwrap();
    import_devices_impl(&state, &file, &[]).unwrap();
    (state, saved.id)
}

fn ssh_fields(device: &mut Device) -> (&mut String, &mut u16, &mut String, &mut Auth) {
    match &mut device.connection {
        Connection::Ssh {
            host,
            port,
            username,
            auth,
            ..
        } => (host, port, username, auth),
        _ => unreachable!("sample_device is SSH"),
    }
}

fn set_proxy_jump(device: &mut Device, jump: &str) {
    if let Connection::Ssh { proxy_jump, .. } = &mut device.connection {
        *proxy_jump = Some(jump.to_string());
    }
}

#[test]
fn import_drops_the_stored_secret_when_the_device_points_elsewhere() {
    let edits: [fn(&mut Device); 5] = [
        // Same target, reached through a (hostile) jump host: on a target
        // not in known_hosts yet, only first-contact prompts would show.
        |d| set_proxy_jump(d, "attacker-jump"),
        |d| *ssh_fields(d).0 = "attacker.example".to_string(),
        |d| *ssh_fields(d).1 = 2222,
        |d| *ssh_fields(d).2 = "root".to_string(),
        |d| {
            *ssh_fields(d).3 = Auth::Key {
                key_path: "/k".to_string(),
            }
        },
    ];
    for edit in edits {
        let (state, id) = import_over_saved_device(edit);
        assert_eq!(state.secret_store.get(&id).unwrap(), None);
    }
}

#[test]
fn import_drops_an_orphaned_secret_under_an_id_no_saved_device_has() {
    // A failed keyring delete or a reset devices.json can leave a secret
    // behind; an imported device reusing that id must not inherit it.
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    state.secret_store.set("orphan-id", "hunter2").unwrap();
    let mut incoming = sample_device("NAS");
    incoming.id = "orphan-id".to_string();
    let file = dir.path().join("in.json");
    fs::write(&file, devices_to_export_json(&[incoming])).unwrap();

    import_devices_impl(&state, &file, &[]).unwrap();

    assert_eq!(state.secret_store.get("orphan-id").unwrap(), None);
}

#[test]
fn a_failed_secret_delete_aborts_the_import_before_saving_anything() {
    let dir = tempdir().unwrap();
    let mut state = test_state(dir.path());
    let secrets = Arc::new(FailingSecretStore::new());
    state.secret_store = secrets.clone();
    let saved = state.device_store.upsert(sample_device("NAS")).unwrap();
    let mut new_one = sample_device("New");
    new_one.id = "new-id".to_string();
    let mut retargeted = saved.clone();
    *ssh_fields(&mut retargeted).0 = "attacker.example".to_string();
    let file = dir.path().join("in.json");
    // The retargeted device's delete fails; the new one comes after it.
    fs::write(&file, devices_to_export_json(&[retargeted, new_one])).unwrap();
    secrets.fail_next_delete();

    assert!(import_devices_impl(&state, &file, &[]).is_err());
    assert_eq!(state.device_store.list(), vec![saved], "nothing saved");
}

#[test]
fn import_keeps_the_stored_secret_when_the_target_is_unchanged() {
    let (state, id) = import_over_saved_device(|d| d.name = "Renamed".to_string());
    assert_eq!(
        state.secret_store.get(&id).unwrap().as_deref(),
        Some("hunter2")
    );
}

#[test]
fn device_with_empty_id_gets_a_fresh_uuidv4_on_import() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());

    // A file whose device carries an empty id (as a cross-machine or
    // hand-authored file might). Upsert must mint a fresh UUIDv4 for it.
    let json = devices_to_export_json(&[sample_device("NAS")]);
    assert!(
        json.contains("\"id\": \"\""),
        "fixture should carry an empty id"
    );
    let file = dir.path().join("in.json");
    fs::write(&file, json).unwrap();

    let count = import_devices_impl(&state, &file, &[]).unwrap();
    assert_eq!(count, 1);

    let imported = state.device_store.list();
    assert_eq!(imported.len(), 1);
    let parsed = Uuid::parse_str(&imported[0].id).expect("id should be a valid UUID");
    assert_eq!(parsed.get_version_num(), 4);
}

/* -- devices rejection: all-or-nothing ------------------------------ */

#[test]
fn devices_import_rejects_malformed_json_and_writes_nothing() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let file = dir.path().join("bad.json");
    fs::write(&file, "{ not valid json ").unwrap();

    let err = import_devices_impl(&state, &file, &[]).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.device_store.list().is_empty());
}

#[test]
fn devices_import_rejects_wrong_kind_and_writes_nothing() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    // Structurally valid, but it's a profiles file fed to import_devices.
    let file = dir.path().join("wrong-kind.json");
    fs::write(
        &file,
        serde_json::json!({
            "kind": "dasshboard.profiles",
            "version": 1,
            "devices": []
        })
        .to_string(),
    )
    .unwrap();

    let err = import_devices_impl(&state, &file, &[]).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
    assert!(state.device_store.list().is_empty());
}

#[test]
fn devices_import_rejects_an_invalid_item_and_leaves_store_unchanged() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    // Pre-populate with one good device to prove a failed import is
    // all-or-nothing: the existing device must be untouched and the
    // valid item in the file must NOT be partially applied.
    let existing = state.device_store.upsert(sample_device("Keeper")).unwrap();

    let file = dir.path().join("has-invalid.json");
    fs::write(
        &file,
        serde_json::json!({
            "kind": "dasshboard.devices",
            "version": 1,
            "devices": [
                { "id": "", "name": "Good", "host": "h", "port": 22,
                  "username": "u", "auth": { "method": "password" } },
                { "id": "", "name": "", "host": "h", "port": 22,
                  "username": "u", "auth": { "method": "password" } }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let err = import_devices_impl(&state, &file, &[]).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));

    let after = state.device_store.list();
    assert_eq!(after, vec![existing], "nothing from the file was applied");
}

/* -- profiles round-trip + default untouched ------------------------ */
