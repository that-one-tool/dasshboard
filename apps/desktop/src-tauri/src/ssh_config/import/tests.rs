use super::*;
use crate::ssh_config::test_support::*;
use tempfile::tempdir;

/* -- import impl (disk) --------------------------------------------- */

#[test]
fn import_creates_devices_and_reports_counts() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let cfg = "\
Host nas
    HostName 192.168.1.10
    User admin
    Port 2222

Host web
    HostName web.example
    User deploy
    IdentityFile ~/.ssh/id_ed25519
";
    let file = dir.path().join("config");
    fs::write(&file, cfg).unwrap();

    let summary = import_ssh_config_impl(&state, &file).unwrap();
    assert_eq!(summary.imported, 2);
    assert_eq!(summary.skipped, 0);

    let devices = state.device_store.list();
    assert_eq!(devices.len(), 2);
    let nas = devices.iter().find(|d| d.name == "nas").unwrap();
    match &nas.connection {
        Connection::Ssh {
            host,
            port,
            username,
            auth,
            ..
        } => {
            assert_eq!(host, "192.168.1.10");
            assert_eq!(*port, 2222);
            assert_eq!(username, "admin");
            assert_eq!(*auth, Auth::Password);
        }
        other => panic!("expected SSH, got {other:?}"),
    }
}

#[test]
fn import_is_idempotent_by_host_port_user() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let cfg = "Host nas\n  HostName 192.168.1.10\n  User admin\n";
    let file = dir.path().join("config");
    fs::write(&file, cfg).unwrap();

    let first = import_ssh_config_impl(&state, &file).unwrap();
    assert_eq!((first.imported, first.skipped), (1, 0));
    // Re-importing the same file must not duplicate the device.
    let second = import_ssh_config_impl(&state, &file).unwrap();
    assert_eq!((second.imported, second.skipped), (0, 1));
    assert_eq!(state.device_store.list().len(), 1);
}

#[test]
fn import_skips_duplicate_hosts_within_one_file() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    // Two aliases resolving to the same host:port:user — one device.
    let cfg = "\
Host a
    HostName same.example
    User me
Host b
    HostName same.example
    User me
";
    let file = dir.path().join("config");
    fs::write(&file, cfg).unwrap();

    let summary = import_ssh_config_impl(&state, &file).unwrap();
    assert_eq!((summary.imported, summary.skipped), (1, 1));
    assert_eq!(state.device_store.list().len(), 1);
}

#[test]
fn import_skips_a_host_with_no_resolvable_username() {
    // No `User` in the file and no login name available ⇒ the device fails
    // validation (empty username) and is skipped, not fatal. Driven through
    // `import_hosts` with `default_user = None` so the test needs no
    // process-env mutation.
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let hosts = parse_hosts("Host nouser\n  HostName h.example\n");
    let summary = import_hosts(&state, hosts, None, None).unwrap();
    assert_eq!((summary.imported, summary.skipped), (0, 1));
    assert!(state.device_store.list().is_empty());
}

#[test]
fn import_of_missing_file_is_an_io_error() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let err = import_ssh_config_impl(&state, &dir.path().join("nope")).unwrap_err();
    assert!(matches!(err, AppError::Io(_)));
}

fn endpoint_of(device: &Device) -> (String, u16, String, Auth) {
    match &device.connection {
        Connection::Ssh {
            host,
            port,
            username,
            auth,
            ..
        } => (host.clone(), *port, username.clone(), auth.clone()),
        other => panic!("expected SSH, got {other:?}"),
    }
}

fn import_text(state: &AppState, cfg: &str) -> SshImportSummary {
    import_hosts(state, parse_hosts(cfg), Some("me"), None).unwrap()
}

#[test]
fn import_links_a_jump_through_a_host_defined_later_in_the_file() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "\
Host app
    HostName 10.0.0.5
    ProxyJump bastion
Host bastion
    HostName b.example
",
    );
    assert_eq!((summary.imported, summary.skipped), (2, 0));
    let bastion = named(&state, "bastion");
    assert_eq!(
        named(&state, "app").proxy_jump_id(),
        Some(bastion.id.as_str())
    );
    assert_eq!(bastion.proxy_jump_id(), None);
}

#[test]
fn import_links_a_jump_to_an_already_saved_device_by_name() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = state
        .device_store
        .upsert(ssh_device(
            "",
            "My Bastion",
            ssh_conn("b.example", 22, "root", Auth::Password, None, false),
        ))
        .unwrap();
    let summary = import_text(
        &state,
        "Host app\n  HostName 10.0.0.5\n  ProxyJump My-Bastion\n",
    );
    assert_eq!((summary.imported, summary.skipped), (1, 0));
    assert_eq!(
        named(&state, "app").proxy_jump_id(),
        Some(saved.id.as_str())
    );
}

#[test]
fn import_links_a_jump_through_a_host_skipped_as_a_duplicate_to_the_saved_one() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = state
        .device_store
        .upsert(ssh_device(
            "",
            "old-name",
            ssh_conn("b.example", 22, "me", Auth::Password, None, false),
        ))
        .unwrap();
    let summary = import_text(
        &state,
        "Host bastion\n  HostName b.example\nHost app\n  HostName 10.0.0.5\n  ProxyJump bastion\n",
    );
    assert_eq!((summary.imported, summary.skipped), (1, 1));
    assert_eq!(
        named(&state, "app").proxy_jump_id(),
        Some(saved.id.as_str())
    );
}

#[test]
fn import_creates_a_password_device_for_a_literal_jump_host() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "Host app\n  HostName 10.0.0.5\n  ProxyJump ops@jump.example:2200\n",
    );
    assert_eq!((summary.imported, summary.skipped), (2, 0));
    let jump = named(&state, "jump.example");
    assert_eq!(
        endpoint_of(&jump),
        (
            "jump.example".to_string(),
            2200,
            "ops".to_string(),
            Auth::Password
        )
    );
    assert_eq!(named(&state, "app").proxy_jump_id(), Some(jump.id.as_str()));
}

#[test]
fn import_reuses_a_saved_device_matching_a_literal_jump_host() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = state
        .device_store
        .upsert(ssh_device(
            "",
            "jumpbox",
            ssh_conn("jump.example", 22, "me", Auth::Password, None, false),
        ))
        .unwrap();
    let summary = import_text(
        &state,
        "Host app\n  HostName 10.0.0.5\n  ProxyJump jump.example\n",
    );
    assert_eq!((summary.imported, summary.skipped), (1, 0));
    assert_eq!(state.device_store.list().len(), 2);
    assert_eq!(
        named(&state, "app").proxy_jump_id(),
        Some(saved.id.as_str())
    );
}

#[test]
fn import_applies_jump_user_and_port_over_the_aliased_host() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "\
Host bastion
    HostName b.example
    User root
Host app
    HostName 10.0.0.5
    ProxyJump admin@bastion:2200
",
    );
    assert_eq!((summary.imported, summary.skipped), (3, 0));
    let app = named(&state, "app");
    let jump = state
        .device_store
        .list()
        .into_iter()
        .find(|d| Some(d.id.as_str()) == app.proxy_jump_id())
        .expect("the jump device");
    assert_eq!(
        endpoint_of(&jump),
        (
            "b.example".to_string(),
            2200,
            "admin".to_string(),
            Auth::Password
        )
    );
}

fn jump_device_of(state: &AppState, name: &str) -> Device {
    let host = named(state, name);
    state
        .device_store
        .list()
        .into_iter()
        .find(|d| Some(d.id.as_str()) == host.proxy_jump_id())
        .expect("the jump device")
}

#[test]
fn import_matches_jump_aliases_case_insensitively() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "Host bastion\n  HostName b.example\nHost app\n  HostName 10.0.0.5\n  ProxyJump Bastion\n",
    );
    assert_eq!((summary.imported, summary.skipped), (2, 0));
    assert_eq!(jump_device_of(&state, "app").name, "bastion");
}

#[test]
fn import_resolves_any_alias_of_a_multi_alias_host() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "Host bastion bastion.corp\n  HostName b.example\nHost app\n  HostName 10.0.0.5\n  ProxyJump bastion.corp\n",
    );
    assert_eq!((summary.imported, summary.skipped), (2, 0));
    assert_eq!(jump_device_of(&state, "app").name, "bastion");
}

#[test]
fn import_resolves_a_jump_through_the_alias_of_a_skipped_host() {
    // No login name: `bastion` has no user and is skipped, but `ops@bastion`
    // still means its HostName, not the DNS name "bastion".
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let cfg = "\
Host bastion
    HostName b.example
Host app
    HostName 10.0.0.5
    User me
    ProxyJump ops@bastion
";
    let summary = import_hosts(&state, parse_hosts(cfg), None, None).unwrap();
    assert_eq!((summary.imported, summary.skipped), (2, 1));
    let (host, port, user, _) = endpoint_of(&jump_device_of(&state, "app"));
    assert_eq!(
        (host.as_str(), port, user.as_str()),
        ("b.example", 22, "ops")
    );
}

#[test]
fn import_keeps_the_aliased_hosts_key_file_on_a_user_override() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let cfg = "\
Host bastion
    HostName b.example
    IdentityFile ~/.ssh/id_bastion
Host app
    HostName 10.0.0.5
    ProxyJump admin@bastion
";
    let summary = import_hosts(&state, parse_hosts(cfg), Some("me"), Some("/home/j")).unwrap();
    assert_eq!((summary.imported, summary.skipped), (3, 0));
    assert_eq!(
        endpoint_of(&jump_device_of(&state, "app")),
        (
            "b.example".to_string(),
            22,
            "admin".to_string(),
            Auth::Key {
                key_path: "/home/j/.ssh/id_bastion".to_string()
            }
        )
    );
}

#[test]
fn import_saves_a_created_jump_host_before_the_host_using_it() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    import_text(
        &state,
        "Host app\n  HostName 10.0.0.5\n  ProxyJump jump.example\n",
    );
    let names: Vec<String> = state
        .device_store
        .list()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["jump.example", "app"]);
}

#[test]
fn import_skips_a_host_whose_jump_is_set_by_a_match_block() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(&state, "Host db.corp\nMatch host *.corp\n  ProxyJump b\n");
    assert_eq!((summary.imported, summary.skipped), (0, 1));
}

#[test]
fn import_skips_a_host_with_a_jump_chain() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "Host app\n  HostName 10.0.0.5\n  ProxyJump a.example,b.example\n",
    );
    assert_eq!((summary.imported, summary.skipped), (0, 1));
    assert!(state.device_store.list().is_empty());
}

#[test]
fn import_skips_a_host_whose_jump_host_itself_jumps() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(
        &state,
        "\
Host outer
    HostName o.example
Host inner
    HostName i.example
    ProxyJump outer
Host app
    HostName 10.0.0.5
    ProxyJump inner
",
    );
    assert_eq!((summary.imported, summary.skipped), (2, 1));
    assert!(state.device_store.list().iter().all(|d| d.name != "app"));
}

#[test]
fn import_skips_a_host_that_jumps_through_itself() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let summary = import_text(&state, "Host app\n  HostName 10.0.0.5\n  ProxyJump app\n");
    assert_eq!((summary.imported, summary.skipped), (0, 1));
}

#[test]
fn import_skips_a_host_whose_jump_has_no_resolvable_username() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let hosts = parse_hosts("Host app\n  HostName 10.0.0.5\n  User me\n  ProxyJump jump.example\n");
    let summary = import_hosts(&state, hosts, None, None).unwrap();
    assert_eq!((summary.imported, summary.skipped), (0, 1));
    assert!(state.device_store.list().is_empty());
}

#[test]
fn import_maps_forward_agent() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    import_text(
        &state,
        "Host a\n  HostName a.example\n  ForwardAgent yes\nHost b\n  HostName b.example\n",
    );
    assert!(named(&state, "a").forward_agent_enabled());
    assert!(!named(&state, "b").forward_agent_enabled());
}
