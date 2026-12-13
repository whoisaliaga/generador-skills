//! Missing market topics (S8): a REPORT of what the market treats as important that the skill
//! does not cover yet. Web search is the only market input, and every suggestion must cite a URL
//! that came back from that search. Nothing here edits or writes a skill.
use crate::web::MAX_HITS;
use skillgen_core::Skill;
use skillgen_research::{Hit, WebSearch};

/// At most this many suggestions are kept per run.
pub const MAX_TOPICS: usize = 5;
/// The skill body is cut to this many characters in the prompt.
pub const MAX_BODY_CHARS: usize = 6000;
/// Each hit's content is cut to this many characters in the prompt.
pub const MAX_HIT_CHARS: usize = 800;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicSuggestion {
    pub title: String,
    pub why: String,
    /// Exactly one of the search hit URLs.
    pub evidence_url: String,
}

fn clip(text: &str, max: usize) -> &str {
    let t = text.trim();
    match t.char_indices().nth(max) {
        Some((i, _)) => &t[..i],
        None => t,
    }
}

/// Deterministic query: `"{name} {first 80 chars of description} best practices 2026"`.
pub fn topics_query(skill: &Skill) -> String {
    format!(
        "{} {} best practices 2026",
        skill.name,
        clip(&skill.description, 80)
    )
}

/// System and user prompt asking for at most `MAX_TOPICS` uncovered topics as a JSON array.
pub fn build_topics_prompt(skill: &Skill, hits: &[Hit]) -> (String, String) {
    let system = format!(
        "You compare a technical skill document with current web search results. Propose at most \
{MAX_TOPICS} topics that the skill does not already cover and that a current reader needs, each with a \
one-line reason. Pair each topic with exactly one URL taken from the numbered sources below, copied \
exactly; never cite any other URL. Reply with ONLY a JSON array (no prose) of objects \
{{\"title\": short topic name, \"why\": one-line reason, \"evidence_url\": the source url}}. \
If the sources show nothing new, reply with []."
    );
    let mut user = format!(
        "Skill `{}`:\n\n{}\n\nSearch results:\n",
        skill.name,
        clip(&skill.body, MAX_BODY_CHARS)
    );
    for (i, h) in hits.iter().enumerate() {
        user.push_str(&format!(
            "[{}] {}\nurl: {}\n{}\n\n",
            i + 1,
            h.title,
            h.url,
            clip(&h.content, MAX_HIT_CHARS)
        ));
    }
    (system, user)
}

/// Parse the model reply against the hits. Entries citing a URL that is not exactly one of the
/// hit URLs, or with an empty title or reason, are dropped; duplicates (url + title) are dropped;
/// at most `MAX_TOPICS` are kept. Non-JSON or non-array replies are an error.
pub fn parse_topics(reply: &str, hits: &[Hit]) -> Result<Vec<TopicSuggestion>, String> {
    let mut text = reply.trim();
    if text.starts_with("```") {
        text = text.split_once('\n').map_or("", |(_, rest)| rest);
        text = text.trim_end().strip_suffix("```").unwrap_or(text);
    }
    let v: serde_json::Value = serde_json::from_str(text.trim())
        .map_err(|_| "topics reply is not valid JSON".to_string())?;
    let items = v.as_array().ok_or("topics reply must be a JSON array")?;
    let field = |i: &serde_json::Value, k: &str| {
        i.get(k)
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
    };
    let mut out: Vec<TopicSuggestion> = Vec::new();
    for i in items {
        if out.len() == MAX_TOPICS {
            break;
        }
        let (Some(title), Some(why), Some(url)) =
            (field(i, "title"), field(i, "why"), field(i, "evidence_url"))
        else {
            continue;
        };
        // Only a URL that came back from the search counts; an invented page is dropped.
        if !hits.iter().any(|h| h.url == url) {
            continue;
        }
        if out
            .iter()
            .any(|t| t.evidence_url == url && t.title == title)
        {
            continue;
        }
        out.push(TopicSuggestion {
            title,
            why,
            evidence_url: url,
        });
    }
    Ok(out)
}

/// Search the web for the skill's subject, then ask the model for uncovered topics.
/// Search errors, no hits, model errors and bad replies are errors; nothing is ever written.
pub fn suggest_topics(
    skill: &Skill,
    search: &dyn WebSearch,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<Vec<TopicSuggestion>, String> {
    let hits = search
        .search(&topics_query(skill), MAX_HITS)
        .map_err(|e| format!("web search failed: {e}"))?;
    if hits.is_empty() {
        return Err("web search returned no results".into());
    }
    let (system, user) = build_topics_prompt(skill, &hits);
    let reply = ask(&system, &user).map_err(|e| format!("model call failed: {e}"))?;
    parse_topics(&reply, &hits)
}

/// Count line shown under the review title and at the end of `skillgen suggest`.
pub fn suggest_from_analysis(count: usize) -> String {
    match count {
        0 => "Suggestions: none".into(),
        1 => "Suggestions: 1 topic".into(),
        n => format!("Suggestions: {n} topics"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_research::ResearchError;
    use std::cell::{Cell, RefCell};

    fn skill() -> Skill {
        Skill::new(
            "rust-cli",
            "Build command line tools in Rust with clap",
            "Use clap 4 for args.\n\nPrint errors with anyhow.",
        )
        .unwrap()
    }
    fn hit(n: usize) -> Hit {
        Hit {
            title: format!("Page {n}"),
            url: format!("https://hit.test/{n}"),
            content: format!("content of page {n}"),
            score: None,
        }
    }
    fn hits() -> Vec<Hit> {
        (1..=3).map(hit).collect()
    }

    struct FakeSearch {
        out: Result<Vec<Hit>, u16>,
        queries: RefCell<Vec<(String, usize)>>,
    }
    impl FakeSearch {
        fn ok(h: Vec<Hit>) -> Self {
            Self {
                out: Ok(h),
                queries: RefCell::new(vec![]),
            }
        }
    }
    impl WebSearch for FakeSearch {
        fn search(&self, query: &str, max_results: usize) -> Result<Vec<Hit>, ResearchError> {
            self.queries.borrow_mut().push((query.into(), max_results));
            match &self.out {
                Ok(h) => Ok(h.clone()),
                Err(s) => Err(ResearchError::Http {
                    status: *s,
                    url: "http://127.0.0.1/search".into(),
                }),
            }
        }
    }

    fn topic(title: &str, why: &str, url: &str) -> TopicSuggestion {
        TopicSuggestion {
            title: title.into(),
            why: why.into(),
            evidence_url: url.into(),
        }
    }

    #[test]
    fn query_is_deterministic_and_uses_80_chars_of_description() {
        assert_eq!(
            topics_query(&skill()),
            "rust-cli Build command line tools in Rust with clap best practices 2026"
        );
        let long = Skill::new("a", "x".repeat(200), "b").unwrap();
        assert_eq!(
            topics_query(&long),
            format!("a {} best practices 2026", "x".repeat(80))
        );
    }

    #[test]
    fn prompt_has_rules_body_and_numbered_hits() {
        let (system, user) = build_topics_prompt(&skill(), &hits());
        for needle in [
            "at most 5",
            "not already cover",
            "JSON array",
            "\"title\"",
            "\"why\"",
            "\"evidence_url\"",
            "exactly one URL",
        ] {
            assert!(system.contains(needle), "system lacks {needle}:\n{system}");
        }
        for needle in [
            "Use clap 4 for args.",
            "Print errors with anyhow.",
            "[1] Page 1",
            "url: https://hit.test/1",
            "content of page 1",
            "[3] Page 3",
            "https://hit.test/3",
        ] {
            assert!(user.contains(needle), "user lacks {needle}:\n{user}");
        }
    }

    #[test]
    fn prompt_truncates_body_and_hit_content() {
        let big = Skill::new("a", "d", format!("{}TAILBODY", "b".repeat(MAX_BODY_CHARS))).unwrap();
        let mut h = hit(1);
        h.content = format!("{}TAILHIT", "ñ".repeat(MAX_HIT_CHARS));
        let (_, user) = build_topics_prompt(&big, &[h]);
        assert!(user.contains(&"b".repeat(MAX_BODY_CHARS)) && !user.contains("TAILBODY"));
        assert!(user.contains(&"ñ".repeat(MAX_HIT_CHARS)) && !user.contains("TAILHIT"));
    }

    #[test]
    fn happy_path_searches_once_and_keeps_cited_topics() {
        let s = FakeSearch::ok(hits());
        let seen = RefCell::new(String::new());
        let out = suggest_topics(&skill(), &s, |_, u| {
            *seen.borrow_mut() = u.to_string();
            Ok(r#"[{"title":"Error handling with thiserror","why":"libraries prefer typed errors","evidence_url":"https://hit.test/2"},
                   {"title":" Shell completions ","why":"users expect them","evidence_url":"https://hit.test/1"}]"#.into())
        })
        .unwrap();
        assert_eq!(
            out,
            vec![
                topic(
                    "Error handling with thiserror",
                    "libraries prefer typed errors",
                    "https://hit.test/2"
                ),
                topic(
                    "Shell completions",
                    "users expect them",
                    "https://hit.test/1"
                ),
            ]
        );
        assert_eq!(
            *s.queries.borrow(),
            vec![(topics_query(&skill()), MAX_HITS)]
        );
        assert!(seen.borrow().contains("https://hit.test/3"));
    }

    #[test]
    fn invented_near_miss_missing_url_and_empty_fields_are_dropped() {
        let reply = r#"[
            {"title":"Invented","why":"w","evidence_url":"https://made.up/page"},
            {"title":"Near miss","why":"w","evidence_url":"https://hit.test/1/"},
            {"title":"No url","why":"w"},
            {"title":"","why":"w","evidence_url":"https://hit.test/1"},
            {"title":"No why","why":"  ","evidence_url":"https://hit.test/1"},
            {"title":"Real","why":"w","evidence_url":"https://hit.test/3"}
        ]"#;
        let out = suggest_topics(&skill(), &FakeSearch::ok(hits()), move |_, _| {
            Ok(reply.into())
        })
        .unwrap();
        assert_eq!(out, vec![topic("Real", "w", "https://hit.test/3")]);
        let only_invented =
            r#"[{"title":"Invented","why":"w","evidence_url":"https://made.up/page"}]"#;
        assert_eq!(
            suggest_topics(&skill(), &FakeSearch::ok(hits()), move |_, _| Ok(
                only_invented.into()
            ))
            .unwrap(),
            vec![]
        );
    }

    #[test]
    fn duplicates_by_url_and_title_are_dropped() {
        let reply = r#"[
            {"title":"A","why":"first","evidence_url":"https://hit.test/1"},
            {"title":"A","why":"again","evidence_url":"https://hit.test/1"},
            {"title":"A","why":"other page","evidence_url":"https://hit.test/2"},
            {"title":"B","why":"same page","evidence_url":"https://hit.test/1"}
        ]"#;
        let out = parse_topics(reply, &hits()).unwrap();
        assert_eq!(
            out,
            vec![
                topic("A", "first", "https://hit.test/1"),
                topic("A", "other page", "https://hit.test/2"),
                topic("B", "same page", "https://hit.test/1"),
            ]
        );
    }

    #[test]
    fn at_most_five_are_kept() {
        let items: Vec<String> = (1..=8)
            .map(|i| format!(r#"{{"title":"T{i}","why":"w","evidence_url":"https://hit.test/1"}}"#))
            .collect();
        let out = parse_topics(&format!("[{}]", items.join(",")), &hits()).unwrap();
        assert_eq!(out.len(), MAX_TOPICS);
        assert_eq!(out[4].title, "T5");
    }

    #[test]
    fn fenced_json_is_accepted() {
        let reply = "```json\n[{\"title\":\"A\",\"why\":\"w\",\"evidence_url\":\"https://hit.test/1\"}]\n```";
        assert_eq!(
            parse_topics(reply, &hits()).unwrap(),
            vec![topic("A", "w", "https://hit.test/1")]
        );
        assert_eq!(parse_topics("[]", &hits()).unwrap(), vec![]);
    }

    #[test]
    fn non_json_or_non_array_is_an_error() {
        for bad in ["not json", "", r#"{"title":"A"}"#, "\"text\""] {
            let e = suggest_topics(
                &skill(),
                &FakeSearch::ok(hits()),
                move |_, _| Ok(bad.into()),
            )
            .unwrap_err();
            assert!(e.contains("JSON"), "{bad}: {e}");
        }
    }

    #[test]
    fn asker_error_is_an_error() {
        let e = suggest_topics(&skill(), &FakeSearch::ok(hits()), |_, _| {
            Err("model down".into())
        })
        .unwrap_err();
        assert!(e.contains("model down"), "{e}");
    }

    #[test]
    fn search_error_and_empty_hits_are_errors_without_asking_the_model() {
        let called = Cell::new(false);
        let never = |_: &str, _: &str| -> Result<String, String> {
            called.set(true);
            Ok("[]".into())
        };
        let failing = FakeSearch {
            out: Err(401),
            queries: RefCell::new(vec![]),
        };
        let e = suggest_topics(&skill(), &failing, never).unwrap_err();
        assert!(e.contains("web search failed") && e.contains("401"), "{e}");
        let e = suggest_topics(&skill(), &FakeSearch::ok(vec![]), never).unwrap_err();
        assert!(e.contains("no results"), "{e}");
        assert!(!called.get(), "the model is never asked without hits");
    }

    #[test]
    fn count_line_wording() {
        assert_eq!(suggest_from_analysis(0), "Suggestions: none");
        assert_eq!(suggest_from_analysis(1), "Suggestions: 1 topic");
        assert_eq!(suggest_from_analysis(3), "Suggestions: 3 topics");
    }
}
