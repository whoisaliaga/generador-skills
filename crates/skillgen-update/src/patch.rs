//! Update mode, step 2: minimal edits for outdated claims, and a line diff for review.
use crate::{Claim, Verdict};
use skillgen_core::Skill;

/// One proposed edit: replace the quoted fragment `old` with `new`, backed by a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub claim: Claim,
    pub old: String,
    pub new: String,
    pub source_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
}

/// The latest version written with the same number of components the author used
/// ("3" + "4.6.10" -> "4", "v3.2" + "4.6.10" -> "v4.6"). Non-numeric input is returned as the full latest.
pub fn at_precision(stated: &str, latest: &str) -> String {
    let numeric = |v: &str| {
        let t = v.trim().trim_start_matches(['v', 'V']);
        let parts: Vec<&str> = t.split('.').collect();
        parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
            .then_some(parts.len())
    };
    let (Some(n), Some(_)) = (numeric(stated), numeric(latest)) else {
        return latest.to_string();
    };
    let prefix: String = stated
        .trim()
        .chars()
        .take_while(|c| matches!(c, 'v' | 'V'))
        .collect();
    let body = latest.trim().trim_start_matches(['v', 'V']);
    let kept: Vec<&str> = body.split('.').take(n).collect();
    format!("{prefix}{}", kept.join("."))
}

pub fn build_patch_prompt(claim: &Claim, latest: &str, note: Option<&str>) -> (String, String) {
    let system = "You make minimal edits to a technical skill document. Given one fragment that states \
an outdated version, rewrite ONLY that fragment so it matches the latest version. Change nothing else: \
keep the wording, tone and formatting. Reply with only the new fragment, no quotes, no explanation."
        .to_string();
    let note = note
        .map(|n| format!("\nSource note: {n}"))
        .unwrap_or_default();
    let target = at_precision(&claim.stated_version, latest);
    let user = format!(
        "Fragment: {}\nPackage: {} ({})\nStated version: {}\nLatest version: {latest}\n\
Write the new version with the same precision as the stated one: \"{target}\"{note}",
        claim.text, claim.subject, claim.registry, claim.stated_version
    );
    (system, user)
}

fn clean_fragment(reply: &str) -> String {
    let mut t = reply.trim();
    if t.starts_with("```") {
        t = t.split_once('\n').map_or("", |(_, rest)| rest);
        t = t.trim_end().strip_suffix("```").unwrap_or(t);
    }
    let t = t.trim();
    let t = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(t);
    t.trim().to_string()
}

/// `Ok(None)` unless the verdict is `Outdated`. The model must return only the new fragment.
pub fn propose_change(
    claim: &Claim,
    verdict: &Verdict,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<Option<Change>, String> {
    let Verdict::Outdated {
        latest,
        source_url,
        note,
    } = verdict
    else {
        return Ok(None);
    };
    let (system, user) = build_patch_prompt(claim, latest, note.as_deref());
    let new = clean_fragment(&ask(&system, &user)?);
    if new.is_empty() {
        return Err("model returned an empty fragment".into());
    }
    if new == claim.text {
        return Err("model returned the same text; nothing to change".into());
    }
    Ok(Some(Change {
        claim: claim.clone(),
        old: claim.text.clone(),
        new,
        source_url: source_url.clone(),
    }))
}

/// Apply accepted changes to the body. Every fragment must occur exactly once at the moment
/// it is applied. Returns a new skill; the input is untouched.
pub fn apply_changes(skill: &Skill, changes: &[Change]) -> Result<Skill, String> {
    let mut body = skill.body.clone();
    for c in changes {
        match body.matches(c.old.as_str()).count() {
            1 => body = body.replacen(c.old.as_str(), &c.new, 1),
            0 => return Err(format!("fragment not found in the skill: \"{}\"", c.old)),
            n => {
                return Err(format!(
                    "fragment occurs {n} times, cannot edit it safely: \"{}\"",
                    c.old
                ))
            }
        }
    }
    let mut out = skill.clone();
    out.body = body;
    Ok(out)
}

pub fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    // lcs[i][j] = length of the longest common subsequence of a[i..] and b[j..]
    let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push(DiffLine::Same(a[i].to_string()));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(DiffLine::Removed(a[i].to_string()));
            i += 1;
        } else {
            out.push(DiffLine::Added(b[j].to_string()));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|l| DiffLine::Removed(l.to_string())));
    out.extend(b[j..].iter().map(|l| DiffLine::Added(l.to_string())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn claim() -> Claim {
        Claim {
            text: "Use clap 3 for args.".into(),
            registry: "crates.io".into(),
            subject: "clap".into(),
            stated_version: "3".into(),
        }
    }
    fn outdated() -> Verdict {
        Verdict::Outdated {
            latest: "4.6.10".into(),
            source_url: "https://crates.io/crates/clap".into(),
            note: Some("n".into()),
        }
    }
    fn change(old: &str, new: &str) -> Change {
        Change {
            claim: claim(),
            old: old.into(),
            new: new.into(),
            source_url: "u".into(),
        }
    }

    #[test]
    fn prompt_names_fragment_latest_version_and_demands_fragment_only() {
        let (system, user) = build_patch_prompt(&claim(), "4.6.10", Some("released 2026-01-02"));
        assert!(system.to_lowercase().contains("only"));
        for needle in [
            "Use clap 3 for args.",
            "4.6.10",
            "clap",
            "released 2026-01-02",
        ] {
            assert!(user.contains(needle), "user prompt lacks {needle}");
        }
    }

    #[test]
    fn at_precision_keeps_the_authors_number_of_components() {
        assert_eq!(at_precision("3", "4.6.10"), "4");
        assert_eq!(at_precision("3.2", "4.6.10"), "4.6");
        assert_eq!(at_precision("v3", "4.6.10"), "v4");
        assert_eq!(at_precision("3.2.1", "4.6.10"), "4.6.10");
        assert_eq!(at_precision("3.2.1.0", "4.6.10"), "4.6.10");
        assert_eq!(at_precision("latest", "1.0"), "1.0");
        assert_eq!(at_precision("3", "release-9"), "release-9");
    }

    #[test]
    fn patch_prompt_asks_for_the_same_precision_target() {
        let (_, user) = build_patch_prompt(&claim(), "4.6.10", None);
        assert!(
            user.contains("same precision") && user.contains("\"4\""),
            "{user}"
        );
        assert!(user.contains("4.6.10"), "full latest stays visible");
    }

    #[test]
    fn propose_returns_change_with_source_for_outdated() {
        let seen = RefCell::new(String::new());
        let c = propose_change(&claim(), &outdated(), |_, u| {
            *seen.borrow_mut() = u.to_string();
            Ok("Use clap 4 for args.".into())
        })
        .unwrap()
        .unwrap();
        assert_eq!(
            (c.old.as_str(), c.new.as_str(), c.source_url.as_str()),
            (
                "Use clap 3 for args.",
                "Use clap 4 for args.",
                "https://crates.io/crates/clap"
            )
        );
        assert!(seen.borrow().contains("4.6.10"));
    }

    #[test]
    fn propose_skips_current_and_unverified_without_calling_the_model() {
        let never =
            |_: &str, _: &str| -> Result<String, String> { panic!("model must not be called") };
        assert_eq!(
            propose_change(
                &claim(),
                &Verdict::Current {
                    source_url: "u".into()
                },
                never
            )
            .unwrap(),
            None
        );
        assert_eq!(
            propose_change(&claim(), &Verdict::Unverified { reason: "r".into() }, never).unwrap(),
            None
        );
    }

    #[test]
    fn propose_cleans_fences_and_quotes_and_rejects_useless_replies() {
        let ask = |r: &'static str| move |_: &str, _: &str| Ok::<String, String>(r.to_string());
        let c = propose_change(&claim(), &outdated(), ask("```\nUse clap 4 for args.\n```"))
            .unwrap()
            .unwrap();
        assert_eq!(c.new, "Use clap 4 for args.");
        let c = propose_change(&claim(), &outdated(), ask("  \"Use clap 4 for args.\"  "))
            .unwrap()
            .unwrap();
        assert_eq!(c.new, "Use clap 4 for args.");
        assert!(propose_change(&claim(), &outdated(), ask("   ")).is_err());
        assert!(propose_change(&claim(), &outdated(), ask("Use clap 3 for args.")).is_err());
        assert_eq!(
            propose_change(&claim(), &outdated(), |_, _| Err("boom".into())).unwrap_err(),
            "boom"
        );
    }

    #[test]
    fn apply_replaces_only_the_fragment_and_keeps_the_original_untouched() {
        let skill = Skill::new(
            "rust-cli",
            "Build CLIs",
            "# T\n\nUse clap 3 for args.\n\nOther text.",
        )
        .unwrap();
        let out = apply_changes(
            &skill,
            &[change("Use clap 3 for args.", "Use clap 4 for args.")],
        )
        .unwrap();
        assert_eq!(out.body, "# T\n\nUse clap 4 for args.\n\nOther text.");
        assert_eq!(
            (out.name.as_str(), out.description.as_str()),
            ("rust-cli", "Build CLIs")
        );
        assert!(skill.body.contains("clap 3"), "input must not change");
    }

    #[test]
    fn apply_fails_when_fragment_is_missing_or_ambiguous_and_changes_nothing() {
        let skill = Skill::new("a", "d", "x one\n\nx one").unwrap();
        assert!(apply_changes(&skill, &[change("x one", "y")])
            .unwrap_err()
            .contains("2 times"));
        assert!(apply_changes(&skill, &[change("absent", "y")])
            .unwrap_err()
            .contains("not found"));
    }

    #[test]
    fn apply_handles_several_changes_in_order() {
        let skill = Skill::new("a", "d", "A1 and B1").unwrap();
        let out = apply_changes(&skill, &[change("A1", "A2"), change("B1", "B2")]).unwrap();
        assert_eq!(out.body, "A2 and B2");
        assert_eq!(apply_changes(&skill, &[]).unwrap().body, "A1 and B1");
    }

    fn s(l: &[&str]) -> String {
        l.join("\n")
    }

    #[test]
    fn diff_identical_is_all_same() {
        assert_eq!(
            line_diff("a\nb", "a\nb"),
            vec![DiffLine::Same("a".into()), DiffLine::Same("b".into())]
        );
        assert_eq!(line_diff("", ""), vec![]);
    }

    #[test]
    fn diff_shows_removed_before_added_for_a_changed_line() {
        assert_eq!(
            line_diff(&s(&["a", "b", "c"]), &s(&["a", "B", "c"])),
            vec![
                DiffLine::Same("a".into()),
                DiffLine::Removed("b".into()),
                DiffLine::Added("B".into()),
                DiffLine::Same("c".into())
            ]
        );
    }

    #[test]
    fn diff_handles_pure_insertions_and_deletions() {
        assert_eq!(
            line_diff("a", "a\nb"),
            vec![DiffLine::Same("a".into()), DiffLine::Added("b".into())]
        );
        assert_eq!(
            line_diff("a\nb", "b"),
            vec![DiffLine::Removed("a".into()), DiffLine::Same("b".into())]
        );
    }
}
