//! Update mode, web fallback: search the web for a claim the registries cannot verify and let
//! the model judge it against the numbered hits. The evidence URL must be one of the hit URLs;
//! anything else is unverified, so a source is never invented.
use crate::{Claim, Verdict};
use skillgen_research::{Hit, WebSearch};

/// Claim registry for facts no package registry covers; only the web search can check them.
pub const WEB: &str = "web";
/// At most this many claims are searched per update run (each search spends 1 Tavily credit).
pub const MAX_WEB_CLAIMS: usize = 8;
/// Hits requested per search.
pub const MAX_HITS: usize = 5;
/// Verdict reason for a `web` claim when no web search is configured.
pub const WEB_NOT_CONFIGURED: &str =
    "needs web search, which is not configured (set TAVILY_API_KEY)";

/// Deterministic query: the claim text for `web` claims, `"{subject} latest version"` otherwise.
pub fn web_query(claim: &Claim) -> String {
    if claim.registry == WEB {
        claim.text.clone()
    } else {
        format!("{} latest version", claim.subject)
    }
}

/// System and user prompt asking for one JSON verdict about `claim` based only on `hits`.
pub fn build_judge_prompt(claim: &Claim, hits: &[Hit]) -> (String, String) {
    let system = "You check one claim from a technical skill document against web search results. \
 Use ONLY the numbered results below; do not rely on memory. Reply with ONLY a JSON object, no prose: \
 {\"status\": \"current\" | \"outdated\" | \"unknown\", \"latest\": the current version or fact when \
 outdated, \"evidence_url\": the url of the one result that supports your answer, copied exactly from \
 the list, \"reason\": one line}. Use \"unknown\" when the results do not clearly settle the claim."
        .to_string();
    let mut user = format!(
        "Claim: {}\nSubject: {} ({})\nStated: {}\n\nSearch results:\n",
        claim.text, claim.subject, claim.registry, claim.stated_version
    );
    for (i, h) in hits.iter().enumerate() {
        user.push_str(&format!(
            "[{}] {}\nurl: {}\n{}\n\n",
            i + 1,
            h.title,
            h.url,
            h.content
        ));
    }
    (system, user)
}

fn unverified(reason: impl Into<String>) -> Verdict {
    Verdict::Unverified {
        reason: reason.into(),
    }
}

/// Map the model reply to a verdict. Never panics; every failure is `Unverified` with a reason.
pub fn parse_judgement(reply: &str, hits: &[Hit]) -> Verdict {
    let mut text = reply.trim();
    if text.starts_with("```") {
        text = text.split_once('\n').map_or("", |(_, rest)| rest);
        text = text.trim_end().strip_suffix("```").unwrap_or(text);
    }
    let v: serde_json::Value = match serde_json::from_str(text.trim()) {
        Ok(v) => v,
        Err(_) => return unverified("web check: model reply is not valid JSON"),
    };
    if !v.is_object() {
        return unverified("web check: model reply is not a JSON object");
    }
    let field = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|x| !x.is_empty())
    };
    let reason = field("reason").unwrap_or("no reason given");
    let status = field("status").unwrap_or("");
    if status == "unknown" {
        return unverified(format!("web search inconclusive: {reason}"));
    }
    if status != "current" && status != "outdated" {
        return unverified(format!("web check: unexpected status '{status}'"));
    }
    let Some(url) = field("evidence_url") else {
        return unverified("web check: model gave no evidence URL");
    };
    let Some(hit) = hits.iter().find(|h| h.url == url) else {
        return unverified("web check: evidence URL is not one of the search results");
    };
    let source_url = hit.url.clone();
    if status == "current" {
        return Verdict::Current { source_url };
    }
    match field("latest") {
        None => unverified("web check: outdated without a latest value"),
        Some(latest) => Verdict::Outdated {
            latest: latest.to_string(),
            source_url,
            note: Some(reason.to_string()),
        },
    }
}

pub fn verify_with_web(
    claim: &Claim,
    search: &dyn WebSearch,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Verdict {
    let hits = match search.search(&web_query(claim), MAX_HITS) {
        Ok(h) => h,
        Err(e) => return unverified(format!("web search failed: {e}")),
    };
    if hits.is_empty() {
        return unverified("web search returned no results");
    }
    let (system, user) = build_judge_prompt(claim, &hits);
    match ask(&system, &user) {
        Ok(reply) => parse_judgement(&reply, &hits),
        Err(e) => unverified(format!("web check: model call failed: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_research::ResearchError;
    use std::cell::RefCell;

    fn claim(registry: &str) -> Claim {
        Claim {
            text: "Use clap 3 for args.".into(),
            registry: registry.into(),
            subject: "clap".into(),
            stated_version: "3".into(),
        }
    }
    fn web_claim() -> Claim {
        Claim {
            text: "Format with black, the standard Python formatter.".into(),
            registry: WEB.into(),
            subject: "python formatter".into(),
            stated_version: "black".into(),
        }
    }
    fn hits() -> Vec<Hit> {
        vec![
            Hit {
                title: "Clap releases".into(),
                url: "https://github.com/clap-rs/clap/releases".into(),
                content: "clap 4.6.10 is out".into(),
                score: Some(0.9),
            },
            Hit {
                title: "Docs".into(),
                url: "https://docs.rs/clap".into(),
                content: "clap 4 docs".into(),
                score: None,
            },
        ]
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
        fn failing(status: u16) -> Self {
            Self {
                out: Err(status),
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

    fn reply(r: &'static str) -> impl Fn(&str, &str) -> Result<String, String> {
        move |_, _| Ok(r.to_string())
    }
    fn reason_of(v: &Verdict) -> &str {
        match v {
            Verdict::Unverified { reason } => reason,
            other => panic!("expected unverified, got {other:?}"),
        }
    }

    #[test]
    fn query_is_deterministic() {
        assert_eq!(web_query(&claim("crates.io")), "clap latest version");
        assert_eq!(
            web_query(&web_claim()),
            "Format with black, the standard Python formatter."
        );
    }

    #[test]
    fn prompt_numbers_hits_and_demands_json_with_a_given_url() {
        let (system, user) = build_judge_prompt(&claim("crates.io"), &hits());
        assert!(
            system.contains("JSON") && system.contains("evidence_url"),
            "{system}"
        );
        assert!(
            !system.contains("extract"),
            "must not look like the extraction prompt"
        );
        for needle in [
            "Use clap 3 for args.",
            "[1] Clap releases",
            "https://github.com/clap-rs/clap/releases",
            "clap 4.6.10 is out",
            "[2] Docs",
            "https://docs.rs/clap",
        ] {
            assert!(user.contains(needle), "user prompt lacks {needle}:\n{user}");
        }
    }

    #[test]
    fn current_maps_to_current_with_the_hit_url() {
        let s = FakeSearch::ok(hits());
        let seen = RefCell::new(String::new());
        let v = verify_with_web(&claim("crates.io"), &s, |_, u| {
            *seen.borrow_mut() = u.to_string();
            Ok(r#"{"status":"current","evidence_url":"https://docs.rs/clap","reason":"docs show 3"}"#.into())
        });
        assert_eq!(
            v,
            Verdict::Current {
                source_url: "https://docs.rs/clap".into()
            }
        );
        assert_eq!(
            *s.queries.borrow(),
            vec![("clap latest version".to_string(), MAX_HITS)]
        );
        assert!(seen.borrow().contains("https://docs.rs/clap"));
    }

    #[test]
    fn outdated_with_a_hit_url_carries_latest_url_and_reason() {
        let s = FakeSearch::ok(hits());
        let v = verify_with_web(
            &web_claim(),
            &s,
            reply(
                r#"{"status":"outdated","latest":"ruff","evidence_url":"https://github.com/clap-rs/clap/releases","reason":"ruff replaced black"}"#,
            ),
        );
        assert_eq!(
            v,
            Verdict::Outdated {
                latest: "ruff".into(),
                source_url: "https://github.com/clap-rs/clap/releases".into(),
                note: Some("ruff replaced black".into())
            }
        );
        assert_eq!(s.queries.borrow()[0].0, web_claim().text);
    }

    #[test]
    fn invented_or_missing_url_is_never_accepted() {
        let s = FakeSearch::ok(hits());
        let v = verify_with_web(
            &claim("crates.io"),
            &s,
            reply(
                r#"{"status":"outdated","latest":"4.6.10","evidence_url":"https://made.up/clap","reason":"r"}"#,
            ),
        );
        assert!(
            reason_of(&v).contains("not one of the search results"),
            "{v:?}"
        );
        let v = verify_with_web(
            &claim("crates.io"),
            &s,
            reply(r#"{"status":"current","reason":"r"}"#),
        );
        assert!(!reason_of(&v).is_empty());
        // near-miss (trailing slash) is not an exact match
        let v = verify_with_web(
            &claim("crates.io"),
            &s,
            reply(r#"{"status":"current","evidence_url":"https://docs.rs/clap/"}"#),
        );
        assert!(
            reason_of(&v).contains("not one of the search results"),
            "{v:?}"
        );
    }

    #[test]
    fn outdated_without_latest_is_unverified() {
        let s = FakeSearch::ok(hits());
        for r in [
            r#"{"status":"outdated","evidence_url":"https://docs.rs/clap","reason":"r"}"#,
            r#"{"status":"outdated","latest":"  ","evidence_url":"https://docs.rs/clap","reason":"r"}"#,
        ] {
            let v = verify_with_web(&claim("crates.io"), &s, move |_, _| Ok(r.to_string()));
            assert!(reason_of(&v).contains("latest"), "{v:?}");
        }
    }

    #[test]
    fn unknown_status_is_unverified_with_the_model_reason() {
        let s = FakeSearch::ok(hits());
        let v = verify_with_web(
            &claim("crates.io"),
            &s,
            reply(r#"{"status":"unknown","reason":"results do not mention clap 3"}"#),
        );
        assert!(
            reason_of(&v).contains("results do not mention clap 3"),
            "{v:?}"
        );
        let v = verify_with_web(
            &claim("crates.io"),
            &s,
            reply(r#"{"status":"maybe","evidence_url":"https://docs.rs/clap"}"#),
        );
        assert!(!reason_of(&v).is_empty());
    }

    #[test]
    fn invalid_json_is_unverified_and_fenced_json_is_accepted() {
        let s = FakeSearch::ok(hits());
        for bad in ["not json", "[]", ""] {
            let v = verify_with_web(&claim("crates.io"), &s, move |_, _| Ok(bad.to_string()));
            assert!(
                reason_of(&v).contains("not valid JSON") || reason_of(&v).contains("JSON object"),
                "{bad}: {v:?}"
            );
        }
        let v = verify_with_web(
            &claim("crates.io"),
            &s,
            reply(
                "```json\n{\"status\":\"current\",\"evidence_url\":\"https://docs.rs/clap\"}\n```",
            ),
        );
        assert_eq!(
            v,
            Verdict::Current {
                source_url: "https://docs.rs/clap".into()
            }
        );
    }

    #[test]
    fn search_error_and_no_hits_are_unverified_without_asking_the_model() {
        let never =
            |_: &str, _: &str| -> Result<String, String> { panic!("model must not be called") };
        let v = verify_with_web(&claim("crates.io"), &FakeSearch::failing(401), never);
        assert!(
            reason_of(&v).contains("web search failed") && reason_of(&v).contains("401"),
            "{v:?}"
        );
        let v = verify_with_web(&claim("crates.io"), &FakeSearch::ok(vec![]), never);
        assert!(reason_of(&v).contains("no results"), "{v:?}");
    }

    #[test]
    fn asker_error_is_unverified() {
        let v = verify_with_web(&claim("crates.io"), &FakeSearch::ok(hits()), |_, _| {
            Err("model down".into())
        });
        assert!(reason_of(&v).contains("model down"), "{v:?}");
    }
}
