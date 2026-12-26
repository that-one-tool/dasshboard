use crate::support::{
    await_settled, connector, connector_with, new_session, new_sink, pw_params, recv_timeout,
    seed_trusted, server_config, spawn_server, KbdScenario, SinkChannels, TestServer,
    CODE_QUESTION, TEST_CODE, TEST_PASSWORD, TEST_USER,
};
use dasshboard_lib::error::AppError;
use dasshboard_lib::session::spawn_shell;
use dasshboard_lib::session_registry::SessionRegistry;
use dasshboard_lib::session_sink::SessionStatus;
use dasshboard_lib::ssh::connector::{ConnectTimeouts, SshConnector};
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/* ------------------------------------------------------------------------- *
 * Keyboard-interactive authentication
 * ------------------------------------------------------------------------- */

async fn spawn_kbd_server(scenario: KbdScenario) -> u16 {
    let server = TestServer {
        kbd: Some(scenario),
        ..TestServer::new(TEST_PASSWORD)
    };
    spawn_server(server, server_config(Duration::from_secs(30))).await
}

/// A trusted kbd server, its registry, and a password session started on it.
async fn start_kbd_session(
    dir: &std::path::Path,
    scenario: KbdScenario,
) -> (Arc<SessionRegistry>, Arc<SshConnector>, SinkChannels) {
    let port = spawn_kbd_server(scenario).await;
    seed_trusted(dir, port);
    let ssh = connector_with(dir, Duration::from_secs(10));
    let registry = Arc::new(SessionRegistry::new());
    let (sink, prompter, chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("k1", sink),
        pw_params(port),
        prompter,
    );
    (registry, ssh, chans)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_saved_password_answers_a_keyboard_interactive_password_question() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, _ssh, mut chans) =
        start_kbd_session(dir.path(), KbdScenario::PasswordThroughKbd).await;

    let (status, message) = await_settled(&mut chans.status_rx).await;

    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    assert!(
        chans.prompts.auth_rx.try_recv().is_err(),
        "the user was asked nothing"
    );
    registry.disconnect("k1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_auth_prompt_waits_in_the_queue_until_it_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_kbd_server(KbdScenario::PasswordThenCode).await;
    seed_trusted(dir.path(), port);
    let ssh = connector_with(dir.path(), Duration::from_millis(300));
    let registry = Arc::new(SessionRegistry::new());
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("k1", sink),
        pw_params(port),
        prompter,
    );
    let prompt = recv_timeout(&mut chans.prompts.auth_rx, Duration::from_secs(10))
        .await
        .expect("an auth_prompt");

    // Queued behind another prompt for longer than the answer time.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(ssh.prompts().mark_auth_shown(&prompt.prompt_id));
    let answers = Some(Zeroizing::new(vec![TEST_CODE.to_string()]));
    assert!(ssh.prompts().respond_auth(&prompt.prompt_id, answers));

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    registry.disconnect("k1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_factor_is_asked_of_the_user_and_answered() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, ssh, mut chans) =
        start_kbd_session(dir.path(), KbdScenario::PasswordThenCode).await;

    let prompt = recv_timeout(&mut chans.prompts.auth_rx, Duration::from_secs(10))
        .await
        .expect("an auth_prompt");
    assert_eq!(prompt.username, TEST_USER);
    assert_eq!(prompt.fields.len(), 1);
    assert_eq!(prompt.fields[0].label, CODE_QUESTION);
    assert!(!prompt.fields[0].echo);
    let answers = Some(Zeroizing::new(vec![TEST_CODE.to_string()]));
    assert!(ssh.prompts().respond_auth(&prompt.prompt_id, answers));

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    registry.disconnect("k1");
}

/// Answer the session's one auth prompt with `answers`, then return the
/// error code the session ended on.
async fn auth_error_after_answering(answers: Option<Vec<String>>) -> &'static str {
    let dir = tempfile::tempdir().unwrap();
    let (_registry, ssh, mut chans) =
        start_kbd_session(dir.path(), KbdScenario::PasswordThenCode).await;
    let prompt = recv_timeout(&mut chans.prompts.auth_rx, Duration::from_secs(10))
        .await
        .expect("an auth_prompt");

    ssh.prompts()
        .respond_auth(&prompt.prompt_id, answers.map(Zeroizing::new));

    let (status, _) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Error);
    recv_timeout(&mut chans.error_code_rx, Duration::from_secs(5))
        .await
        .expect("an error code")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_second_factor_fails_as_an_auth_error() {
    let code = auth_error_after_answering(Some(vec!["000000".to_string()])).await;
    assert_eq!(code, AppError::SshAuth(String::new()).code());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_second_factor_fails_as_an_auth_error() {
    let code = auth_error_after_answering(None).await;
    assert_eq!(code, AppError::SshAuth(String::new()).code());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn time_spent_answering_prompts_does_not_count_toward_the_connect_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_kbd_server(KbdScenario::PasswordThenCode).await;
    let quick = Duration::from_millis(200);
    // Overall budget: 200 ms + 1 s + 200 ms; the two answers below take 1.6 s.
    let ssh = connector(
        dir.path(),
        ConnectTimeouts {
            connect: quick,
            prompt: Duration::from_secs(1),
            handshake: quick,
        },
    );
    let registry = Arc::new(SessionRegistry::new());
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("k1", sink),
        pw_params(port),
        prompter,
    );
    let slow_user = Duration::from_millis(800);

    let host_key = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(5))
        .await
        .expect("a host_key_prompt");
    tokio::time::sleep(slow_user).await;
    ssh.prompts().respond_host_key(&host_key.prompt_id, true);
    let code = recv_timeout(&mut chans.prompts.auth_rx, Duration::from_secs(5))
        .await
        .expect("an auth_prompt");
    tokio::time::sleep(slow_user).await;
    ssh.prompts().respond_auth(
        &code.prompt_id,
        Some(Zeroizing::new(vec![TEST_CODE.to_string()])),
    );

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    registry.disconnect("k1");
}
