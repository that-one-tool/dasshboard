use crate::support::{
    await_settled, connector_with, local_target, new_prompter, new_session, new_sink,
    password_creds, pw_params, recv_timeout, server_fingerprint, spawn_test_server, TEST_PASSWORD,
};
use dasshboard_lib::error::AppError;
use dasshboard_lib::known_hosts::{KnownHost, KnownHostsStore};
use dasshboard_lib::session::{spawn_shell, test_connection};
use dasshboard_lib::session_registry::SessionRegistry;
use dasshboard_lib::session_sink::SessionStatus;
use std::sync::Arc;
use std::time::Duration;

/* ------------------------------------------------------------------------- *
 * Host-key TOFU: accept / reject / mismatch / timeout
 * ------------------------------------------------------------------------- */

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_key_accept_persists_tofu() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let registry = Arc::new(SessionRegistry::new());
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    // First contact ⇒ prompt with changed:false.
    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");
    assert!(!prompt.changed, "first contact must be changed:false");
    assert!(!prompt.trust_reset);
    assert_eq!(prompt.fingerprint, server_fingerprint());

    ssh.prompts().respond_host_key(&prompt.prompt_id, true);

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    // The trust decision must be persisted (TOFU): a fresh store sees it.
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(
        reloaded.get("127.0.0.1", port).map(|h| h.fingerprint),
        Some(server_fingerprint())
    );

    registry.disconnect("s1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_key_reject_fails_with_host_key_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let registry = Arc::new(SessionRegistry::new());
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");
    ssh.prompts().respond_host_key(&prompt.prompt_id, false);

    let (status, _message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Error);
    // The code lets the frontend skip auto-reconnect (no re-prompting).
    assert_eq!(chans.error_code_rx.try_recv(), Ok("HostKeyRejected"));
    // Nothing must have been persisted on a rejected key.
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get("127.0.0.1", port).is_none());
    // Session cleaned up.
    for _ in 0..50 {
        if registry.session_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(registry.session_count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changed_host_key_prompts_with_changed_true_and_overwrites_on_accept() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;

    // Seed a DIFFERENT fingerprint for this host:port ON DISK before the manager
    // loads its store ⇒ the connect sees a mismatch.
    {
        let store = KnownHostsStore::load(dir.path().to_path_buf());
        store
            .trust(
                "127.0.0.1",
                port,
                KnownHost {
                    key_type: "ssh-ed25519".to_string(),
                    fingerprint: "SHA256:this-is-a-different-key".to_string(),
                },
            )
            .unwrap();
    }
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let registry = Arc::new(SessionRegistry::new());

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");
    assert!(prompt.changed, "a mismatch must be changed:true");

    ssh.prompts().respond_host_key(&prompt.prompt_id, true);

    let (status, _message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected);

    // Accepting overwrites the stored fingerprint with the real one.
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(
        reloaded.get("127.0.0.1", port).map(|h| h.fingerprint),
        Some(server_fingerprint())
    );

    registry.disconnect("s1");
}

/// After a damaged trust file was reset, a host with no record may be one
/// trusted before: the prompt says so instead of reading as a first contact.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_unknown_after_a_trust_reset_prompts_with_trust_reset() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("known_hosts.json"), "{ damaged").unwrap();
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let registry = Arc::new(SessionRegistry::new());
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");
    assert!(prompt.trust_reset);
    assert!(!prompt.changed);
    ssh.prompts().respond_host_key(&prompt.prompt_id, false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_key_prompt_timeout_rejects() {
    let dir = tempfile::tempdir().unwrap();
    // Inject a very short prompt timeout so we don't wait 60s.
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_millis(200));
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    // A prompt is emitted, but we deliberately never respond.
    let _prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");

    let (status, _message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(
        status,
        SessionStatus::Error,
        "an unanswered prompt must time out and reject"
    );
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get("127.0.0.1", port).is_none());
}

/// The live-session host-key tests above can only
/// assert the coarse `SessionStatus::Error`, since a live session surfaces a
/// free-text `session_status` message rather than a structured `AppError`. This
/// drives the SAME host-key rejection path through `test_connection`, which
/// returns the `AppError` directly, and asserts the
/// `HostKeyRejected` variant specifically — so a wrong-variant regression in
/// `map_connect_err` (e.g. `UnknownKey ⇒ SshConnect`) fails this test.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_connection_host_key_reject_is_host_key_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (prompter, mut prompts) = new_prompter();

    // `test_connection` blocks on the host-key prompt, so drive it on a task and
    // reject the prompt from here.
    let connector = Arc::clone(&ssh);
    let handle = tokio::spawn(async move {
        let target = local_target(port, password_creds(), None);
        test_connection(&connector, target, prompter).await
    });

    let prompt = recv_timeout(&mut prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");
    ssh.prompts().respond_host_key(&prompt.prompt_id, false);

    let result = handle.await.expect("test_connection task joins");
    assert!(
        matches!(result, Err(AppError::HostKeyRejected(_))),
        "a rejected host key must surface as HostKeyRejected, got {result:?}"
    );
    // Nothing persisted on a rejected key.
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get("127.0.0.1", port).is_none());
}

/// Regression: disconnect while a host-key prompt is still pending —
/// the most deadlock-prone path. With a long (60 s) prompt timeout so a hang
/// would be unmistakable, we spawn a session, wait for the prompt, then
/// `disconnect()` WITHOUT ever responding. The biased `select!` in `run_session`
/// must abort the handshake promptly (dropping the `establish` future, whose
/// `PromptGuard` cleans the registry) and the task must remove its own map
/// entry — i.e. the session settles well under the prompt timeout and
/// `session_count()` returns to 0.
/// A prompt the backend stops waiting on (session torn down, timeout) must be
/// announced as closed, so the frontend dialog can drop it instead of offering
/// a Trust button that no longer does anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_abandoned_host_key_prompt_is_announced_closed() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");

    registry.disconnect("s1");

    let closed = recv_timeout(&mut chans.prompts.closed_rx, Duration::from_secs(5))
        .await
        .expect("a prompt-closed notice");
    assert_eq!(closed, prompt.prompt_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_while_host_key_prompt_pending_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let port = spawn_test_server(TEST_PASSWORD).await;

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    // Wait for the prompt, then disconnect without answering it.
    let _prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");
    registry.disconnect("s1");

    // The session must settle PROMPTLY — well under the 60 s prompt timeout. If
    // the mid-prompt disconnect path were broken, this would hang for ~60 s and
    // trip the 5 s cap (rather than passing by coincidence of a short timeout).
    let settled = tokio::time::timeout(Duration::from_secs(5), await_settled(&mut chans.status_rx))
        .await
        .expect(
            "session must settle promptly after a mid-prompt disconnect, not hang on the prompt",
        );
    assert_eq!(
        settled.0,
        SessionStatus::Disconnected,
        "a mid-prompt disconnect is a clean disconnect"
    );

    // The RAII PromptGuard + single-owner cleanup free the map entry.
    for _ in 0..50 {
        if registry.session_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        registry.session_count(),
        0,
        "disconnect mid-prompt must clean up the session"
    );
    // Nothing persisted (the key was never accepted).
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get("127.0.0.1", port).is_none());
}
