use super::super::super::prompts::{AuthPromptPayload, HostKeyPromptPayload};
use super::*;
use std::sync::Mutex;

/// Answers each auth prompt as soon as it is raised.
struct AnsweringPrompter {
    registry: Arc<PromptRegistry<AuthAnswers>>,
    answer: Mutex<Option<AuthAnswers>>,
    shown: Mutex<Vec<AuthPromptPayload>>,
    closed: Mutex<Vec<String>>,
}

impl ConnectPrompter for AnsweringPrompter {
    fn on_host_key_prompt(&self, _payload: HostKeyPromptPayload) {}
    fn on_auth_prompt(&self, payload: AuthPromptPayload) {
        if let Some(answer) = self.answer.lock().unwrap().take() {
            self.registry.respond(&payload.prompt_id, answer);
        }
        self.shown.lock().unwrap().push(payload);
    }
    fn on_auth_prompt_closed(&self, prompt_id: &str) {
        self.closed.lock().unwrap().push(prompt_id.to_string());
    }
}

fn asker_answering(answer: Option<AuthAnswers>) -> (PromptAsker, Arc<AnsweringPrompter>) {
    let registry = Arc::new(PromptRegistry::default());
    let prompter = Arc::new(AnsweringPrompter {
        registry: Arc::clone(&registry),
        answer: Mutex::new(answer),
        shown: Mutex::default(),
        closed: Mutex::default(),
    });
    let asker = PromptAsker {
        prompter: Arc::clone(&prompter) as Arc<dyn ConnectPrompter>,
        registry,
        on_screen: Arc::default(),
        timeout: Duration::from_millis(50),
        queue_timeout: Duration::from_millis(50),
        host: "h".into(),
        port: 22,
        username: "u".into(),
        deadline: None,
    };
    (asker, prompter)
}

fn one_prompt() -> Vec<Prompt> {
    vec![Prompt {
        prompt: "Code: ".into(),
        echo: false,
    }]
}

fn round(prompts: &[Prompt]) -> AuthRound<'_> {
    AuthRound {
        name: "n",
        instructions: "i",
        prompts,
    }
}

#[tokio::test]
async fn the_user_is_shown_the_round_and_their_answer_is_returned() {
    let answer = Some(Zeroizing::new(vec!["42".to_string()]));
    let (asker, prompter) = asker_answering(Some(answer));
    let prompts = one_prompt();

    let answers = asker.ask(&round(&prompts)).await.unwrap();

    assert_eq!(answers.as_slice(), ["42".to_string()]);
    let shown = prompter.shown.lock().unwrap();
    assert_eq!(shown[0].host, "h");
    assert_eq!(shown[0].username, "u");
    assert_eq!(shown[0].fields[0].label, "Code: ");
    assert!(!shown[0].fields[0].echo);
    assert_eq!(
        *prompter.closed.lock().unwrap(),
        vec![shown[0].prompt_id.clone()]
    );
}

#[tokio::test]
async fn a_cancelled_prompt_is_an_auth_error() {
    let (asker, _prompter) = asker_answering(Some(None));
    let prompts = one_prompt();
    let result = asker.ask(&round(&prompts)).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))));
}

#[tokio::test]
async fn an_unanswered_prompt_times_out_as_an_auth_error() {
    let (asker, prompter) = asker_answering(None);
    let prompts = one_prompt();
    let result = asker.ask(&round(&prompts)).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))));
    assert_eq!(prompter.closed.lock().unwrap().len(), 1);
}

/// The id of the prompt `prompter` was shown, once it was.
async fn shown_prompt_id(prompter: &AnsweringPrompter) -> String {
    loop {
        if let Some(shown) = prompter.shown.lock().unwrap().first() {
            return shown.prompt_id.clone();
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn the_answer_time_starts_once_the_dialog_shows_the_prompt() {
    let (mut asker, prompter) = asker_answering(None);
    asker.queue_timeout = Duration::from_secs(5);
    let (on_screen, registry) = (Arc::clone(&asker.on_screen), Arc::clone(&asker.registry));
    let user = async {
        let prompt_id = shown_prompt_id(&prompter).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(on_screen.respond(&prompt_id, ()));
        tokio::time::sleep(Duration::from_millis(20)).await;
        registry.respond(&prompt_id, Some(Zeroizing::new(vec!["42".to_string()])));
    };
    let prompts = one_prompt();

    let asked = round(&prompts);
    let (answers, ()) = tokio::join!(asker.ask(&asked), user);

    assert_eq!(answers.unwrap().as_slice(), ["42".to_string()]);
}

#[tokio::test]
async fn a_prompt_shown_late_still_gets_the_full_answer_time() {
    let (mut asker, prompter) = asker_answering(None);
    asker.queue_timeout = Duration::from_millis(100);
    asker.timeout = Duration::from_millis(300);
    let (on_screen, registry) = (Arc::clone(&asker.on_screen), Arc::clone(&asker.registry));
    let user = async {
        let prompt_id = shown_prompt_id(&prompter).await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        on_screen.respond(&prompt_id, ());
        tokio::time::sleep(Duration::from_millis(100)).await;
        registry.respond(&prompt_id, Some(Zeroizing::new(vec!["42".to_string()])));
    };
    let prompts = one_prompt();

    let asked = round(&prompts);
    let (answers, ()) = tokio::join!(asker.ask(&asked), user);

    assert_eq!(answers.unwrap().as_slice(), ["42".to_string()]);
}

#[tokio::test]
async fn a_shown_prompt_left_unanswered_times_out() {
    let (mut asker, prompter) = asker_answering(None);
    asker.queue_timeout = Duration::from_secs(5);
    let on_screen = Arc::clone(&asker.on_screen);
    let user = async {
        let prompt_id = shown_prompt_id(&prompter).await;
        on_screen.respond(&prompt_id, ());
    };
    let prompts = one_prompt();

    let started = std::time::Instant::now();
    let asked = round(&prompts);
    let (result, ()) = tokio::join!(asker.ask(&asked), user);

    assert!(matches!(result, Err(AppError::SshAuth(_))));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn a_prompt_never_shown_times_out_after_the_queue_limit() {
    let (mut asker, _prompter) = asker_answering(None);
    asker.timeout = Duration::from_secs(5);
    let prompts = one_prompt();

    let started = std::time::Instant::now();
    let result = asker.ask(&round(&prompts)).await;

    assert!(matches!(result, Err(AppError::SshAuth(_))));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn answers_that_do_not_match_the_questions_are_refused() {
    let answer = Some(Zeroizing::new(vec!["1".to_string(), "2".to_string()]));
    let (asker, _prompter) = asker_answering(Some(answer));
    let prompts = one_prompt();
    let result = asker.ask(&round(&prompts)).await;
    assert!(matches!(result, Err(AppError::SshAuth(_))));
}

#[tokio::test]
async fn a_prompt_abandoned_mid_wait_is_announced_closed() {
    let (mut asker, prompter) = asker_answering(None);
    asker.timeout = Duration::from_secs(5);
    let prompts = one_prompt();

    let abandoned =
        tokio::time::timeout(Duration::from_millis(20), asker.ask(&round(&prompts))).await;

    assert!(abandoned.is_err());
    assert_eq!(prompter.closed.lock().unwrap().len(), 1);
    let prompt_id = prompter.shown.lock().unwrap()[0].prompt_id.clone();
    assert!(
        !asker.registry.respond(&prompt_id, None),
        "no entry left behind"
    );
}

#[test]
fn information_is_shown_with_no_fields_and_needs_no_answer() {
    let (asker, prompter) = asker_answering(None);
    asker.inform(&AuthRound {
        name: "Duo",
        instructions: "Approve the push",
        prompts: &[],
    });
    let shown = prompter.shown.lock().unwrap();
    assert_eq!(shown[0].instructions, "Approve the push");
    assert!(shown[0].fields.is_empty());
    assert!(prompter.closed.lock().unwrap().is_empty());
}

#[test]
fn server_texts_are_clipped() {
    let long = "x".repeat(MAX_TEXT_CHARS + 10);
    assert_eq!(clip(&long).chars().count(), MAX_TEXT_CHARS);
    assert_eq!(clip("short"), "short");
}
