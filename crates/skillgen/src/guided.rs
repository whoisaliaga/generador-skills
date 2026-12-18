//! State machine of the guided create flow (S18): a rough idea, an AI interview, an AI proposal
//! pre-filled into the normal create form. `main.rs` only renders this state, feeds keys and wires
//! the real `ask`.
//!
//! Nothing here writes a file: the flow ends by handing the pre-filled preferences to the same
//! generation + preview + save path the plain form uses.
use crate::update::Key;
use crate::{Form, Prefs, LANGUAGE, LEVEL, NAME, PURPOSE, STACK};
use skillgen_update::guide::{self, Answer, Interview, Proposal};
use std::path::{Path, PathBuf};

/// Status shown while the interview call runs.
pub const ASKING: &str = "Asking the AI…";
/// Status shown while the proposal call runs.
pub const BUILDING: &str = "Building the proposal…";
/// Refused submit on an empty idea.
pub const EMPTY_IDEA: &str = "Type a rough idea first (Enter submits, Esc goes back)";
/// The prefix of the purpose the create prompt receives, so the trigger phrases are used.
pub const TRIGGERS_PREFIX: &str = "Trigger phrases:";

/// The proposal's purpose plus its trigger phrases, so the create prompt uses them.
pub fn purpose_with_triggers(p: &Proposal) -> String {
    if p.triggers.is_empty() {
        return p.purpose.clone();
    }
    format!(
        "{}\n{} {}",
        p.purpose,
        TRIGGERS_PREFIX,
        p.triggers.join("; ")
    )
}

/// Where the flow is.
#[derive(Debug, Clone)]
pub enum Screen {
    /// A one-line text input for the rough idea.
    Idea { input: String },
    /// Waiting for the caller to run the interview call.
    Asking,
    /// One interview question at a time.
    Interview { index: usize, input: String },
    /// Waiting for the caller to run the proposal call.
    Building,
    /// The existing create `Form`, pre-filled from the proposal.
    Proposal { form: Form },
}

/// What the caller must do after a key or a model call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Redraw, then call [`GuidedFlow::interview`].
    Interview,
    /// Redraw, then call [`GuidedFlow::propose`].
    Propose,
    /// Enter on the proposal: generate the skill from these preferences.
    Generate(Prefs),
    /// Esc on the idea screen: back to the start menu.
    Exit,
}

/// The guided create flow and everything it has collected so far.
#[derive(Debug, Clone)]
pub struct GuidedFlow {
    pub out_dir: PathBuf,
    pub screen: Screen,
    pub status: String,
    /// The trimmed rough idea, kept so a step back never loses it.
    pub idea: String,
    pub interview: Interview,
    /// The AI's one-line summary, shown as the proposal header.
    pub summary: String,
    /// The trigger phrases of the proposal, shown as the proposal header.
    pub triggers: Vec<String>,
    answers: Vec<Answer>,
}

impl GuidedFlow {
    /// Start at the idea screen; the form's output folder comes from the settings.
    pub fn open(out_dir: &Path) -> Self {
        Self {
            out_dir: out_dir.to_path_buf(),
            screen: Screen::Idea {
                input: String::new(),
            },
            status: String::new(),
            idea: String::new(),
            interview: Interview {
                summary: String::new(),
                questions: Vec::new(),
            },
            summary: String::new(),
            triggers: Vec::new(),
            answers: Vec::new(),
        }
    }

    fn record_answer(&mut self, id: &str, text: &str) {
        if let Some(a) = self.answers.iter_mut().find(|a| a.id == id) {
            a.text = text.to_string();
        } else {
            self.answers.push(Answer {
                id: id.to_string(),
                text: text.to_string(),
            });
        }
    }

    fn answer_for(&self, id: &str) -> String {
        self.answers
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.text.clone())
            .unwrap_or_default()
    }

    fn back_to_interview(&mut self, index: usize) {
        let id = self.interview.questions[index].id.clone();
        let input = self.answer_for(&id);
        self.status.clear();
        self.screen = Screen::Interview { index, input };
    }

    pub fn key(&mut self, key: Key) -> Effect {
        let screen = std::mem::replace(&mut self.screen, Screen::Asking);
        match screen {
            Screen::Idea { mut input } => match key {
                Key::Esc => {
                    self.screen = Screen::Idea { input };
                    Effect::Exit
                }
                Key::Enter => {
                    let idea = input.trim().to_string();
                    if idea.is_empty() {
                        self.status = EMPTY_IDEA.into();
                        self.screen = Screen::Idea { input };
                        Effect::None
                    } else {
                        self.idea = idea;
                        self.status = ASKING.into();
                        self.screen = Screen::Asking;
                        Effect::Interview
                    }
                }
                Key::Backspace => {
                    input.pop();
                    self.status.clear();
                    self.screen = Screen::Idea { input };
                    Effect::None
                }
                Key::Char(c) => {
                    input.push(c);
                    self.status.clear();
                    self.screen = Screen::Idea { input };
                    Effect::None
                }
                _ => {
                    self.screen = Screen::Idea { input };
                    Effect::None
                }
            },
            Screen::Asking => {
                self.screen = Screen::Asking;
                Effect::None
            }
            Screen::Interview { index, mut input } => {
                let Some(q) = self.interview.questions.get(index).cloned() else {
                    self.screen = Screen::Interview { index, input };
                    return Effect::None;
                };
                match key {
                    Key::Esc => {
                        if index == 0 {
                            self.status.clear();
                            let input = self.idea.clone();
                            self.screen = Screen::Idea { input };
                        } else {
                            self.back_to_interview(index - 1);
                        }
                        Effect::None
                    }
                    Key::Tab => {
                        self.record_answer(&q.id, "");
                        if index + 1 < self.interview.questions.len() {
                            self.back_to_interview(index + 1);
                            Effect::None
                        } else {
                            self.status = BUILDING.into();
                            self.screen = Screen::Building;
                            Effect::Propose
                        }
                    }
                    Key::Enter => {
                        let text = input.trim().to_string();
                        self.record_answer(&q.id, &text);
                        if index + 1 < self.interview.questions.len() {
                            self.back_to_interview(index + 1);
                            Effect::None
                        } else {
                            self.status = BUILDING.into();
                            self.screen = Screen::Building;
                            Effect::Propose
                        }
                    }
                    Key::Backspace => {
                        input.pop();
                        self.status.clear();
                        self.screen = Screen::Interview { index, input };
                        Effect::None
                    }
                    Key::Char(c) => {
                        let picked = c
                            .to_digit(10)
                            .filter(|d| *d >= 1 && (*d as usize) <= q.suggestions.len())
                            .map(|d| (d - 1) as usize);
                        if let Some(pos) = picked {
                            input = q.suggestions[pos].clone();
                        } else {
                            input.push(c);
                        }
                        self.status.clear();
                        self.screen = Screen::Interview { index, input };
                        Effect::None
                    }
                    _ => {
                        self.screen = Screen::Interview { index, input };
                        Effect::None
                    }
                }
            }
            Screen::Building => {
                self.screen = Screen::Building;
                Effect::None
            }
            Screen::Proposal { mut form } => match key {
                Key::Esc => {
                    if let Some(last) = self.interview.questions.len().checked_sub(1) {
                        self.back_to_interview(last);
                    } else {
                        self.status.clear();
                        let input = self.idea.clone();
                        self.screen = Screen::Idea { input };
                    }
                    Effect::None
                }
                Key::Tab | Key::Down => {
                    form.next();
                    self.status.clear();
                    self.screen = Screen::Proposal { form };
                    Effect::None
                }
                Key::BackTab | Key::Up => {
                    form.prev();
                    self.status.clear();
                    self.screen = Screen::Proposal { form };
                    Effect::None
                }
                Key::Backspace => {
                    form.backspace();
                    self.status.clear();
                    self.screen = Screen::Proposal { form };
                    Effect::None
                }
                Key::Char(c) => {
                    form.type_char(c);
                    self.status.clear();
                    self.screen = Screen::Proposal { form };
                    Effect::None
                }
                Key::Enter => match form.prefs() {
                    Err(e) => {
                        self.status = e;
                        self.screen = Screen::Proposal { form };
                        Effect::None
                    }
                    Ok(prefs) => {
                        self.screen = Screen::Proposal { form };
                        Effect::Generate(prefs)
                    }
                },
                _ => {
                    self.screen = Screen::Proposal { form };
                    Effect::None
                }
            },
        }
    }

    /// Run the interview for the submitted idea. `Err` from the caller stays on the idea screen.
    pub fn interview(&mut self, ask: impl Fn(&str, &str) -> Result<String, String>) -> Effect {
        let interview = match guide::run_interview(&self.idea, ask) {
            Ok(iv) => iv,
            Err(e) => {
                self.status = e;
                let input = self.idea.clone();
                self.screen = Screen::Idea { input };
                return Effect::None;
            }
        };
        self.summary = interview.summary.clone();
        self.interview = interview;
        self.answers.clear();
        if self.interview.questions.is_empty() {
            self.status = BUILDING.into();
            self.screen = Screen::Building;
            Effect::Propose
        } else {
            self.status.clear();
            self.screen = Screen::Interview {
                index: 0,
                input: String::new(),
            };
            Effect::None
        }
    }

    /// Run the proposal call with the collected answers and pre-fill the create form.
    pub fn propose(&mut self, ask: impl Fn(&str, &str) -> Result<String, String>) -> Effect {
        let proposal = match guide::run_proposal(&self.idea, &self.interview, &self.answers, ask) {
            Ok(p) => p,
            Err(e) => {
                if let Some(last) = self.interview.questions.len().checked_sub(1) {
                    self.back_to_interview(last);
                } else {
                    let input = self.idea.clone();
                    self.screen = Screen::Idea { input };
                }
                self.status = e;
                return Effect::None;
            }
        };
        let mut form = Form::with_out_dir(&self.out_dir.display().to_string());
        form.fields[NAME].value = proposal.name.clone();
        form.fields[PURPOSE].value = purpose_with_triggers(&proposal);
        form.fields[STACK].value = proposal.stack.clone();
        form.fields[LEVEL].value = proposal.level.clone();
        form.fields[LANGUAGE].value = proposal.language.clone();
        self.triggers = proposal.triggers.clone();
        self.status.clear();
        self.screen = Screen::Proposal { form };
        Effect::None
    }

    /// The pre-filled form of the proposal screen, for rendering and tests.
    pub fn form(&self) -> Option<Form> {
        match &self.screen {
            Screen::Proposal { form } => Some(form.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{start_choice, StartChoice};
    use crate::{OUT_DIR, RELOAD_HINT};
    use std::cell::RefCell;

    const INTERVIEW: &str = r#"{"summary":"A skill for building CLIs","questions":[
        {"id":"audience","question":"Who is it for?","why":"the level differs","suggestions":["juniors","senior devs"]},
        {"id":"stack","question":"Which stack?","why":"the snippets differ","suggestions":["Rust","Python"]}
    ]}"#;

    const PROPOSAL: &str = r#"{"name":"Cli Builder","purpose":"Builds CLIs with clap","stack":"Rust 1.82, clap 4","level":"advanced","language":"English","triggers":["create a cli","add args"],"notes":"check the version"}"#;

    /// Answers by prompt type: the interview when the prompt has no answers yet, else the
    /// proposal. Records every user prompt so a test can inspect what reached the model.
    struct Fake {
        interview: Result<&'static str, &'static str>,
        proposal: Result<&'static str, &'static str>,
        calls: RefCell<usize>,
        prompts: RefCell<Vec<String>>,
    }

    impl Fake {
        fn good() -> Self {
            Self {
                interview: Ok(INTERVIEW),
                proposal: Ok(PROPOSAL),
                calls: RefCell::new(0),
                prompts: RefCell::new(Vec::new()),
            }
        }

        fn ask(&self) -> impl Fn(&str, &str) -> Result<String, String> + '_ {
            move |_: &str, user: &str| {
                *self.calls.borrow_mut() += 1;
                self.prompts.borrow_mut().push(user.to_string());
                let reply = if user.contains("Answers:") {
                    self.proposal
                } else {
                    self.interview
                };
                reply.map(str::to_string).map_err(str::to_string)
            }
        }

        fn calls(&self) -> usize {
            *self.calls.borrow()
        }

        fn last_prompt(&self) -> String {
            self.prompts.borrow().last().cloned().unwrap_or_default()
        }
    }

    fn type_text(flow: &mut GuidedFlow, text: &str) {
        for c in text.chars() {
            assert_eq!(flow.key(Key::Char(c)), Effect::None);
        }
    }

    fn submit_idea(flow: &mut GuidedFlow, idea: &str) {
        type_text(flow, idea);
        assert_eq!(flow.key(Key::Enter), Effect::Interview);
    }

    #[test]
    fn typing_on_the_idea_screen_edits_the_input_and_empty_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let mut f = GuidedFlow::open(d.path());
        type_text(&mut f, "ab");
        assert_eq!(f.key(Key::Backspace), Effect::None);
        assert_eq!(f.status, "", "typing is not an error");
        assert_eq!(f.key(Key::Enter), Effect::Interview, "ab is a usable idea");
        let mut g = GuidedFlow::open(d.path());
        type_text(&mut g, "   ");
        assert_eq!(g.key(Key::Enter), Effect::None);
        assert_eq!(g.status, EMPTY_IDEA);
        assert!(matches!(g.screen, Screen::Idea { .. }), "still on the idea");
    }

    #[test]
    fn the_flow_reaches_a_prefilled_form_and_hands_off_to_create() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::good();
        let mut f = GuidedFlow::open(d.path());
        submit_idea(&mut f, "a skill for rust CLIs");
        assert_eq!(f.status, ASKING);

        assert_eq!(f.interview(fake.ask()), Effect::None, "two questions");
        assert_eq!(f.screen_variant(), "interview");
        // Question 1: pick the second suggestion with a digit, then Enter.
        assert_eq!(f.key(Key::Char('2')), Effect::None);
        assert_eq!(f.key(Key::Enter), Effect::None);
        // Question 2: Tab skips it; that was the last one, so the proposal call comes next.
        assert_eq!(f.key(Key::Tab), Effect::Propose);
        assert_eq!(f.status, BUILDING);

        assert_eq!(f.propose(fake.ask()), Effect::None);
        assert_eq!(f.screen_variant(), "proposal");
        let proposal_prompt = fake.last_prompt();
        assert!(
            proposal_prompt.contains("senior devs"),
            "the picked suggestion is the answer: {proposal_prompt}"
        );
        assert!(
            proposal_prompt.contains("(no answer)"),
            "the skipped question stays unanswered: {proposal_prompt}"
        );
        assert_eq!(fake.calls(), 2);

        let form = f.form().unwrap();
        assert_eq!(
            form.fields[NAME].value, "cli-builder",
            "the name is slugified"
        );
        assert_eq!(
            form.fields[PURPOSE].value,
            "Builds CLIs with clap\nTrigger phrases: create a cli; add args"
        );
        assert_eq!(form.fields[STACK].value, "Rust 1.82, clap 4");
        assert_eq!(form.fields[LEVEL].value, "advanced");
        assert_eq!(form.fields[LANGUAGE].value, "English");
        assert_eq!(form.fields[OUT_DIR].value, d.path().display().to_string());
        assert_eq!(f.summary, "A skill for building CLIs");
        assert_eq!(f.triggers, ["create a cli", "add args"]);

        assert_eq!(f.key(Key::Enter), Effect::Generate(form.prefs().unwrap()));
        // Nothing was written, and nothing will be until the preview is saved.
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_proposal_form_is_edited_like_the_normal_create_form() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::good();
        let mut f = reach_proposal(&d, &fake);
        // Focus starts on the name; move to the purpose and edit it.
        assert_eq!(f.key(Key::Tab), Effect::None);
        assert_eq!(f.key(Key::Backspace), Effect::None);
        type_text(&mut f, "!");
        let form = f.form().unwrap();
        assert!(form.fields[PURPOSE].value.ends_with('!'), "{form:?}");
        assert_eq!(f.key(Key::Up), Effect::None, "Up walks back a field");
        assert_eq!(f.form().unwrap().focus, NAME);
        // An invalid name is refused with the create form's own message.
        let mut bad = reach_proposal(&d, &fake);
        for _ in 0..40 {
            bad.key(Key::Backspace);
        }
        type_text(&mut bad, "Bad Name");
        assert_eq!(bad.key(Key::Enter), Effect::None);
        assert!(bad.status.contains("invalid skill name"), "{}", bad.status);
    }

    fn reach_proposal(d: &tempfile::TempDir, fake: &Fake) -> GuidedFlow {
        let mut f = GuidedFlow::open(d.path());
        submit_idea(&mut f, "a skill for rust CLIs");
        f.interview(fake.ask());
        f.key(Key::Enter); // question 1, empty answer
        assert_eq!(f.key(Key::Tab), Effect::Propose);
        assert_eq!(f.propose(fake.ask()), Effect::None);
        f
    }

    #[test]
    fn an_interview_without_questions_goes_straight_to_the_proposal() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake {
            interview: Ok(r#"{"summary":"Already complete","questions":[]}"#),
            ..Fake::good()
        };
        let mut f = GuidedFlow::open(d.path());
        submit_idea(&mut f, "a complete idea");
        assert_eq!(f.interview(fake.ask()), Effect::Propose);
        assert_eq!(f.status, BUILDING);
        assert_eq!(f.propose(fake.ask()), Effect::None);
        assert_eq!(f.screen_variant(), "proposal");
    }

    #[test]
    fn esc_walks_back_one_step_at_a_time() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::good();
        let mut f = GuidedFlow::open(d.path());
        assert_eq!(f.key(Key::Esc), Effect::Exit);
        submit_idea(&mut f, "an idea");
        f.interview(fake.ask());
        // A picked answer survives walking back and forth.
        f.key(Key::Char('1'));
        f.key(Key::Enter);
        assert_eq!(f.key(Key::Esc), Effect::None);
        assert_eq!(f.form(), None);
        assert_eq!(f.screen_variant(), "interview");
        assert_eq!(f.current_input(), "juniors");
        assert_eq!(f.key(Key::Esc), Effect::None, "back to the idea");
        assert_eq!(f.screen_variant(), "idea");
        assert_eq!(f.idea, "an idea");
        assert_eq!(f.key(Key::Esc), Effect::Exit);

        let mut g = reach_proposal(&d, &fake);
        assert_eq!(g.key(Key::Esc), Effect::None);
        assert_eq!(g.screen_variant(), "interview", "the proposal goes back");
        assert_eq!(g.key(Key::Esc), Effect::None);
        assert_eq!(g.key(Key::Esc), Effect::None);
        assert_eq!(g.screen_variant(), "idea");
    }

    #[test]
    fn a_model_error_is_a_status_message_on_the_same_screen() {
        let d = tempfile::tempdir().unwrap();
        let failing = Fake {
            interview: Err("cannot reach the gateway"),
            proposal: Err("the proposal reply is not JSON"),
            ..Fake::good()
        };
        let mut f = GuidedFlow::open(d.path());
        submit_idea(&mut f, "an idea");
        assert_eq!(f.interview(failing.ask()), Effect::None);
        assert_eq!(f.screen_variant(), "idea", "the flow does not advance");
        assert!(
            f.status.contains("cannot reach the gateway"),
            "{}",
            f.status
        );
        assert_eq!(f.idea, "an idea", "the idea is not lost");
        // The same screen still works with a working model.
        let good = Fake::good();
        assert_eq!(f.key(Key::Enter), Effect::Interview, "resubmit");
        assert_eq!(f.interview(good.ask()), Effect::None);
        f.key(Key::Enter);
        assert_eq!(f.key(Key::Tab), Effect::Propose);
        assert_eq!(f.propose(failing.ask()), Effect::None);
        assert_eq!(f.screen_variant(), "interview");
        assert!(
            f.status.contains("the proposal reply is not JSON"),
            "{}",
            f.status
        );
        // Enter on the last question retries the proposal call.
        assert_eq!(f.key(Key::Enter), Effect::Propose);
        assert_eq!(f.propose(good.ask()), Effect::None);
        assert_eq!(f.screen_variant(), "proposal");
    }

    #[test]
    fn the_start_menu_offers_guided_create() {
        assert_eq!(start_choice(Key::Char('g')), Some(StartChoice::Guided));
        assert_eq!(start_choice(Key::Char('c')), Some(StartChoice::Create));
        assert_eq!(start_choice(Key::Char('u')), Some(StartChoice::Update));
    }

    #[test]
    fn purpose_with_triggers_appends_the_phrases_and_keeps_an_empty_trigger_list() {
        let p = guide::parse_proposal(PROPOSAL).unwrap();
        assert_eq!(
            purpose_with_triggers(&p),
            "Builds CLIs with clap\nTrigger phrases: create a cli; add args"
        );
        let bare = guide::parse_proposal(r#"{"name":"n","purpose":"P"}"#).unwrap();
        assert_eq!(purpose_with_triggers(&bare), "P");
    }

    #[test]
    fn the_flow_never_mentions_the_save_hint_before_a_write() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::good();
        let f = reach_proposal(&d, &fake);
        assert!(!f.status.contains(RELOAD_HINT));
    }

    // Small helpers that only read state, so the tests above stay readable.
    impl GuidedFlow {
        fn screen_variant(&self) -> &'static str {
            match self.screen {
                Screen::Idea { .. } => "idea",
                Screen::Asking => "asking",
                Screen::Interview { .. } => "interview",
                Screen::Building => "building",
                Screen::Proposal { .. } => "proposal",
            }
        }

        fn current_input(&self) -> &str {
            match &self.screen {
                Screen::Interview { input, .. } => input,
                _ => "",
            }
        }
    }
}
