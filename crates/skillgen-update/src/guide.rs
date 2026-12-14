//! Guided creation (S18): the AI interviews the user from a rough idea and then proposes the
//! skill, so the user never has to write the spec correctly. The user only confirms or adjusts.
//!
//! This module is pure logic: every model call goes through an injected `ask` closure, so the
//! TUI/CLI layer (a later task) owns transport.
use std::collections::HashSet;

/// At most this many interview questions are kept.
pub const MAX_QUESTIONS: usize = 5;
/// At most this many trigger phrases are kept in a proposal.
pub const MAX_TRIGGERS: usize = 6;
/// At most this many suggestions are kept per question.
pub const MAX_SUGGESTIONS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub question: String,
    /// One line: why the answer changes the resulting skill.
    pub why: String,
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interview {
    pub summary: String,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub name: String,
    pub purpose: String,
    pub stack: String,
    pub level: String,
    pub language: String,
    pub triggers: Vec<String>,
    pub notes: String,
}

/// System and user prompt for the interview: restate the idea, then ask at most five questions.
pub fn interview_prompt(idea: &str) -> (String, String) {
    let system = format!(
        "You are a senior skill author. The user has a rough idea for a reusable AI skill; your job is \
to understand what they actually need before writing anything.\n\
Restate the idea in one sentence, then ask AT MOST {MAX_QUESTIONS} short questions whose answers \
would change the resulting skill: the audience and their level, the stack and versions they use, \
when the skill must trigger, what it must refuse to do, and the output format. Each question needs \
a one-line `why` (why the answer changes the skill) and optionally 2-{MAX_SUGGESTIONS} `suggestions` \
the user can pick from. Short questions, no essays.\n\
Reply with ONLY JSON, no prose, no markdown: {{\"summary\": \"one sentence restating the idea\", \
\"questions\": [{{\"id\": \"short-id\", \"question\": \"...\", \"why\": \"...\", \"suggestions\": [\"...\"]}}]}}.\n\
If the idea is already complete, reply with an empty questions list: {{\"summary\": \"...\", \"questions\": []}}."
    );
    let user = format!(
        "Rough idea:\n{}\n\nAsk the questions that would change the skill, or none if nothing is missing.",
        idea.trim()
    );
    (system, user)
}

/// Strip a leading/trailing markdown code fence so a fenced reply still parses.
fn unfence(text: &str) -> &str {
    let text = text.trim();
    if text.starts_with("```") {
        let text = text.split_once('\n').map_or("", |(_, rest)| rest);
        return text.trim_end().strip_suffix("```").unwrap_or(text).trim();
    }
    text
}

/// Trimmed string field, or `""` when absent or not a string.
fn text_field(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Lowercased, whitespace-collapsed text used to compare two questions or triggers.
fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Parse the interview reply. Tolerates a code fence, drops empty questions, de-duplicates by
/// normalised question text, assigns `q1..` ids when missing or duplicated, keeps at most
/// `MAX_QUESTIONS`. An empty question list is valid (the model needs nothing more).
pub fn parse_interview(reply: &str) -> Result<Interview, String> {
    let value: serde_json::Value = serde_json::from_str(unfence(reply))
        .map_err(|e| format!("interview reply is not JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or("interview reply must be a JSON object")?;
    let summary = text_field(&value, "summary");
    let mut seen = HashSet::new();
    let mut questions: Vec<Question> = Vec::new();
    let items = object
        .get("questions")
        .and_then(|q| q.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for item in items {
        if questions.len() >= MAX_QUESTIONS {
            break;
        }
        let question = text_field(item, "question");
        if question.is_empty() || !seen.insert(normalized(&question)) {
            continue;
        }
        let suggestions = item
            .get("suggestions")
            .and_then(|s| s.as_array())
            .map(|s| {
                s.iter()
                    .filter_map(|x| x.as_str())
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .take(MAX_SUGGESTIONS)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        questions.push(Question {
            id: text_field(item, "id"),
            question,
            why: text_field(item, "why"),
            suggestions,
        });
    }
    assign_ids(&mut questions);
    Ok(Interview { summary, questions })
}

/// Give every question a unique id: keep the ones the model supplied, number the rest `q1`, `q2`..
fn assign_ids(questions: &mut [Question]) {
    let mut used: HashSet<String> = HashSet::new();
    let mut next = 1usize;
    for q in questions.iter_mut() {
        if !q.id.is_empty() && used.insert(q.id.clone()) {
            continue;
        }
        let id = loop {
            let candidate = format!("q{next}");
            next += 1;
            if !used.contains(&candidate) {
                break candidate;
            }
        };
        used.insert(id.clone());
        q.id = id;
    }
}

/// System and user prompt for the proposal, carrying the idea, the interview and the answers.
pub fn proposal_prompt(idea: &str, interview: &Interview, answers: &[Answer]) -> (String, String) {
    let system = format!(
        "You are a senior skill author. From the user's rough idea, the interview summary and their \
answers, propose the whole skill so the user only has to confirm or adjust it.\n\
Reply with ONLY JSON, no prose, no markdown, with exactly these keys: {{\"name\": kebab-case skill \
name (lowercase letters, digits and single hyphens, at most 64 characters), \"purpose\": one \
paragraph saying what the skill does and for whom, \"stack\": the languages, libraries and versions \
it targets, \"level\": the reader level (beginner, intermediate or advanced), \"language\": the \
language the skill is written in, \"triggers\": 3-{MAX_TRIGGERS} short phrases a user or an agent \
would say when they need this skill, \"notes\": anything the author should double-check}}.\n\
Ground every field in the idea and the answers; do not invent a stack the user did not mention."
    );
    let mut user = format!(
        "Rough idea:\n{}\n\nInterview summary:\n{}\n\nAnswers:",
        idea.trim(),
        interview.summary
    );
    for q in &interview.questions {
        let answer = answers
            .iter()
            .find(|a| a.id == q.id)
            .map(|a| a.text.trim())
            .filter(|a| !a.is_empty())
            .unwrap_or("(no answer)");
        user.push_str(&format!("\n- [{}] {} => {}", q.id, q.question, answer));
    }
    if interview.questions.is_empty() {
        user.push_str("\n- (the interview needed no further questions)");
    }
    (system, user)
}

/// Parse the proposal reply: slugify the name, require a valid name and a purpose, default the
/// level and the language, de-duplicate triggers and cap them at `MAX_TRIGGERS`.
pub fn parse_proposal(reply: &str) -> Result<Proposal, String> {
    let value: serde_json::Value = serde_json::from_str(unfence(reply))
        .map_err(|e| format!("proposal reply is not JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or("proposal reply must be a JSON object")?;
    let name = slugify(&text_field(&value, "name"));
    skillgen_core::validate_name(&name)
        .map_err(|e| format!("the proposed name is not usable: {e}"))?;
    let purpose = text_field(&value, "purpose");
    if purpose.is_empty() {
        return Err("the proposal has no purpose".into());
    }
    let mut seen = HashSet::new();
    let triggers = object
        .get("triggers")
        .and_then(|t| t.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|t| t.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty() && seen.insert(normalized(t)))
        .take(MAX_TRIGGERS)
        .map(str::to_string)
        .collect();
    let or_default = |key: &str, fallback: &str| {
        let v = text_field(&value, key);
        if v.is_empty() {
            fallback.to_string()
        } else {
            v
        }
    };
    Ok(Proposal {
        name,
        purpose,
        stack: text_field(&value, "stack"),
        level: or_default("level", "intermediate"),
        language: or_default("language", "English"),
        triggers,
        notes: text_field(&value, "notes"),
    })
}

/// Lowercase kebab-case: ascii alphanumerics and single hyphens, no leading/trailing hyphen,
/// at most 64 characters. Anything else becomes a hyphen separator.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut last_was_hyphen = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_was_hyphen = false;
        } else if !out.is_empty() && !last_was_hyphen {
            out.push('-');
            last_was_hyphen = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    let cut = &trimmed[..trimmed.len().min(64)];
    cut.trim_end_matches('-').to_string()
}

/// Short human summary of a proposal for the review screen.
pub fn guided_prefs_text(p: &Proposal) -> String {
    let triggers = if p.triggers.is_empty() {
        "(none)".to_string()
    } else {
        p.triggers.join(", ")
    };
    format!(
        "Name: {}\nPurpose: {}\nTriggers: {}\nStack: {}\nLevel: {}\nLanguage: {}",
        p.name, p.purpose, triggers, p.stack, p.level, p.language
    )
}

/// Ask for the interview. An empty idea is an error before any model call. No retries; the
/// asker's error is returned untouched.
pub fn run_interview(
    idea: &str,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<Interview, String> {
    let (system, user) = interview_prompt(required_idea(idea)?);
    parse_interview(&ask(&system, &user)?)
}

/// Ask for the proposal. An empty idea is an error before any model call. No retries; the
/// asker's error is returned untouched.
pub fn run_proposal(
    idea: &str,
    interview: &Interview,
    answers: &[Answer],
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<Proposal, String> {
    let (system, user) = proposal_prompt(required_idea(idea)?, interview, answers);
    parse_proposal(&ask(&system, &user)?)
}

/// A rough idea is required: the interview has nothing to start from otherwise.
fn required_idea(idea: &str) -> Result<&str, String> {
    let idea = idea.trim();
    if idea.is_empty() {
        Err("the idea must not be empty".into())
    } else {
        Ok(idea)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn empty_interview() -> Interview {
        Interview {
            summary: "A skill that builds CLIs.".into(),
            questions: vec![],
        }
    }

    #[test]
    fn interview_prompt_carries_the_idea_the_json_contract_and_the_cap() {
        let (system, user) = interview_prompt("a skill for rust CLIs");
        assert!(user.contains("a skill for rust CLIs"), "{user}");
        assert!(system.contains("JSON"), "{system}");
        assert!(
            system.contains("summary") && system.contains("questions"),
            "{system}"
        );
        assert!(
            system.contains("suggestions") && system.contains("\"why\""),
            "{system}"
        );
        assert!(
            system.contains(&MAX_QUESTIONS.to_string())
                && system.to_lowercase().contains("question"),
            "{system}"
        );
        for topic in ["audience", "stack", "trigger", "refuse", "output"] {
            assert!(
                system.to_lowercase().contains(topic),
                "system lacks '{topic}': {system}"
            );
        }
    }

    #[test]
    fn parse_interview_tolerates_a_fence_and_trims_fields() {
        let reply = "```json\n{\"summary\":\"  Build CLIs  \",\"questions\":[{\"id\":\"audience\",\"question\":\"  Who is it for?  \",\"why\":\" level differs \",\"suggestions\":[\" juniors \",\"\"]}]}\n```";
        let got = parse_interview(reply).unwrap();
        assert_eq!(got.summary, "Build CLIs");
        assert_eq!(
            got.questions,
            vec![Question {
                id: "audience".into(),
                question: "Who is it for?".into(),
                why: "level differs".into(),
                suggestions: vec!["juniors".into()],
            }]
        );
    }

    #[test]
    fn parse_interview_drops_empty_questions_and_dedups_by_normalised_text() {
        let reply = r#"{"summary":"s","questions":[
            {"id":"a","question":"Who is it for?","why":"w"},
            {"id":"b","question":"  who   IS it for?  ","why":"w2"},
            {"id":"c","question":"   ","why":"w3"},
            {"question":"Which stack?","why":"w4"}
        ]}"#;
        let got = parse_interview(reply).unwrap();
        assert_eq!(got.questions.len(), 2);
        assert_eq!(got.questions[0].question, "Who is it for?");
        assert_eq!(got.questions[1].question, "Which stack?");
        // The kept duplicate keeps its id; the id-less question gets the next free one.
        assert_eq!(got.questions[0].id, "a");
        assert_eq!(got.questions[1].id, "q1");
    }

    #[test]
    fn parse_interview_assigns_ids_when_missing_or_duplicated() {
        let reply = r#"{"summary":"s","questions":[
            {"question":"one","why":"w"},
            {"id":"dup","question":"two","why":"w"},
            {"id":"dup","question":"three","why":"w"},
            {"id":"","question":"four","why":"w"}
        ]}"#;
        let ids: Vec<String> = parse_interview(reply)
            .unwrap()
            .questions
            .into_iter()
            .map(|q| q.id)
            .collect();
        assert_eq!(ids, ["q1", "dup", "q2", "q3"]);
    }

    #[test]
    fn parse_interview_caps_at_five_questions() {
        let items: Vec<String> = (0..8)
            .map(|i| format!(r#"{{"question":"q{i}","why":"w"}}"#))
            .collect();
        let reply = format!(r#"{{"summary":"s","questions":[{}]}}"#, items.join(","));
        let got = parse_interview(&reply).unwrap();
        assert_eq!(got.questions.len(), MAX_QUESTIONS);
        let ids: Vec<String> = got.questions.into_iter().map(|q| q.id).collect();
        assert_eq!(ids, ["q1", "q2", "q3", "q4", "q5"]);
    }

    #[test]
    fn parse_interview_accepts_no_questions_and_rejects_non_json() {
        for reply in [
            r#"{"summary":"nothing more needed","questions":[]}"#,
            r#"{"summary":"nothing more needed"}"#,
        ] {
            let got = parse_interview(reply).unwrap();
            assert_eq!(got.summary, "nothing more needed");
            assert!(got.questions.is_empty(), "{got:?}");
        }
        assert!(parse_interview("garbage").is_err());
        assert!(parse_interview(r#"["not","an","object"]"#).is_err());
        assert!(parse_interview(r#""just a string""#).is_err());
    }

    #[test]
    fn slugify_table() {
        assert_eq!(slugify("Rust CLI args!"), "rust-cli-args");
        assert_eq!(slugify("  Café Ñandú  "), "caf-and");
        assert_eq!(slugify("a--b"), "a-b");
        assert_eq!(slugify("---x---"), "x");
        assert_eq!(slugify(""), "");
        assert_eq!(slugify("!!!"), "");
        assert_eq!(slugify(&"A".repeat(80)), "a".repeat(64));
        // The truncated result never ends with a hyphen.
        assert_eq!(slugify(&format!("{} b", "a".repeat(64))), "a".repeat(64));
    }

    #[test]
    fn parse_proposal_slugs_the_name_and_fills_defaults() {
        let reply = "```json\n{\"name\":\"Rust CLI Args!\",\"purpose\":\"  Build CLIs  \",\"stack\":\" Rust 1.82, clap 4 \",\"level\":\"\",\"language\":\"\",\"triggers\":[\" create a cli \",\"add args\"],\"notes\":\" n \",\"extra\":42}\n```";
        assert_eq!(
            parse_proposal(reply).unwrap(),
            Proposal {
                name: "rust-cli-args".into(),
                purpose: "Build CLIs".into(),
                stack: "Rust 1.82, clap 4".into(),
                level: "intermediate".into(),
                language: "English".into(),
                triggers: vec!["create a cli".into(), "add args".into()],
                notes: "n".into(),
            }
        );
    }

    #[test]
    fn parse_proposal_dedups_and_caps_triggers() {
        let triggers: Vec<String> = (0..9).map(|i| format!("\"trigger {i}\"")).collect();
        let reply = format!(
            r#"{{"name":"n","purpose":"p","triggers":["create a cli","CREATE  a CLI"," ",{}]}}"#,
            triggers.join(",")
        );
        let got = parse_proposal(&reply).unwrap();
        assert_eq!(got.triggers.len(), MAX_TRIGGERS);
        assert_eq!(got.triggers[0], "create a cli");
        assert_eq!(got.triggers[1], "trigger 0");
    }

    #[test]
    fn parse_proposal_rejects_bad_names_missing_purpose_and_non_json() {
        assert!(parse_proposal(r#"{"name":"!!!","purpose":"p","triggers":["t"]}"#).is_err());
        assert!(parse_proposal(r#"{"name":"ok","purpose":"   ","triggers":["t"]}"#).is_err());
        assert!(parse_proposal(r#"{"name":"ok","triggers":["t"]}"#).is_err());
        assert!(parse_proposal("not json").is_err());
        assert!(parse_proposal("[1,2]").is_err());
        // A name longer than 64 is truncated by slugify and then accepted.
        let long = "a".repeat(100);
        let got = parse_proposal(&format!(r#"{{"name":"{long}","purpose":"p"}}"#));
        assert_eq!(got.unwrap().name, "a".repeat(64));
    }

    #[test]
    fn proposal_prompt_carries_the_idea_interview_and_answers() {
        let interview = Interview {
            summary: "Builds rust CLIs".into(),
            questions: vec![Question {
                id: "q1".into(),
                question: "Who is it for?".into(),
                why: "level differs".into(),
                suggestions: vec!["juniors".into()],
            }],
        };
        let answers = vec![Answer {
            id: "q1".into(),
            text: "senior devs".into(),
        }];
        let (system, user) = proposal_prompt("a cli skill", &interview, &answers);
        assert!(user.contains("a cli skill"), "{user}");
        assert!(user.contains("Builds rust CLIs"), "{user}");
        assert!(user.contains("Who is it for?"), "{user}");
        assert!(user.contains("senior devs"), "{user}");
        assert!(system.contains("JSON"), "{system}");
        for key in [
            "name", "purpose", "stack", "level", "language", "triggers", "notes",
        ] {
            assert!(
                system.contains(&format!("\"{key}\"")),
                "system lacks {key}: {system}"
            );
        }
        assert!(system.contains("kebab-case"), "{system}");
        assert!(
            system.contains(&MAX_TRIGGERS.to_string()),
            "system states the trigger cap: {system}"
        );
    }

    #[test]
    fn guided_prefs_text_summarises_every_field() {
        let p = Proposal {
            name: "rust-cli-args".into(),
            purpose: "Build CLIs with clap".into(),
            stack: "Rust 1.82".into(),
            level: "senior".into(),
            language: "Spanish".into(),
            triggers: vec!["create a cli".into(), "add args".into()],
            notes: "notes".into(),
        };
        let text = guided_prefs_text(&p);
        for part in [
            "rust-cli-args",
            "Build CLIs with clap",
            "Rust 1.82",
            "senior",
            "Spanish",
            "create a cli",
            "add args",
        ] {
            assert!(text.contains(part), "text lacks '{part}': {text}");
        }
    }

    #[test]
    fn wrappers_never_call_the_asker_for_an_empty_idea() {
        let calls = RefCell::new(0);
        let ask = |_: &str, _: &str| {
            *calls.borrow_mut() += 1;
            Ok("{}".into())
        };
        for idea in ["", "   ", "\n\t"] {
            assert!(run_interview(idea, ask).is_err());
            assert!(run_proposal(idea, &empty_interview(), &[], ask).is_err());
        }
        assert_eq!(*calls.borrow(), 0);
    }

    #[test]
    fn wrappers_parse_the_reply_and_propagate_the_asker_error() {
        let interview = run_interview("an idea", |_, _| {
            Ok(r#"{"summary":"s","questions":[{"question":"q","why":"w"}]}"#.into())
        })
        .unwrap();
        assert_eq!(interview.questions.len(), 1);

        let proposal = run_proposal("an idea", &interview, &[], |_, _| {
            Ok(r#"{"name":"n-1","purpose":"p"}"#.into())
        })
        .unwrap();
        assert_eq!(proposal.name, "n-1");
        assert_eq!(proposal.level, "intermediate");

        assert_eq!(
            run_interview("an idea", |_, _| Err("boom".into())).unwrap_err(),
            "boom"
        );
        assert_eq!(
            run_proposal("an idea", &interview, &[], |_, _| Err("down".into())).unwrap_err(),
            "down"
        );
        // A reply that is not valid JSON surfaces the parse error, not a panic.
        assert!(run_interview("an idea", |_, _| Ok("nope".into())).is_err());
    }
}
