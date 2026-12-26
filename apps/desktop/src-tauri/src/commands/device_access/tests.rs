use super::*;
use crate::commands::devices::save_device_impl;
use crate::commands::test_support::*;
use tempfile::tempdir;

#[tokio::test]
async fn resolve_credentials_password_uses_stored_secret() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = save_device_impl(&state, sample_device(), Some("hunter2".to_string())).unwrap();

    match &resolve_credentials(&state, &saved).await.unwrap() {
        AuthCredentials::Password(pw) => assert_eq!(pw, "hunter2"),
        other => panic!("expected password credentials, got {other:?}"),
    }
}

#[tokio::test]
async fn resolve_credentials_password_missing_secret_is_ssh_auth() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    // Saved with no secret ⇒ nothing in the keyring for a password device.
    let saved = save_device_impl(&state, sample_device(), None).unwrap();

    let err = resolve_credentials(&state, &saved).await.unwrap_err();
    assert!(
        matches!(err, AppError::SshAuth(_)),
        "a password device with no stored secret must fail with SshAuth"
    );
    // The error text must not leak anything secret-shaped (there is none here,
    // but assert it points the user at the editor).
    if let AppError::SshAuth(msg) = err {
        assert!(msg.to_lowercase().contains("device editor"));
    }
}

#[tokio::test]
async fn a_jump_host_with_no_stored_password_is_named_in_the_error() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let bastion = Device {
        name: "bastion".to_string(),
        ..sample_device()
    };
    let bastion = save_device_impl(&state, bastion, None).unwrap();
    let mut target = sample_device();
    if let Connection::Ssh { proxy_jump, .. } = &mut target.connection {
        *proxy_jump = Some(bastion.id.clone());
    }
    let target = save_device_impl(&state, target, Some("hunter2".to_string())).unwrap();

    let Err(AppError::SshAuth(message)) = resolve_jump_hop(&state, &target).await else {
        panic!("a jump host with no stored password must fail with SshAuth");
    };
    assert!(
        message.starts_with("jump host \"bastion\": "),
        "the error must name the jump host, got: {message}"
    );
}

#[tokio::test]
async fn resolve_credentials_key_without_passphrase_is_unencrypted() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let mut device = sample_device();
    set_ssh_auth(
        &mut device,
        Auth::Key {
            key_path: "C:/keys/id_ed25519".to_string(),
        },
    );
    // No secret ⇒ unencrypted key, NOT an error.
    let saved = save_device_impl(&state, device, None).unwrap();

    match &resolve_credentials(&state, &saved).await.unwrap() {
        AuthCredentials::Key { path, passphrase } => {
            assert_eq!(path, "C:/keys/id_ed25519");
            assert_eq!(passphrase.as_deref(), None);
        }
        other => panic!("expected key credentials, got {other:?}"),
    }
}

fn key_path_of(key_path: &str) -> String {
    let auth = Auth::Key {
        key_path: key_path.to_string(),
    };
    match &credentials_from(&auth, None).unwrap() {
        AuthCredentials::Key { path, .. } => path.clone(),
        other => panic!("expected key credentials, got {other:?}"),
    }
}

#[test]
fn key_path_is_trimmed() {
    assert_eq!(key_path_of("  /keys/id_ed25519 \t"), "/keys/id_ed25519");
}

#[test]
fn key_path_expands_a_leading_tilde_to_the_home_dir() {
    let home = crate::ssh_config::home_dir().expect("tests run with a home dir");
    let path = key_path_of("~/.ssh/id_ed25519");
    assert!(
        path.starts_with(&home),
        "{path:?} should start with {home:?}"
    );
    assert!(path.ends_with("id_ed25519"));
}

#[tokio::test]
async fn resolve_credentials_key_with_passphrase_carries_it() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let mut device = sample_device();
    set_ssh_auth(
        &mut device,
        Auth::Key {
            key_path: "C:/keys/id_ed25519".to_string(),
        },
    );
    let saved = save_device_impl(&state, device, Some("phrase".to_string())).unwrap();

    match &resolve_credentials(&state, &saved).await.unwrap() {
        AuthCredentials::Key { passphrase, .. } => {
            assert_eq!(passphrase.as_deref(), Some("phrase"));
        }
        other => panic!("expected key credentials, got {other:?}"),
    }
}

#[tokio::test]
async fn resolve_credentials_agent_carries_fingerprint_and_ignores_secret() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let mut device = sample_device();
    set_ssh_auth(
        &mut device,
        Auth::Agent {
            fingerprint: "SHA256:abc".to_string(),
        },
    );
    // Even if a stale secret were somehow stored, agent auth ignores it.
    let saved = save_device_impl(&state, device, Some("ignored".to_string())).unwrap();

    match &resolve_credentials(&state, &saved).await.unwrap() {
        AuthCredentials::Agent { fingerprint } => assert_eq!(fingerprint, "SHA256:abc"),
        other => panic!("expected agent credentials, got {other:?}"),
    }
}

fn password_of(creds: &AuthCredentials) -> Option<&str> {
    match creds {
        AuthCredentials::Password(pw) => Some(pw),
        _ => None,
    }
}

#[tokio::test]
async fn test_credentials_prefer_the_typed_secret() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = save_device_impl(&state, sample_device(), Some("old".to_string())).unwrap();

    let creds = resolve_test_credentials(&state, &saved, Some("new".to_string()))
        .await
        .unwrap();
    assert_eq!(password_of(&creds), Some("new"));
}

#[tokio::test]
async fn test_credentials_fall_back_to_the_stored_secret() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = save_device_impl(&state, sample_device(), Some("old".to_string())).unwrap();
    let mut edited = saved.clone();
    if let Connection::Ssh { username, .. } = &mut edited.connection {
        *username = "root".to_string();
    }

    let creds = resolve_test_credentials(&state, &edited, None)
        .await
        .unwrap();
    assert_eq!(password_of(&creds), Some("old"));
}

#[tokio::test]
async fn test_credentials_skip_a_stored_secret_of_another_auth_method() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let saved = save_device_impl(&state, sample_device(), Some("old".to_string())).unwrap();
    let mut edited = saved.clone();
    set_ssh_auth(
        &mut edited,
        Auth::Key {
            key_path: "/keys/id_ed25519".to_string(),
        },
    );

    match &resolve_test_credentials(&state, &edited, None)
        .await
        .unwrap()
    {
        AuthCredentials::Key { passphrase, .. } => assert_eq!(passphrase.as_deref(), None),
        other => panic!("expected key credentials, got {other:?}"),
    }
}

#[tokio::test]
async fn test_credentials_of_an_unsaved_device_use_only_the_typed_secret() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());

    let typed = resolve_test_credentials(&state, &sample_device(), Some("pw".to_string()))
        .await
        .unwrap();
    assert_eq!(password_of(&typed), Some("pw"));
    let Err(AppError::SshAuth(message)) =
        resolve_test_credentials(&state, &sample_device(), None).await
    else {
        panic!("a password test with no password must fail with SshAuth");
    };
    assert!(
        !message.contains("device editor"),
        "the user is already in the editor, got: {message}"
    );
}

#[tokio::test]
async fn a_test_target_uses_the_typed_secret_and_no_keepalive() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());

    let target = test_target_of(&state, &sample_device(), Some("pw".to_string()))
        .await
        .unwrap();

    assert_eq!((target.host.as_str(), target.port), ("192.168.1.10", 22));
    assert_eq!(target.username, "admin");
    assert_eq!(password_of(&target.creds), Some("pw"));
    assert!(target.jump.is_none());
    assert_eq!(target.keepalive.interval, None);
}

fn local_shell_device() -> Device {
    Device {
        connection: Connection::LocalShell {
            shell: None,
            cwd: None,
        },
        ..sample_device()
    }
}

#[tokio::test]
async fn a_serial_or_local_shell_device_has_no_ssh_target() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    for device in [sample_serial_device(), local_shell_device()] {
        let result = ssh_target_of(&state, &device).await;
        assert!(matches!(result, Err(AppError::Validation(_))));
    }
}

fn save_keepalive(state: &AppState, interval_secs: u32, count_max: u32) {
    let mut settings = state.settings_store.get();
    settings.keepalive.interval_secs = interval_secs;
    settings.keepalive.count_max = count_max;
    state.settings_store.save(settings).unwrap();
}

#[tokio::test]
async fn the_ssh_target_carries_endpoint_credentials_jump_hop_and_keepalive() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    save_keepalive(&state, 15, 5);
    let bastion = Device {
        name: "bastion".to_string(),
        ..sample_device()
    };
    let bastion = save_device_impl(&state, bastion, Some("jump-pw".to_string())).unwrap();
    let mut device = sample_device();
    if let Connection::Ssh { proxy_jump, .. } = &mut device.connection {
        *proxy_jump = Some(bastion.id.clone());
    }
    let device = save_device_impl(&state, device, Some("hunter2".to_string())).unwrap();

    let target = ssh_target_of(&state, &device).await.unwrap();

    assert_eq!(
        (target.host.as_str(), target.port, target.username.as_str()),
        ("192.168.1.10", 22, "admin")
    );
    assert_eq!(password_of(&target.creds), Some("hunter2"));
    let jump = target.jump.expect("the jump hop");
    assert_eq!(password_of(&jump.creds), Some("jump-pw"));
    assert_eq!(
        target.keepalive.interval,
        Some(std::time::Duration::from_secs(15))
    );
    assert_eq!(target.keepalive.max, 5);
}

#[test]
fn find_device_unknown_id_is_not_found() {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    let err = find_device(&state, "nope").unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)));
}
