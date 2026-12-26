//! Keyboard-interactive authentication (RFC 4256): what a server asks beyond
//! the configured method — a 2FA code, a PAM conversation.

use std::sync::Arc;
use std::time::Duration;

use russh::client::{AuthResult, KeyboardInteractiveAuthResponse, Prompt};
use russh::{MethodKind, MethodSet};
use tokio::sync::oneshot::{self, error::RecvError};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::deadline::ConnectDeadline;
use super::prompts::{
    AuthAnswers, AuthPromptField, AuthPromptPayload, ConnectPrompter, PromptClosedNotice,
    PromptRegistry,
};
use crate::error::AppError;

/// Questions answered in one keyboard-interactive exchange before giving up:
/// a server can't keep a connection asking forever.
const MAX_ROUNDS: usize = 8;
/// Keyboard-interactive exchanges in a row (a server may want two factors
/// through it, each a partial success).
const MAX_PHASES: usize = 3;
/// Questions in one round beyond which a server is refused (a hostile one
/// could otherwise flood the dialog with inputs).
const MAX_FIELDS: usize = 16;
/// Server-written texts are clipped to this many characters for display.
const MAX_TEXT_CHARS: usize = 1024;
/// Longest wait for the dialog to show a prompt queued behind others (it
/// shows one at a time): a prompt the user never sees must end too.
pub(super) const AUTH_PROMPT_QUEUE_TIMEOUT: Duration = Duration::from_secs(300);

/// One keyboard-interactive round, as the server worded it.
pub(super) struct AuthRound<'a> {
    pub(super) name: &'a str,
    pub(super) instructions: &'a str,
    pub(super) prompts: &'a [Prompt],
}

/// The server side of keyboard-interactive (a russh handle in production).
pub(super) trait KbdTransport {
    async fn start(&mut self, username: &str) -> Result<KeyboardInteractiveAuthResponse, AppError>;
    async fn respond(
        &mut self,
        answers: Vec<String>,
    ) -> Result<KeyboardInteractiveAuthResponse, AppError>;
}

/// Who answers a round (the user, in production).
pub(super) trait AnswerSource {
    async fn ask(&self, round: &AuthRound<'_>) -> Result<Zeroizing<Vec<String>>, AppError>;
    /// Show a round that asks nothing ("approve the push on your phone").
    fn inform(&self, round: &AuthRound<'_>);
}

/// Whether `result` leaves the server wanting keyboard-interactive: after a
/// partial success (2FA), after a rejected saved password (PAM may take it
/// that way), or when the server doesn't offer the method tried at all. A
/// plain wrong key still fails without asking anything.
pub(super) fn needs_keyboard_interactive(result: &AuthResult, tried: MethodKind) -> bool {
    let AuthResult::Failure {
        remaining_methods,
        partial_success,
    } = result
    else {
        return false;
    };
    let offered = |kind: MethodKind| remaining_methods.contains(&kind);
    offered(MethodKind::KeyboardInteractive)
        && (*partial_success || tried == MethodKind::Password || !offered(tried))
}

/// Take authentication from the configured method's `first` result to the
/// end, through keyboard-interactive when the server needs it. The saved
/// password may answer a password question (see `answer_round`) unless the
/// server already accepted it (a partial success then asks for a 2nd factor).
pub(super) async fn finish_authentication<T: KbdTransport, A: AnswerSource>(
    transport: &mut T,
    username: &str,
    first: AuthResult,
    tried: MethodKind,
    saved_password: Option<Zeroizing<String>>,
    user: &A,
) -> Result<(), AppError> {
    let mut saved = saved_password.filter(|_| !is_partial_success(&first));
    let (mut result, mut tried) = (first, tried);
    for _ in 0..MAX_PHASES {
        if !needs_keyboard_interactive(&result, tried) {
            break;
        }
        result = run_phase(transport, username, &mut saved, user).await?;
        tried = MethodKind::KeyboardInteractive;
        // A phase that didn't use it ended in a partial success at best:
        // what comes next is a second factor, never the password.
        saved = None;
    }
    if result.success() {
        return Ok(());
    }
    Err(authentication_failed())
}

fn is_partial_success(result: &AuthResult) -> bool {
    matches!(
        result,
        AuthResult::Failure {
            partial_success: true,
            ..
        }
    )
}

pub(super) fn authentication_failed() -> AppError {
    AppError::SshAuth(
        "authentication failed — check the stored password/key and the username".to_string(),
    )
}

/// One keyboard-interactive exchange, from its start to the server's verdict.
async fn run_phase<T: KbdTransport, A: AnswerSource>(
    transport: &mut T,
    username: &str,
    saved: &mut Option<Zeroizing<String>>,
    user: &A,
) -> Result<AuthResult, AppError> {
    let mut reply = transport.start(username).await?;
    for _ in 0..MAX_ROUNDS {
        let request = match into_info_request(reply) {
            Ok(request) => request,
            Err(verdict) => return Ok(verdict),
        };
        let answers = answer_round(&request.round(), saved, user).await?;
        reply = transport.respond(answers).await?;
    }
    Err(AppError::SshAuth(
        "the server kept asking authentication questions".to_string(),
    ))
}

/// A round's questions, owned as received.
struct InfoRequest {
    name: String,
    instructions: String,
    prompts: Vec<Prompt>,
}

impl InfoRequest {
    fn round(&self) -> AuthRound<'_> {
        AuthRound {
            name: &self.name,
            instructions: &self.instructions,
            prompts: &self.prompts,
        }
    }
}

/// The next round's questions, or the server's verdict.
fn into_info_request(reply: KeyboardInteractiveAuthResponse) -> Result<InfoRequest, AuthResult> {
    match reply {
        KeyboardInteractiveAuthResponse::InfoRequest {
            name,
            instructions,
            prompts,
        } => Ok(InfoRequest {
            name,
            instructions,
            prompts,
        }),
        verdict => Err(into_auth_result(verdict)),
    }
}

/// A round asking nothing is shown (if it says something) and answered
/// empty; the saved password answers the phase's first lone hidden question
/// worded as a password (also after a one-time code); the user answers the
/// rest.
/// Answers are moved, not copied, out of `Zeroizing`: no copy left unwiped.
async fn answer_round<A: AnswerSource>(
    round: &AuthRound<'_>,
    saved: &mut Option<Zeroizing<String>>,
    user: &A,
) -> Result<Vec<String>, AppError> {
    if round.prompts.is_empty() {
        show_information(round, user);
        return Ok(Vec::new());
    }
    check_field_count(round.prompts)?;
    if let Some(mut password) = saved.take_if(|_| is_password_question(round.prompts)) {
        return Ok(vec![std::mem::take(&mut *password)]);
    }
    let mut answers = user.ask(round).await?;
    Ok(std::mem::take(&mut *answers))
}

fn show_information<A: AnswerSource>(round: &AuthRound<'_>, user: &A) {
    let says_something = !(round.name.trim().is_empty() && round.instructions.trim().is_empty());
    if says_something {
        user.inform(round);
    }
}

fn check_field_count(prompts: &[Prompt]) -> Result<(), AppError> {
    if prompts.len() > MAX_FIELDS {
        return Err(AppError::SshAuth(
            "the server asked too many authentication questions at once".to_string(),
        ));
    }
    Ok(())
}

fn is_password_question(prompts: &[Prompt]) -> bool {
    matches!(prompts, [only] if !only.echo && is_password_label(&only.prompt))
}

/// What a server's password question says, in the app's languages. Matched
/// anywhere: German compounds ("Anmeldepasswort") and CJK have no spaces.
const PASSWORD_STEMS: &[&str] = &[
    "password",
    "passphrase",
    "passwort",
    "kennwort",
    "mot de passe",
    "contraseña",
    "senha",
    "パスワード",
    "密码",
];
/// What a one-time code or a password change question says (its "password"
/// is not the saved one), as whole words, so that a user or host name in the
/// label ("root@shipping-db") can't match "pin".
const NOT_PASSWORD_WORDS: &[&str] = &[
    "one time",
    "otp",
    "code",
    "token",
    "passcode",
    "pin",
    "verification",
    "sms",
    "dynamic",
    "temporary",
    "new",
    "retype",
    "confirm",
    "again",
    "repeat",
    "neues",
    "neue",
    "usage unique",
    "temporaire",
    "nouveau",
    "confirmez",
    "confirmer",
    "un solo uso",
    "temporal",
    "nueva",
    "nuevo",
    "repita",
    "confirme",
    "nova",
    "novo",
    "nuova",
    "nuovo",
    "conferma",
    "temporanea",
];
/// The same, matched anywhere (compounds, CJK, word stems).
const NOT_PASSWORD_STEMS: &[&str] = &[
    "einmal",
    "bestätig",
    "wiederhol",
    "temporár",
    "ワンタイム",
    "新しい",
    "確認",
    "动态",
    "一次性",
    "新密码",
    "确认",
];

/// Worded as a password and not as a one-time code or a new password. Unusual
/// wording is not: the user is asked, never the wrong secret sent.
fn is_password_label(label: &str) -> bool {
    let label = label.to_lowercase();
    let words = as_words(&label);
    let has_stem = |stems: &[&str]| stems.iter().any(|stem| label.contains(stem));
    let has_word = |list: &[&str]| list.iter().any(|word| words.contains(&format!(" {word} ")));
    has_stem(PASSWORD_STEMS) && !has_stem(NOT_PASSWORD_STEMS) && !has_word(NOT_PASSWORD_WORDS)
}

/// `label`'s words, space-separated and space-padded: " root shipping db ".
fn as_words(label: &str) -> String {
    let spaced: String = label
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    format!(
        " {} ",
        spaced.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

fn into_auth_result(verdict: KeyboardInteractiveAuthResponse) -> AuthResult {
    match verdict {
        KeyboardInteractiveAuthResponse::Success => AuthResult::Success,
        KeyboardInteractiveAuthResponse::Failure {
            remaining_methods,
            partial_success,
        } => AuthResult::Failure {
            remaining_methods,
            partial_success,
        },
        KeyboardInteractiveAuthResponse::InfoRequest { .. } => AuthResult::Failure {
            remaining_methods: MethodSet::empty(),
            partial_success: false,
        },
    }
}

/// Asks the user through the `auth_prompt` event and waits for their answer
/// (or cancel): `timeout` from when the dialog shows it (`on_screen`), which
/// it must do within `queue_timeout`.
pub(crate) struct PromptAsker {
    pub(super) prompter: Arc<dyn ConnectPrompter>,
    pub(super) registry: Arc<PromptRegistry<AuthAnswers>>,
    pub(super) on_screen: Arc<PromptRegistry<()>>,
    pub(super) timeout: Duration,
    pub(super) queue_timeout: Duration,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: String,
    pub(super) deadline: Option<Arc<ConnectDeadline>>,
}

impl AnswerSource for PromptAsker {
    async fn ask(&self, round: &AuthRound<'_>) -> Result<Zeroizing<Vec<String>>, AppError> {
        let prompt_id = Uuid::new_v4().to_string();
        let (rx, _guard) = self.registry.register(prompt_id.clone());
        let (shown, _shown_guard) = self.on_screen.register(prompt_id.clone());
        let _paused = self.deadline.as_ref().map(ConnectDeadline::pause);
        let _closed_notice =
            PromptClosedNotice::auth(Arc::clone(&self.prompter), prompt_id.clone());
        self.prompter.on_auth_prompt(self.payload(prompt_id, round));
        let answered = self.answer(rx, shown).await;
        accept_answers(answered, round.prompts.len())
    }

    /// Shown like a prompt with no fields; nothing waits for an answer.
    fn inform(&self, round: &AuthRound<'_>) {
        let prompt_id = Uuid::new_v4().to_string();
        self.prompter.on_auth_prompt(self.payload(prompt_id, round));
    }
}

impl PromptAsker {
    /// The answer, if the prompt is shown within `queue_timeout` and answered
    /// within `timeout` of that.
    async fn answer(
        &self,
        mut answer: oneshot::Receiver<AuthAnswers>,
        shown: oneshot::Receiver<()>,
    ) -> Option<Result<AuthAnswers, RecvError>> {
        tokio::select! {
            answered = &mut answer => return Some(answered),
            _ = shown => {}
            () = tokio::time::sleep(self.queue_timeout) => return None,
        }
        tokio::time::timeout(self.timeout, answer).await.ok()
    }

    fn payload(&self, prompt_id: String, round: &AuthRound<'_>) -> AuthPromptPayload {
        AuthPromptPayload {
            prompt_id,
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            name: clip(round.name),
            instructions: clip(round.instructions),
            fields: round.prompts.iter().map(to_field).collect(),
        }
    }
}

fn to_field(prompt: &Prompt) -> AuthPromptField {
    AuthPromptField {
        label: clip(&prompt.prompt),
        echo: prompt.echo,
    }
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

/// `answered`: `None` when the wait timed out.
fn accept_answers(
    answered: Option<Result<AuthAnswers, RecvError>>,
    expected: usize,
) -> Result<Zeroizing<Vec<String>>, AppError> {
    match answered {
        None => Err(AppError::SshAuth(
            "the server's authentication question went unanswered".to_string(),
        )),
        Some(Ok(Some(answers))) if answers.len() == expected => Ok(answers),
        Some(Ok(Some(_))) => Err(AppError::SshAuth(
            "the answers don't match the server's questions".to_string(),
        )),
        Some(_) => Err(AppError::SshAuth(
            "authentication was cancelled".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests;
