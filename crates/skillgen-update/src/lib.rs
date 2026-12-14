//! Update mode, step 1: pull verifiable claims out of a skill and check them against sources.
//! Only version-like claims that a registry can confirm are checked. Anything else stays
//! untouched, and nothing is called outdated without a source URL.
use skillgen_core::Skill;
pub mod guide;
pub mod patch;
pub mod pipeline;
pub mod stale;
pub mod topics;
pub mod web;
pub use guide::{
    guided_prefs_text, interview_prompt, parse_interview, parse_proposal, proposal_prompt,
    run_interview, run_proposal, slugify, Answer, Interview, Proposal, Question,
};
pub use pipeline::{preview, run_update, run_update_with_web, UpdateItem};
pub use stale::{
    check_all, check_skill, claims_for, content_hash, due, notification_command, summary,
    CacheEntry, SkillStatus, StaleCache, StaleClaim, Summary, DEFAULT_INTERVAL_SECS,
};
pub use topics::{
    build_topics_prompt, suggest_from_analysis, suggest_topics, TopicSuggestion, MAX_TOPICS,
};
pub use web::{verify_with_web, MAX_WEB_CLAIMS, WEB};

use skillgen_research::{Finding, Source};

/// Registry names the LLM must use; they equal `Source::name()`.
pub const REGISTRIES: [&str; 5] = [
    "crates.io",
    "npm",
    "pypi",
    "github-releases",
    "endoflife.date",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// The sentence or fragment of the skill that states it, quoted verbatim.
    pub text: String,
    pub registry: String,
    pub subject: String,
    pub stated_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Current {
        source_url: String,
    },
    Outdated {
        latest: String,
        source_url: String,
        note: Option<String>,
    },
    Unverified {
        reason: String,
    },
}

/// System and user prompt asking for a JSON array of claims.
pub fn build_extraction_prompt(skill: &Skill) -> (String, String) {
    let system = format!(
        "You extract checkable claims from a technical skill document. A claim is a statement that \
names a specific package, library, framework or runtime together with a specific version.\n\
Reply with ONLY a JSON array (no prose). Each item: {{\"text\": the exact fragment of the document, \
\"registry\": one of {}, \"subject\": the package name (for github-releases use owner/repo, for \
endoflife.date use the product slug such as python), \"stated_version\": the version as written}}.\n\
Skip anything that is not a version claim and anything no listed registry can confirm. \
If there is none, reply with [].",
        REGISTRIES.join(", ")
    );
    let user = format!("Skill `{}`:\n\n{}", skill.name, skill.body);
    (system, user)
}

/// Parse the model reply. Tolerates a code fence; entries missing a field are skipped.
pub fn parse_claims(reply: &str) -> Result<Vec<Claim>, String> {
    let mut text = reply.trim();
    if text.starts_with("```") {
        text = text.split_once('\n').map_or("", |(_, rest)| rest);
        text = text.trim_end().strip_suffix("```").unwrap_or(text);
    }
    let v: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|e| format!("claims reply is not JSON: {e}"))?;
    let items = v.as_array().ok_or("claims reply must be a JSON array")?;
    let field = |i: &serde_json::Value, k: &str| {
        i.get(k)
            .and_then(|x| x.as_str())
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
    };
    Ok(items
        .iter()
        .filter_map(|i| {
            Some(Claim {
                text: field(i, "text")?,
                registry: field(i, "registry")?,
                subject: field(i, "subject")?,
                stated_version: field(i, "stated_version")?,
            })
        })
        .collect())
}

pub fn extract_claims(
    skill: &Skill,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<Vec<Claim>, String> {
    let (system, user) = build_extraction_prompt(skill);
    parse_claims(&ask(&system, &user)?)
}

/// Extraction prompt that also allows `web` claims: non-package facts only a web search can check.
pub fn build_extraction_prompt_with_web(skill: &Skill) -> (String, String) {
    let system = format!(
        "You extract checkable claims from a technical skill document. A claim is either a statement \
that names a specific package, library, framework or runtime together with a specific version, or \
another time-sensitive fact that may have changed (a recommended tool, a default, an API or command \
name, a deprecation) that no package registry covers.\n\
Reply with ONLY a JSON array (no prose). Each item: {{\"text\": the exact fragment of the document, \
\"registry\": one of {}, {WEB}, \"subject\": the package name (for github-releases use owner/repo, for \
endoflife.date use the product slug such as python; for {WEB} a short topic), \"stated_version\": the \
version as written (for {WEB}: the key fact as a short phrase)}}.\n\
Use {WEB} only for facts no listed registry can confirm. Skip opinions and anything not checkable. \
If there is none, reply with [].",
        REGISTRIES.join(", ")
    );
    let user = format!("Skill `{}`:\n\n{}", skill.name, skill.body);
    (system, user)
}

fn numeric_parts(v: &str) -> Option<Vec<u64>> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let parts: Option<Vec<u64>> = v.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

pub fn classify(claim: &Claim, finding: &Finding) -> Verdict {
    let unverified = |reason: &str| Verdict::Unverified {
        reason: reason.to_string(),
    };
    let (Some(stated), Some(latest)) = (
        numeric_parts(&claim.stated_version),
        numeric_parts(&finding.latest),
    ) else {
        return unverified("version is not numeric, cannot compare");
    };
    let n = stated.len().min(latest.len());
    if stated[..n] == latest[..n] && stated.len() <= latest.len() {
        Verdict::Current {
            source_url: finding.source_url.clone(),
        }
    } else if stated[..n] < latest[..n] {
        Verdict::Outdated {
            latest: finding.latest.clone(),
            source_url: finding.source_url.clone(),
            note: finding.note.clone(),
        }
    } else {
        unverified("stated version is newer than the latest known")
    }
}

pub fn verify_all(claims: &[Claim], sources: &[Box<dyn Source>]) -> Vec<(Claim, Verdict)> {
    claims
        .iter()
        .map(|c| {
            let verdict = match sources.iter().find(|s| s.name() == c.registry) {
                None if c.registry == WEB => Verdict::Unverified {
                    reason: web::WEB_NOT_CONFIGURED.into(),
                },
                None => Verdict::Unverified {
                    reason: format!("no source configured for '{}'", c.registry),
                },
                Some(src) => match src.lookup(&c.subject) {
                    Ok(Some(f)) => classify(c, &f),
                    Ok(None) => Verdict::Unverified {
                        reason: format!("{} does not know '{}'", src.name(), c.subject),
                    },
                    Err(e) => Verdict::Unverified {
                        reason: format!("{} lookup failed: {e}", src.name()),
                    },
                },
            };
            (c.clone(), verdict)
        })
        .collect()
}

#[cfg(test)]
impl Claim {
    fn tap_text(mut self, t: &str) -> Self {
        self.text = t.into();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_research::ResearchError;

    fn claim(registry: &str, subject: &str, v: &str) -> Claim {
        Claim {
            text: format!("use {subject} {v}"),
            registry: registry.into(),
            subject: subject.into(),
            stated_version: v.into(),
        }
    }
    fn finding(subject: &str, latest: &str) -> Finding {
        Finding {
            subject: subject.into(),
            latest: latest.into(),
            source_url: format!("https://x/{subject}"),
            note: Some("n".into()),
        }
    }

    #[test]
    fn prompt_carries_skill_and_allowed_registries() {
        let skill = Skill::new("rust-cli", "Build CLIs", "Use clap 3 for args.").unwrap();
        let (system, user) = build_extraction_prompt(&skill);
        for r in REGISTRIES {
            assert!(system.contains(r), "system lacks {r}");
        }
        assert!(system.contains("JSON"));
        assert!(user.contains("Use clap 3 for args."));
    }

    #[test]
    fn parses_claims_and_tolerates_fence() {
        let reply = "```json\n[{\"text\":\"use clap 3\",\"registry\":\"crates.io\",\"subject\":\"clap\",\"stated_version\":\"3\"}]\n```";
        assert_eq!(
            parse_claims(reply).unwrap(),
            vec![claim("crates.io", "clap", "3").tap_text("use clap 3")]
        );
    }

    #[test]
    fn parse_skips_incomplete_entries_and_rejects_non_arrays() {
        let reply = r#"[{"text":"a","registry":"npm","subject":"react","stated_version":"17"},{"text":"b","registry":"npm"}]"#;
        assert_eq!(parse_claims(reply).unwrap().len(), 1);
        assert!(parse_claims(r#"{"not":"array"}"#).is_err());
        assert!(parse_claims("garbage").is_err());
        assert_eq!(parse_claims("[]").unwrap(), vec![]);
    }

    #[test]
    fn extract_uses_the_injected_asker_and_propagates_its_error() {
        let skill = Skill::new("a", "d", "body").unwrap();
        let ok = extract_claims(&skill, |_, _| {
            Ok(
                r#"[{"text":"t","registry":"pypi","subject":"requests","stated_version":"2.0"}]"#
                    .into(),
            )
        })
        .unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(
            extract_claims(&skill, |_, _| Err("boom".into())).unwrap_err(),
            "boom"
        );
    }

    #[test]
    fn classify_current_when_latest_starts_with_stated_precision() {
        let f = finding("clap", "4.6.10");
        for stated in ["4", "4.6", "4.6.10", "v4"] {
            assert!(
                matches!(
                    classify(&claim("crates.io", "clap", stated), &f),
                    Verdict::Current { .. }
                ),
                "{stated}"
            );
        }
    }

    #[test]
    fn classify_outdated_carries_latest_source_and_note() {
        let v = classify(
            &claim("crates.io", "clap", "3.2"),
            &finding("clap", "4.6.10"),
        );
        assert_eq!(
            v,
            Verdict::Outdated {
                latest: "4.6.10".into(),
                source_url: "https://x/clap".into(),
                note: Some("n".into())
            }
        );
        assert!(matches!(
            classify(&claim("npm", "react", "4.5"), &finding("react", "4.6.1")),
            Verdict::Outdated { .. }
        ));
    }

    #[test]
    fn classify_unverified_for_non_numeric_or_newer_than_latest() {
        assert!(matches!(
            classify(&claim("npm", "r", "latest"), &finding("r", "1.0.0")),
            Verdict::Unverified { .. }
        ));
        assert!(matches!(
            classify(&claim("npm", "r", "2.0"), &finding("r", "1.9.0")),
            Verdict::Unverified { .. }
        ));
    }

    struct Fake {
        name: &'static str,
        out: Result<Option<Finding>, u16>,
    }
    impl Source for Fake {
        fn name(&self) -> &'static str {
            self.name
        }
        fn lookup(&self, _s: &str) -> Result<Option<Finding>, ResearchError> {
            match &self.out {
                Ok(f) => Ok(f.clone()),
                Err(status) => Err(ResearchError::Http {
                    status: *status,
                    url: "u".into(),
                }),
            }
        }
    }

    #[test]
    fn verify_all_routes_by_registry_and_never_guesses() {
        let sources: Vec<Box<dyn Source>> = vec![
            Box::new(Fake {
                name: "crates.io",
                out: Ok(Some(finding("clap", "4.6.10"))),
            }),
            Box::new(Fake {
                name: "npm",
                out: Ok(None),
            }),
            Box::new(Fake {
                name: "pypi",
                out: Err(503),
            }),
        ];
        let claims = vec![
            claim("crates.io", "clap", "3"),
            claim("npm", "ghost", "1"),
            claim("pypi", "requests", "2"),
            claim("endoflife.date", "python", "3.8"),
        ];
        let out = verify_all(&claims, &sources);
        assert_eq!(out.len(), 4);
        assert!(matches!(out[0].1, Verdict::Outdated { .. }));
        for (i, item) in out.iter().enumerate().skip(1) {
            assert!(
                matches!(&item.1, Verdict::Unverified { reason } if !reason.is_empty()),
                "{i}: {:?}",
                item.1
            );
        }
        assert_eq!(out[0].0, claims[0], "claims come back in order, unmodified");
    }

    #[test]
    fn plain_prompt_does_not_offer_web_but_the_web_prompt_does() {
        let skill = Skill::new("rust-cli", "Build CLIs", "Use clap 3 for args.").unwrap();
        let (system, _) = build_extraction_prompt(&skill);
        assert!(
            !system.contains("\"web\"") && !system.contains(", web"),
            "{system}"
        );
        let (system, user) = build_extraction_prompt_with_web(&skill);
        for r in REGISTRIES {
            assert!(system.contains(r), "system lacks {r}");
        }
        assert!(
            system.contains(WEB) && system.contains("extract") && system.contains("JSON"),
            "{system}"
        );
        assert!(
            system.contains("stated_version") && system.contains("short phrase"),
            "{system}"
        );
        assert!(user.contains("Use clap 3 for args."));
    }

    #[test]
    fn verify_all_routes_web_claims_out_of_the_registry_path() {
        let sources: Vec<Box<dyn Source>> = vec![Box::new(Fake {
            name: "crates.io",
            out: Ok(Some(finding("clap", "4"))),
        })];
        let out = verify_all(&[claim(WEB, "python formatter", "black")], &sources);
        let Verdict::Unverified { reason } = &out[0].1 else {
            panic!("{:?}", out[0].1)
        };
        assert!(
            !reason.contains("no source configured") && reason.contains("web search"),
            "{reason}"
        );
    }
}
