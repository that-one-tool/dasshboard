use super::*;
use russh::MethodSet;
use std::cell::RefCell;
use std::collections::VecDeque;

mod prompt_asker;

fn methods(kinds: &[MethodKind]) -> MethodSet {
    MethodSet::from(kinds)
}

fn rejected(kinds: &[MethodKind], partial_success: bool) -> AuthResult {
    AuthResult::Failure {
        remaining_methods: methods(kinds),
        partial_success,
    }
}

fn info(prompts: &[(&str, bool)]) -> KeyboardInteractiveAuthResponse {
    KeyboardInteractiveAuthResponse::InfoRequest {
        name: String::new(),
        instructions: String::new(),
        prompts: prompts
            .iter()
            .map(|(text, echo)| Prompt {
                prompt: text.to_string(),
                echo: *echo,
            })
            .collect(),
    }
}

fn kbd_failure(partial_success: bool) -> KeyboardInteractiveAuthResponse {
    KeyboardInteractiveAuthResponse::Failure {
        remaining_methods: methods(&[MethodKind::KeyboardInteractive]),
        partial_success,
    }
}

const KBD: MethodKind = MethodKind::KeyboardInteractive;

/// Replays the server's replies and records what the client sent.
#[derive(Default)]
struct ScriptedServer {
    replies: VecDeque<KeyboardInteractiveAuthResponse>,
    starts: usize,
    sent: Vec<Vec<String>>,
}

impl ScriptedServer {
    fn new(replies: Vec<KeyboardInteractiveAuthResponse>) -> Self {
        ScriptedServer {
            replies: replies.into(),
            ..Default::default()
        }
    }

    fn next(&mut self) -> Result<KeyboardInteractiveAuthResponse, AppError> {
        self.replies
            .pop_front()
            .ok_or_else(|| AppError::SshAuth("script exhausted".into()))
    }
}

impl KbdTransport for ScriptedServer {
    async fn start(
        &mut self,
        _username: &str,
    ) -> Result<KeyboardInteractiveAuthResponse, AppError> {
        self.starts += 1;
        self.next()
    }
    async fn respond(
        &mut self,
        answers: Vec<String>,
    ) -> Result<KeyboardInteractiveAuthResponse, AppError> {
        self.sent.push(answers);
        self.next()
    }
}

/// Answers every round with `answer` (or fails, if `None`), recording the
/// prompt texts it was shown.
struct ScriptedUser {
    answer: Option<&'static str>,
    asked: RefCell<Vec<Vec<String>>>,
    informed: RefCell<Vec<String>>,
}

impl ScriptedUser {
    fn answering(answer: &'static str) -> Self {
        ScriptedUser {
            answer: Some(answer),
            asked: RefCell::default(),
            informed: RefCell::default(),
        }
    }
    fn cancelling() -> Self {
        ScriptedUser {
            answer: None,
            asked: RefCell::default(),
            informed: RefCell::default(),
        }
    }
}

impl AnswerSource for ScriptedUser {
    async fn ask(&self, round: &AuthRound<'_>) -> Result<Zeroizing<Vec<String>>, AppError> {
        let texts = round.prompts.iter().map(|p| p.prompt.clone()).collect();
        self.asked.borrow_mut().push(texts);
        let answer = self
            .answer
            .ok_or_else(|| AppError::SshAuth("cancelled".into()))?;
        Ok(Zeroizing::new(vec![
            answer.to_string();
            round.prompts.len()
        ]))
    }
    fn inform(&self, round: &AuthRound<'_>) {
        self.informed
            .borrow_mut()
            .push(round.instructions.to_string());
    }
}

fn saved(password: &str) -> Option<Zeroizing<String>> {
    Some(Zeroizing::new(password.to_string()))
}

async fn finish(
    server: &mut ScriptedServer,
    first: AuthResult,
    tried: MethodKind,
    saved_password: Option<Zeroizing<String>>,
    user: &ScriptedUser,
) -> Result<(), AppError> {
    finish_authentication(server, "u", first, tried, saved_password, user).await
}

#[test]
fn keyboard_interactive_runs_only_when_the_server_needs_it() {
    use MethodKind::{Password, PublicKey};
    assert!(!needs_keyboard_interactive(&AuthResult::Success, Password));
    assert!(!needs_keyboard_interactive(
        &rejected(&[Password], false),
        Password
    ));
    // 2FA: the configured method was accepted, more is required.
    assert!(needs_keyboard_interactive(
        &rejected(&[KBD], true),
        PublicKey
    ));
    // A rejected saved password: PAM may take it through keyboard-interactive.
    assert!(needs_keyboard_interactive(
        &rejected(&[Password, KBD], false),
        Password
    ));
    // A plain wrong key still fails as it always did.
    assert!(!needs_keyboard_interactive(
        &rejected(&[PublicKey, KBD], false),
        PublicKey
    ));
    // A server that doesn't take keys at all.
    assert!(needs_keyboard_interactive(
        &rejected(&[KBD], false),
        PublicKey
    ));
}

#[tokio::test]
async fn a_successful_configured_method_asks_nothing_more() {
    let mut server = ScriptedServer::default();
    let user = ScriptedUser::answering("x");
    let result = finish(&mut server, AuthResult::Success, KBD, None, &user).await;
    assert!(result.is_ok());
    assert_eq!(server.starts, 0);
}

#[tokio::test]
async fn the_saved_password_answers_a_lone_hidden_first_question() {
    let mut server = ScriptedServer::new(vec![
        info(&[("Password: ", false)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("never");
    let first = rejected(&[KBD], false);
    let result = finish(&mut server, first, MethodKind::Password, saved("pw"), &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(server.sent, vec![vec!["pw".to_string()]]);
    assert!(user.asked.borrow().is_empty());
}

#[tokio::test]
async fn the_user_answers_what_follows_the_saved_password() {
    let mut server = ScriptedServer::new(vec![
        info(&[]),
        info(&[("Password: ", false)]),
        info(&[("Verification code: ", false)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("123456");
    let first = rejected(&[MethodKind::Password, KBD], false);
    let result = finish(&mut server, first, MethodKind::Password, saved("pw"), &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        server.sent,
        vec![vec![], vec!["pw".to_string()], vec!["123456".to_string()]]
    );
    assert_eq!(
        *user.asked.borrow(),
        vec![vec!["Verification code: ".to_string()]]
    );
}

#[tokio::test]
async fn after_a_partial_success_the_saved_password_is_never_sent() {
    let mut server = ScriptedServer::new(vec![
        info(&[("Verification code: ", false)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("123456");
    let first = rejected(&[KBD], true);
    let result = finish(&mut server, first, MethodKind::Password, saved("pw"), &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(server.sent, vec![vec!["123456".to_string()]]);
}

#[tokio::test]
async fn the_saved_password_is_never_sent_after_a_keyboard_interactive_partial_success() {
    let mut server = ScriptedServer::new(vec![
        kbd_failure(true),
        info(&[("Verification code: ", false)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("123456");
    let first = rejected(&[MethodKind::Password, KBD], false);
    let result = finish(&mut server, first, MethodKind::Password, saved("pw"), &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(server.sent, vec![vec!["123456".to_string()]]);
}

#[tokio::test]
async fn the_saved_password_never_answers_a_one_time_code_question() {
    let mut server = ScriptedServer::new(vec![
        info(&[("Verification code: ", false)]),
        info(&[("Password: ", false)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("123456");
    let first = rejected(&[KBD], false);
    let result = finish(&mut server, first, MethodKind::Password, saved("pw"), &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        server.sent,
        vec![vec!["123456".to_string()], vec!["pw".to_string()]]
    );
}

#[test]
fn only_a_question_worded_as_a_password_gets_the_saved_one() {
    for label in [
        "Password: ",
        "Password for root@nas: ",
        "Enter passphrase:",
        "Passwort: ",
        "Mot de passe : ",
        "Contraseña: ",
        "Senha: ",
        "パスワード: ",
        "密码：",
        "(current) UNIX password: ",
        "Password for root@shipping-db: ",
        "jasper@codeserver.lan's password: ",
        "Password for pinto@pine.lan: ",
    ] {
        assert!(is_password_label(label), "{label:?}");
    }
    for label in [
        "Verification code: ",
        "One-time password (OATH) for `root': ",
        "OTP password: ",
        "Passcode or option (1-3): ",
        "Token: ",
        "PIN: ",
        "Username: ",
        "SMS password: ",
        "Temporary password: ",
        "Dynamic password: ",
        "ワンタイムパスワード: ",
        "动态密码：",
        "一次性密码：",
        "Einmalpasswort: ",
        "Mot de passe à usage unique : ",
        "Contraseña de un solo uso: ",
        "Senha temporária: ",
        "New password: ",
        "Retype new password: ",
        "Confirm password: ",
        "Enter password again: ",
        "Neues Passwort: ",
        "Passwort wiederholen: ",
        "Nouveau mot de passe : ",
        "Confirmez le mot de passe : ",
        "Nueva contraseña: ",
        "Nova senha: ",
        "Nuova password: ",
        "新しいパスワード: ",
        "新密码：",
        "确认密码：",
    ] {
        assert!(!is_password_label(label), "{label:?}");
    }
}

#[tokio::test]
async fn a_round_with_too_many_questions_is_refused() {
    let labels = vec![("Q: ", true); MAX_FIELDS + 1];
    let mut server = ScriptedServer::new(vec![info(&labels)]);
    let user = ScriptedUser::answering("a");
    let result = finish(&mut server, rejected(&[KBD], true), KBD, None, &user).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))), "{result:?}");
    assert!(server.sent.is_empty());
    assert!(user.asked.borrow().is_empty());
}

fn info_text(instructions: &str) -> KeyboardInteractiveAuthResponse {
    KeyboardInteractiveAuthResponse::InfoRequest {
        name: String::new(),
        instructions: instructions.to_string(),
        prompts: Vec::new(),
    }
}

#[tokio::test]
async fn a_round_without_questions_shows_its_text_and_asks_nothing() {
    let mut server = ScriptedServer::new(vec![
        info_text("Approve the push on your phone"),
        info_text("  "),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("x");
    let result = finish(&mut server, rejected(&[KBD], true), KBD, None, &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(server.sent, vec![Vec::<String>::new(), Vec::new()]);
    assert_eq!(
        *user.informed.borrow(),
        vec!["Approve the push on your phone"]
    );
    assert!(user.asked.borrow().is_empty());
}

#[tokio::test]
async fn several_questions_at_once_go_to_the_user() {
    let mut server = ScriptedServer::new(vec![
        info(&[("Password: ", false), ("Code: ", true)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("a");
    let first = rejected(&[KBD], false);
    let result = finish(&mut server, first, MethodKind::Password, saved("pw"), &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(server.sent, vec![vec!["a".to_string(), "a".to_string()]]);
}

#[tokio::test]
async fn a_rejected_answer_fails_as_an_auth_error() {
    let mut server = ScriptedServer::new(vec![info(&[("Code: ", false)]), kbd_failure(false)]);
    let user = ScriptedUser::answering("000000");
    let first = rejected(&[KBD], true);
    let result = finish(&mut server, first, MethodKind::PublicKey, None, &user).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))), "{result:?}");
}

#[tokio::test]
async fn a_cancelled_question_ends_the_attempt() {
    let mut server = ScriptedServer::new(vec![info(&[("Code: ", false)])]);
    let user = ScriptedUser::cancelling();
    let first = rejected(&[KBD], true);
    let result = finish(&mut server, first, MethodKind::PublicKey, None, &user).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))), "{result:?}");
    assert!(server.sent.is_empty());
}

#[tokio::test]
async fn a_partial_keyboard_interactive_success_starts_another_phase() {
    let mut server = ScriptedServer::new(vec![
        info(&[("Code: ", false)]),
        kbd_failure(true),
        info(&[("Second code: ", false)]),
        KeyboardInteractiveAuthResponse::Success,
    ]);
    let user = ScriptedUser::answering("1");
    let first = rejected(&[KBD], true);
    let result = finish(&mut server, first, MethodKind::PublicKey, None, &user).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(server.starts, 2);
}

#[tokio::test]
async fn a_server_that_never_stops_asking_is_cut_off() {
    let endless = (0..MAX_ROUNDS + 1).map(|_| info(&[])).collect();
    let mut server = ScriptedServer::new(endless);
    let user = ScriptedUser::answering("x");
    let first = rejected(&[KBD], true);
    let result = finish(&mut server, first, MethodKind::PublicKey, None, &user).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))), "{result:?}");
    assert_eq!(server.sent.len(), MAX_ROUNDS);
}

/* --- the user-facing prompt --------------------------------------- */
