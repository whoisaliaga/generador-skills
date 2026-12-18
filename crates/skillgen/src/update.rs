//! State machine of the update flow: pick a skill, review proposed changes, preview the diff,
//! write only after an explicit `y`. `main.rs` only renders this state and feeds keys.
use skillgen_core::Skill;
use skillgen_export::{list_skills, load_skill, save_text};
use skillgen_research::{Tavily, WebSearch};
use skillgen_update::patch::DiffLine;
use skillgen_update::{
    preview, suggest_from_analysis, suggest_topics, TopicSuggestion, UpdateItem, Verdict,
};
use std::path::{Path, PathBuf};

pub const NOTHING_TO_UPDATE: &str =
    "Nothing to update: all checked claims are current or unverified";
pub const ANALYZING: &str = "Analyzing…";
pub const TOPICS_NEED_KEY: &str = "Topics: needs TAVILY_API_KEY";

/// Missing market topics for the reviewed skill: a read-only report, never selectable or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Topics {
    /// No Tavily key, so no market source: nothing was searched.
    NeedsKey,
    Failed(String),
    Found(Vec<TopicSuggestion>),
}

/// `NeedsKey` without a search; otherwise `suggest_topics` mapped to `Found`/`Failed`.
pub fn topics_for(
    skill: &Skill,
    search: Option<&dyn WebSearch>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Topics {
    let Some(search) = search else {
        return Topics::NeedsKey;
    };
    match suggest_topics(skill, search, ask) {
        Ok(v) => Topics::Found(v),
        Err(e) => Topics::Failed(e),
    }
}

/// The line shown under the review title.
pub fn topics_line(t: &Topics) -> String {
    match t {
        Topics::NeedsKey => TOPICS_NEED_KEY.into(),
        Topics::Failed(e) => format!("Topics: failed: {e}"),
        Topics::Found(v) if v.is_empty() => suggest_from_analysis(0),
        Topics::Found(v) => format!("{} (press t to list them)", suggest_from_analysis(v.len())),
    }
}

/// `- title`, `  why`, `  source: url` (same block in the TUI list and in `skillgen suggest`).
pub fn topic_block(t: &TopicSuggestion) -> String {
    format!("- {}\n  {}\n  source: {}", t.title, t.why, t.evidence_url)
}

/// Terminal-independent key, so the flow can be unit tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Esc,
    Up,
    Down,
    Tab,
    BackTab,
    Backspace,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartChoice {
    Create,
    Update,
    /// The AI interviews the user first (`g`).
    Guided,
    Quit,
}

/// Start screen: `c` create, `g` guided create, `u` update, Esc or `q` quit.
pub fn start_choice(key: Key) -> Option<StartChoice> {
    match key {
        Key::Char('c') => Some(StartChoice::Create),
        Key::Char('g') => Some(StartChoice::Guided),
        Key::Char('u') => Some(StartChoice::Update),
        Key::Char('q') | Key::Esc => Some(StartChoice::Quit),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    /// Parsed skill and raw text, or why the file could not be read.
    pub loaded: Result<(Skill, String), String>,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub path: PathBuf,
    pub skill: Skill,
    pub raw: String,
    pub items: Vec<UpdateItem>,
    pub selected: usize,
    pub topics: Topics,
}

#[derive(Debug, Clone)]
pub enum Screen {
    Pick {
        entries: Vec<Entry>,
        selected: usize,
    },
    Review(Session),
    Diff {
        session: Session,
        new_text: String,
        diff: Vec<DiffLine>,
        scroll: u16,
    },
    /// Read-only list of `session.topics`; only scroll and Esc.
    Topics {
        session: Session,
        scroll: u16,
    },
}

/// What the caller must do after a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Show `ANALYZING`, then call `UpdateFlow::analyze`.
    Analyze,
    /// Leave the update flow (back to the start screen).
    Exit,
}

#[derive(Debug, Clone)]
pub struct UpdateFlow {
    pub out_dir: PathBuf,
    pub screen: Screen,
    pub status: String,
}

/// Tavily web search when `TAVILY_API_KEY` is set and not blank (trimmed). `TAVILY_BASE_URL`,
/// when set and not blank, replaces the default endpoint (for local testing). `None` otherwise,
/// which keeps update mode registry-only.
pub fn web_search_from_env(lookup: impl Fn(&str) -> Option<String>) -> Option<Tavily> {
    let non_blank = |k: &str| {
        lookup(k)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let tavily = Tavily::new(non_blank("TAVILY_API_KEY")?);
    Some(match non_blank("TAVILY_BASE_URL") {
        Some(url) => tavily.with_base_url(url),
        None => tavily,
    })
}

pub fn entry_row(e: &Entry) -> String {
    match &e.loaded {
        Ok((skill, _)) => format!("{} — {}", skill.name, skill.description),
        Err(why) => format!("{} (cannot read: {why})", e.path.display()),
    }
}

/// `[x]`/`[ ]`, subject, stated -> latest, verdict kind, and the source or the reason.
pub fn item_row(item: &UpdateItem) -> String {
    let flag = if item.accepted && item.change.is_some() {
        "[x]"
    } else {
        "[ ]"
    };
    let c = &item.claim;
    // The source URL always sits on its own second line, so long claim text can never push it off screen.
    let source = |url: &str| format!("\n      source: {url}");
    let (rest, tail) = match &item.verdict {
        Verdict::Outdated {
            latest, source_url, ..
        } => {
            let mut tail = source(source_url);
            if item.change.is_none() {
                let why = item.error.as_deref().unwrap_or("no change proposed");
                tail.push_str(&format!("\n      no change: {why}"));
            }
            (format!("{} -> {latest} · outdated", c.stated_version), tail)
        }
        Verdict::Current { source_url } => (
            format!("{} · current", c.stated_version),
            source(source_url),
        ),
        Verdict::Unverified { reason } => (
            format!("{} · unverified: {reason}", c.stated_version),
            String::new(),
        ),
    };
    format!("{flag} {} ({}): {rest}{tail}", c.subject, c.registry)
}

fn list_entries(dir: &Path) -> Result<Vec<Entry>, String> {
    let paths = list_skills(dir).map_err(|e| format!("cannot list {}: {e}", dir.display()))?;
    Ok(paths
        .into_iter()
        .map(|path| {
            let loaded = load_skill(&path).map_err(|e| match e {
                skillgen_export::ExportError::Parse(_, why) => why,
                other => other.to_string(),
            });
            Entry { path, loaded }
        })
        .collect())
}

fn has_outdated(items: &[UpdateItem]) -> bool {
    items
        .iter()
        .any(|i| matches!(i.verdict, Verdict::Outdated { .. }))
}

fn why_not_toggle(item: &UpdateItem) -> String {
    let why = match (&item.error, &item.verdict) {
        (Some(e), _) => e.clone(),
        (None, Verdict::Unverified { reason }) => reason.clone(),
        (None, Verdict::Current { .. }) => "already current".into(),
        (None, Verdict::Outdated { .. }) => "no change proposed".into(),
    };
    format!("Cannot accept '{}': {why}", item.claim.subject)
}

impl UpdateFlow {
    pub fn open(out_dir: &Path) -> Self {
        let mut f = Self {
            out_dir: out_dir.to_path_buf(),
            screen: Screen::Pick {
                entries: Vec::new(),
                selected: 0,
            },
            status: String::new(),
        };
        f.reload();
        f
    }

    /// Back to the pick list, re-read from disk. Keeps the status unless there is news.
    fn reload(&mut self) {
        let entries = match list_entries(&self.out_dir) {
            Ok(e) => e,
            Err(e) => {
                self.status = e;
                Vec::new()
            }
        };
        if entries.is_empty() && self.status.is_empty() {
            self.status = format!("No skills found in {}", self.out_dir.display());
        }
        self.screen = Screen::Pick {
            entries,
            selected: 0,
        };
    }

    pub fn key(&mut self, key: Key) -> Effect {
        match &mut self.screen {
            Screen::Pick { entries, selected } => match key {
                Key::Esc => return Effect::Exit,
                Key::Up => *selected = selected.saturating_sub(1),
                Key::Down => *selected = (*selected + 1).min(entries.len().saturating_sub(1)),
                Key::Enter => match entries.get(*selected).map(|e| &e.loaded) {
                    None => {}
                    Some(Err(why)) => self.status = format!("Cannot update this skill: {why}"),
                    Some(Ok(_)) => {
                        self.status = ANALYZING.into();
                        return Effect::Analyze;
                    }
                },
                _ => {}
            },
            Screen::Review(s) => match key {
                Key::Esc => {
                    self.status.clear();
                    self.reload();
                }
                Key::Up => s.selected = s.selected.saturating_sub(1),
                Key::Down => s.selected = (s.selected + 1).min(s.items.len().saturating_sub(1)),
                Key::Char('t') => match &s.topics {
                    Topics::Found(v) if !v.is_empty() => {
                        let Screen::Review(session) = std::mem::replace(
                            &mut self.screen,
                            Screen::Pick {
                                entries: Vec::new(),
                                selected: 0,
                            },
                        ) else {
                            unreachable!()
                        };
                        self.status.clear();
                        self.screen = Screen::Topics { session, scroll: 0 };
                    }
                    other => self.status = topics_line(other),
                },
                Key::Char(' ') => {
                    if let Some(item) = s.items.get_mut(s.selected) {
                        if item.change.is_some() {
                            item.accepted = !item.accepted;
                            self.status.clear();
                        } else {
                            self.status = why_not_toggle(item);
                        }
                    }
                }
                Key::Char('d') | Key::Enter => {
                    if !has_outdated(&s.items) {
                        self.status = NOTHING_TO_UPDATE.into();
                    } else {
                        match preview(&s.raw, &s.skill, &s.items) {
                            Err(e) => self.status = format!("Cannot build the preview: {e}"),
                            Ok((new_text, diff)) => {
                                let Screen::Review(session) = std::mem::replace(
                                    &mut self.screen,
                                    Screen::Pick {
                                        entries: Vec::new(),
                                        selected: 0,
                                    },
                                ) else {
                                    unreachable!()
                                };
                                self.status.clear();
                                self.screen = Screen::Diff {
                                    session,
                                    new_text,
                                    diff,
                                    scroll: 0,
                                };
                            }
                        }
                    }
                }
                _ => {}
            },
            Screen::Diff {
                session,
                new_text,
                scroll,
                ..
            } => match key {
                Key::Esc => {
                    let session = session.clone();
                    self.status.clear();
                    self.screen = Screen::Review(session);
                }
                Key::Up => *scroll = scroll.saturating_sub(1),
                Key::Down => *scroll = scroll.saturating_add(1),
                Key::Char('y') => {
                    if !session
                        .items
                        .iter()
                        .any(|i| i.accepted && i.change.is_some())
                    {
                        self.status = "No accepted changes; nothing written".into();
                    } else {
                        let path = session.path.clone();
                        match save_text(&path, new_text) {
                            Err(e) => self.status = format!("Cannot write {}: {e}", path.display()),
                            Ok(()) => {
                                self.status =
                                    format!("Updated {}. {}", path.display(), crate::RELOAD_HINT);
                                self.reload();
                            }
                        }
                    }
                }
                _ => {}
            },
            // Read-only: no key here selects, accepts or writes anything.
            Screen::Topics { session, scroll } => match key {
                Key::Esc => {
                    let session = session.clone();
                    self.status.clear();
                    self.screen = Screen::Review(session);
                }
                Key::Up => *scroll = scroll.saturating_sub(1),
                Key::Down => *scroll = scroll.saturating_add(1),
                _ => {}
            },
        }
        Effect::None
    }

    /// Run the analysis on the selected skill. `run` is `run_update` with real or fake deps;
    /// `topics` (e.g. `topics_for`) runs only after a successful analysis.
    pub fn analyze(
        &mut self,
        run: impl FnOnce(&Skill) -> Result<Vec<UpdateItem>, String>,
        topics: impl FnOnce(&Skill) -> Topics,
    ) {
        let Screen::Pick { entries, selected } = &self.screen else {
            return;
        };
        let Some(Entry {
            path,
            loaded: Ok((skill, raw)),
        }) = entries.get(*selected)
        else {
            return;
        };
        match run(skill) {
            Err(e) => self.status = format!("Analysis failed: {e}"),
            Ok(items) => {
                self.status = if has_outdated(&items) {
                    String::new()
                } else {
                    NOTHING_TO_UPDATE.into()
                };
                let topics = topics(skill);
                self.screen = Screen::Review(Session {
                    path: path.clone(),
                    skill: skill.clone(),
                    raw: raw.clone(),
                    items,
                    selected: 0,
                    topics,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_update::patch::Change;
    use skillgen_update::Claim;

    const RAW: &str = "---\nname: demo\ndescription: \"Demo\"\nlicense: MIT\n---\n\nUse clap 3 for args.\n\nUse react 17 for UI.\n";

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("demo")).unwrap();
        std::fs::create_dir_all(d.path().join("zbroken")).unwrap();
        let p = d.path().join("demo/SKILL.md");
        std::fs::write(&p, RAW).unwrap();
        std::fs::write(d.path().join("zbroken/SKILL.md"), "no frontmatter").unwrap();
        (d, p)
    }

    fn claim(subject: &str, text: &str) -> Claim {
        Claim {
            text: text.into(),
            registry: "crates.io".into(),
            subject: subject.into(),
            stated_version: "3".into(),
        }
    }
    fn outdated(subject: &str, text: &str, new: &str) -> UpdateItem {
        let c = claim(subject, text);
        UpdateItem {
            claim: c.clone(),
            verdict: Verdict::Outdated {
                latest: "4.6.10".into(),
                source_url: format!("https://crates.io/crates/{subject}"),
                note: None,
            },
            change: Some(Change {
                claim: c,
                old: text.into(),
                new: new.into(),
                source_url: format!("https://crates.io/crates/{subject}"),
            }),
            error: None,
            accepted: true,
        }
    }
    fn unverified(subject: &str) -> UpdateItem {
        UpdateItem {
            claim: claim(subject, "x"),
            verdict: Verdict::Unverified {
                reason: "no source configured for 'x'".into(),
            },
            change: None,
            error: None,
            accepted: false,
        }
    }
    fn items() -> Vec<UpdateItem> {
        vec![
            outdated("clap", "Use clap 3 for args.", "Use clap 4 for args."),
            unverified("tokio"),
            outdated("react", "Use react 17 for UI.", "Use react 19 for UI."),
        ]
    }
    fn reviewing(dir: &Path, items: Vec<UpdateItem>) -> UpdateFlow {
        reviewing_with(dir, items, Topics::NeedsKey)
    }
    fn reviewing_with(dir: &Path, items: Vec<UpdateItem>, topics: Topics) -> UpdateFlow {
        let mut f = UpdateFlow::open(dir);
        assert_eq!(f.key(Key::Enter), Effect::Analyze);
        assert_eq!(f.status, ANALYZING);
        f.analyze(
            |s| {
                assert_eq!(s.name, "demo");
                Ok(items)
            },
            |s| {
                assert_eq!(s.name, "demo");
                topics
            },
        );
        assert!(matches!(f.screen, Screen::Review(_)), "{:?}", f.status);
        f
    }
    fn session(f: &UpdateFlow) -> &Session {
        match &f.screen {
            Screen::Review(s) => s,
            Screen::Diff { session, .. } | Screen::Topics { session, .. } => session,
            _ => panic!("no session"),
        }
    }

    #[test]
    fn start_menu_maps_keys() {
        assert_eq!(start_choice(Key::Char('c')), Some(StartChoice::Create));
        assert_eq!(start_choice(Key::Char('u')), Some(StartChoice::Update));
        assert_eq!(start_choice(Key::Char('q')), Some(StartChoice::Quit));
        assert_eq!(start_choice(Key::Esc), Some(StartChoice::Quit));
        assert_eq!(start_choice(Key::Char('x')), None);
        assert_eq!(start_choice(Key::Enter), None);
    }

    #[test]
    fn pick_lists_skills_shows_parse_errors_and_moves_selection() {
        let (d, p) = setup();
        let mut f = UpdateFlow::open(d.path());
        let Screen::Pick { entries, selected } = &f.screen else {
            panic!()
        };
        assert_eq!((entries.len(), *selected), (2, 0));
        assert_eq!(entries[0].path, p);
        assert!(entry_row(&entries[0]).contains("demo") && entry_row(&entries[0]).contains("Demo"));
        assert!(entries[1].loaded.is_err());
        assert!(
            entry_row(&entries[1]).contains("malformed"),
            "{}",
            entry_row(&entries[1])
        );
        f.key(Key::Down);
        f.key(Key::Down); // clamps at the end
        assert!(matches!(f.screen, Screen::Pick { selected: 1, .. }));
        assert_eq!(
            f.key(Key::Enter),
            Effect::None,
            "a broken skill cannot be analyzed"
        );
        assert!(f.status.contains("malformed"), "{}", f.status);
        f.key(Key::Up);
        f.key(Key::Up);
        assert!(matches!(f.screen, Screen::Pick { selected: 0, .. }));
        assert_eq!(f.key(Key::Esc), Effect::Exit);
    }

    #[test]
    fn empty_dir_says_so_and_enter_does_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut f = UpdateFlow::open(&d.path().join("missing"));
        assert!(f.status.contains("No skills found"), "{}", f.status);
        assert_eq!(f.key(Key::Enter), Effect::None);
    }

    #[test]
    fn analysis_error_stays_on_pick_with_the_message() {
        let (d, _) = setup();
        let mut f = UpdateFlow::open(d.path());
        f.key(Key::Enter);
        let topics_ran = std::cell::Cell::new(false);
        f.analyze(
            |_| Err("LLM_API_KEY is not set".into()),
            |_| {
                topics_ran.set(true);
                Topics::NeedsKey
            },
        );
        assert!(matches!(f.screen, Screen::Pick { .. }));
        assert!(f.status.contains("LLM_API_KEY is not set"));
        assert!(!topics_ran.get(), "no topic search after a failed analysis");
    }

    // ---- topics ----

    fn found() -> Topics {
        Topics::Found(vec![
            TopicSuggestion {
                title: "Shell completions".into(),
                why: "users expect them".into(),
                evidence_url: "https://hit.test/1".into(),
            },
            TopicSuggestion {
                title: "Typed errors".into(),
                why: "libraries prefer thiserror".into(),
                evidence_url: "https://hit.test/2".into(),
            },
        ])
    }

    #[test]
    fn topics_line_wording() {
        assert_eq!(topics_line(&Topics::NeedsKey), TOPICS_NEED_KEY);
        assert_eq!(TOPICS_NEED_KEY, "Topics: needs TAVILY_API_KEY");
        assert_eq!(topics_line(&Topics::Found(vec![])), "Suggestions: none");
        assert_eq!(
            topics_line(&found()),
            "Suggestions: 2 topics (press t to list them)"
        );
        assert_eq!(
            topics_line(&Topics::Failed("web search failed: HTTP 401".into())),
            "Topics: failed: web search failed: HTTP 401"
        );
    }

    #[test]
    fn topic_block_has_title_why_and_source() {
        let Topics::Found(v) = found() else {
            unreachable!()
        };
        assert_eq!(
            topic_block(&v[0]),
            "- Shell completions\n  users expect them\n  source: https://hit.test/1"
        );
    }

    #[test]
    fn topics_for_without_a_key_never_searches_or_asks() {
        let skill = Skill::new("demo", "Demo", "b").unwrap();
        let called = std::cell::Cell::new(false);
        let t = topics_for(&skill, None, |_, _| {
            called.set(true);
            Ok("[]".into())
        });
        assert_eq!(t, Topics::NeedsKey);
        assert!(!called.get());
    }

    struct OneHit;
    impl WebSearch for OneHit {
        fn search(
            &self,
            _q: &str,
            _n: usize,
        ) -> Result<Vec<skillgen_research::Hit>, skillgen_research::ResearchError> {
            Ok(vec![skillgen_research::Hit {
                title: "T".into(),
                url: "https://hit.test/1".into(),
                content: "c".into(),
                score: None,
            }])
        }
    }

    #[test]
    fn topics_for_maps_results_and_errors() {
        let skill = Skill::new("demo", "Demo", "b").unwrap();
        let t = topics_for(&skill, Some(&OneHit), |_, _| {
            Ok(r#"[{"title":"A","why":"w","evidence_url":"https://hit.test/1"},{"title":"B","why":"w","evidence_url":"https://made.up"}]"#.into())
        });
        assert_eq!(
            t,
            Topics::Found(vec![TopicSuggestion {
                title: "A".into(),
                why: "w".into(),
                evidence_url: "https://hit.test/1".into()
            }])
        );
        let t = topics_for(&skill, Some(&OneHit), |_, _| Err("model down".into()));
        assert!(
            matches!(&t, Topics::Failed(e) if e.contains("model down")),
            "{t:?}"
        );
    }

    #[test]
    fn t_opens_the_read_only_topics_list_and_esc_goes_back() {
        let (d, p) = setup();
        let mut f = reviewing_with(d.path(), items(), found());
        assert_eq!(session(&f).topics, found());
        f.key(Key::Down);
        assert_eq!(f.key(Key::Char('t')), Effect::None);
        assert!(
            matches!(f.screen, Screen::Topics { scroll: 0, .. }),
            "{}",
            f.status
        );
        f.key(Key::Down);
        f.key(Key::Down);
        assert!(matches!(f.screen, Screen::Topics { scroll: 2, .. }));
        f.key(Key::Up);
        assert!(matches!(f.screen, Screen::Topics { scroll: 1, .. }));
        // Nothing is selectable or writable here: accept, diff and confirm keys do nothing.
        for k in [
            Key::Char(' '),
            Key::Char('d'),
            Key::Enter,
            Key::Char('y'),
            Key::Char('t'),
        ] {
            assert_eq!(f.key(k), Effect::None);
            assert!(matches!(f.screen, Screen::Topics { .. }), "{k:?}");
        }
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
        assert_eq!(f.key(Key::Esc), Effect::None);
        let Screen::Review(s) = &f.screen else {
            panic!("Esc goes back to the review")
        };
        assert_eq!(s.selected, 1, "review state is kept");
        assert_eq!(s.items, items());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
    }

    #[test]
    fn t_without_suggestions_stays_on_review_and_explains() {
        let (d, p) = setup();
        for (topics, msg) in [
            (Topics::NeedsKey, TOPICS_NEED_KEY.to_string()),
            (Topics::Found(vec![]), "Suggestions: none".to_string()),
            (
                Topics::Failed("model down".into()),
                "Topics: failed: model down".to_string(),
            ),
        ] {
            let mut f = reviewing_with(d.path(), items(), topics);
            f.key(Key::Char('t'));
            assert!(matches!(f.screen, Screen::Review(_)));
            assert_eq!(f.status, msg);
        }
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
    }

    #[test]
    fn rows_show_flag_subject_versions_verdict_and_source_or_reason() {
        let mut it = items();
        let row = item_row(&it[0]);
        for needle in [
            "[x]",
            "clap",
            "3 -> 4.6.10",
            "outdated",
            "https://crates.io/crates/clap",
        ] {
            assert!(row.contains(needle), "{row} lacks {needle}");
        }
        it[0].accepted = false;
        assert!(item_row(&it[0]).starts_with("[ ]"));
        let row = item_row(&it[1]);
        assert!(
            row.contains("unverified") && row.contains("no source configured"),
            "{row}"
        );
        it[0].change = None;
        it[0].error = Some("model down".into());
        assert!(item_row(&it[0]).contains("model down"));
    }

    trait IntoItem {
        fn into_item(self) -> UpdateItem;
    }
    impl IntoItem for Verdict {
        fn into_item(self) -> UpdateItem {
            let mut it = items()[0].clone();
            it.verdict = self;
            it
        }
    }

    #[test]
    fn source_url_goes_on_its_own_line_so_long_claims_never_hide_it() {
        let url = "https://example.test/a/very/long/path/to/the/evidence";
        let mut it = items()[0].clone();
        it.claim.subject = "Pi user skills directory".into();
        it.claim.registry = "web".into();
        it.claim.stated_version = "user skills only from ~/.pi/agent/skills ".repeat(4);
        it.verdict = Verdict::Outdated {
            latest: "Pi loads user skills from two directories ".repeat(4),
            source_url: url.into(),
            note: None,
        };
        let row = item_row(&it);
        let mut lines = row.lines();
        let first = lines.next().unwrap();
        assert!(
            first.starts_with("[x]") && first.contains("outdated") && !first.contains(url),
            "{row}"
        );
        assert_eq!(
            lines.next().unwrap().trim(),
            format!("source: {url}"),
            "{row}"
        );
        let cur = item_row(
            &Verdict::Current {
                source_url: url.into(),
            }
            .into_item(),
        );
        assert!(
            cur.lines().nth(1).unwrap().trim() == format!("source: {url}"),
            "{cur}"
        );
    }

    #[test]
    fn web_search_is_built_only_from_a_non_blank_key() {
        let none = |_: &str| None;
        assert!(web_search_from_env(none).is_none());
        let blank = |k: &str| (k == "TAVILY_API_KEY").then(|| "   ".to_string());
        assert!(web_search_from_env(blank).is_none());
        let set = |k: &str| (k == "TAVILY_API_KEY").then(|| " tvly-super-secret-123 ".to_string());
        let t = web_search_from_env(set).unwrap();
        assert_eq!(t.base_url, skillgen_research::web::DEFAULT_TAVILY_URL);
        assert!(!format!("{t:?}").contains("super-secret"));
        let both = |k: &str| match k {
            "TAVILY_API_KEY" => Some("tvly-super-secret-123".to_string()),
            "TAVILY_BASE_URL" => Some("http://127.0.0.1:9".to_string()),
            _ => None,
        };
        assert_eq!(
            web_search_from_env(both).unwrap().base_url,
            "http://127.0.0.1:9"
        );
        let blank_url = |k: &str| match k {
            "TAVILY_API_KEY" => Some("tvly-x".to_string()),
            "TAVILY_BASE_URL" => Some(" ".to_string()),
            _ => None,
        };
        assert_eq!(
            web_search_from_env(blank_url).unwrap().base_url,
            skillgen_research::web::DEFAULT_TAVILY_URL
        );
        let url_only = |k: &str| (k == "TAVILY_BASE_URL").then(|| "http://127.0.0.1:9".to_string());
        assert!(
            web_search_from_env(url_only).is_none(),
            "a base URL alone does not enable web search"
        );
    }

    #[test]
    fn web_verified_outdated_row_shows_the_evidence_url() {
        let c = Claim {
            text: "Format with black.".into(),
            registry: "web".into(),
            subject: "python formatter".into(),
            stated_version: "black".into(),
        };
        let item = UpdateItem {
            claim: c.clone(),
            verdict: Verdict::Outdated {
                latest: "ruff".into(),
                source_url: "https://hit/1".into(),
                note: Some("ruff replaced black".into()),
            },
            change: Some(Change {
                claim: c,
                old: "Format with black.".into(),
                new: "Format with ruff.".into(),
                source_url: "https://hit/1".into(),
            }),
            error: None,
            accepted: true,
        };
        let row = item_row(&item);
        for needle in [
            "[x]",
            "python formatter (web)",
            "black -> ruff",
            "outdated",
            "https://hit/1",
        ] {
            assert!(row.contains(needle), "{row} lacks {needle}");
        }
    }

    #[test]
    fn toggle_only_items_with_a_change() {
        let (d, _) = setup();
        let mut f = reviewing(d.path(), items());
        assert_eq!(f.status, "");
        f.key(Key::Char(' '));
        assert!(!session(&f).items[0].accepted);
        f.key(Key::Char(' '));
        assert!(session(&f).items[0].accepted);
        f.key(Key::Down);
        f.key(Key::Char(' '));
        assert!(
            !session(&f).items[1].accepted,
            "no change, cannot be accepted"
        );
        assert!(f.status.contains("no source configured"), "{}", f.status);
        f.key(Key::Down);
        f.key(Key::Down);
        assert_eq!(session(&f).selected, 2);
    }

    #[test]
    fn diff_then_confirm_writes_only_accepted_changes() {
        let (d, p) = setup();
        let mut f = reviewing(d.path(), items());
        f.key(Key::Down);
        f.key(Key::Down);
        f.key(Key::Char(' ')); // reject react
        f.key(Key::Char('d'));
        let Screen::Diff { new_text, diff, .. } = &f.screen else {
            panic!("{}", f.status)
        };
        assert!(
            new_text.contains("license: MIT")
                && new_text.contains("clap 4")
                && new_text.contains("react 17")
        );
        assert!(diff.contains(&DiffLine::Removed("Use clap 3 for args.".into())));
        assert!(diff.contains(&DiffLine::Added("Use clap 4 for args.".into())));
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            RAW,
            "nothing written before y"
        );
        f.key(Key::Char('y'));
        assert_eq!(
            f.status,
            format!("Updated {}. {}", p.display(), crate::RELOAD_HINT)
        );
        let written = std::fs::read_to_string(&p).unwrap();
        assert!(
            written.contains("Use clap 4 for args.")
                && written.contains("Use react 17 for UI.")
                && written.contains("license: MIT")
        );
        assert!(matches!(f.screen, Screen::Pick { .. }));
    }

    #[test]
    fn esc_from_diff_goes_back_without_writing() {
        let (d, p) = setup();
        let mut f = reviewing(d.path(), items());
        f.key(Key::Enter);
        assert!(matches!(f.screen, Screen::Diff { .. }));
        for k in [Key::Down, Key::Char('n'), Key::Char('x'), Key::Esc] {
            f.key(k);
        }
        assert!(matches!(f.screen, Screen::Review(_)));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
        assert_eq!(f.key(Key::Esc), Effect::None);
        assert!(matches!(f.screen, Screen::Pick { .. }));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
    }

    #[test]
    fn nothing_outdated_says_so_and_never_writes() {
        let (d, p) = setup();
        let mut f = reviewing(d.path(), vec![unverified("tokio")]);
        assert_eq!(f.status, NOTHING_TO_UPDATE);
        for k in [Key::Char('d'), Key::Enter, Key::Char('y'), Key::Char(' ')] {
            f.key(k);
        }
        assert!(
            matches!(f.screen, Screen::Review(_)),
            "no diff when nothing is outdated"
        );
        let f2 = reviewing(d.path(), vec![]);
        assert_eq!(f2.status, NOTHING_TO_UPDATE);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
    }

    #[test]
    fn confirming_with_nothing_accepted_writes_nothing() {
        let (d, p) = setup();
        let mut f = reviewing(d.path(), items());
        f.key(Key::Char(' '));
        f.key(Key::Down);
        f.key(Key::Down);
        f.key(Key::Char(' '));
        f.key(Key::Char('d'));
        f.key(Key::Char('y'));
        assert!(f.status.contains("nothing written"), "{}", f.status);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), RAW);
    }
}
