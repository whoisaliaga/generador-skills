//! Lint a SKILL.md against Pi's loader rules and the Gentle Pi skill style guide (S9, S11).
//!
//! Pure and deterministic: no I/O, no YAML crate. Findings are ordered by severity (errors first),
//! then by rule order. Token counts are an estimate: `ceil(chars / 4)`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintFinding {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
}

/// Body sections required by the style guide, in this order.
pub const SECTIONS: [&str; 6] = [
    "Activation Contract",
    "Hard Rules",
    "Decision Gates",
    "Execution Steps",
    "Output Contract",
    "References",
];
pub const BUDGET_TARGET: usize = 450;
pub const BUDGET_RECOMMENDED: usize = 700;
pub const BUDGET_HARD: usize = 1000;
pub const DESCRIPTION_MAX: usize = 1024;

/// Estimated tokens of a text: `ceil(chars / 4)`. An estimate, not a real tokenizer count.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// One top-level frontmatter key: its inline value and the indented/blank lines that follow it.
struct Entry {
    key: String,
    value: String,
    cont: Vec<String>,
}

fn entries(front: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in front.lines() {
        let top =
            !line.starts_with([' ', '\t']) && !line.trim().is_empty() && !line.starts_with('#');
        match line.split_once(':') {
            Some((k, v)) if top => out.push(Entry {
                key: k.trim().to_string(),
                value: v.trim().to_string(),
                cont: vec![],
            }),
            _ => {
                if let Some(e) = out.last_mut() {
                    e.cont.push(line.to_string());
                }
            }
        }
    }
    out
}

fn unquote(v: &str) -> String {
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        v[1..v.len() - 1].replace("''", "'")
    } else {
        v.to_string()
    }
}

fn is_quoted(v: &str) -> bool {
    v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"') && !v.ends_with("\\\""))
            || (v.starts_with('\'') && v.ends_with('\'')))
}

/// Strip a trailing ` # comment` from a plain (unquoted) scalar.
fn plain(v: &str) -> &str {
    v.split_once(" #").map_or(v, |(a, _)| a).trim()
}

struct Description {
    text: String,
    multiline: bool,
    quoted: bool,
}

fn description(e: &Entry) -> Description {
    let cont: Vec<&str> = e
        .cont
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let v = e.value.as_str();
    if v.starts_with('|') || v.starts_with('>') {
        let sep = if v.starts_with('|') { "\n" } else { " " };
        return Description {
            text: cont.join(sep),
            multiline: true,
            quoted: false,
        };
    }
    if cont.is_empty() {
        let quoted = is_quoted(v);
        let text = if quoted {
            unquote(v)
        } else {
            plain(v).to_string()
        };
        return Description {
            text,
            multiline: false,
            quoted,
        };
    }
    let joined = std::iter::once(v).chain(cont).collect::<Vec<_>>().join(" ");
    let quoted = is_quoted(&joined);
    let text = if quoted { unquote(&joined) } else { joined };
    Description {
        text,
        multiline: true,
        quoted,
    }
}

fn valid_name(name: &str) -> bool {
    crate::validate_name(name).is_ok()
}

/// `metadata` children as (key, raw value), from an indented block or a `{k: v, ...}` flow map.
fn metadata(e: &Entry) -> Vec<(String, String)> {
    let pairs: Vec<String> = match e
        .value
        .strip_prefix('{')
        .and_then(|r| r.trim_end().strip_suffix('}'))
    {
        Some(inner) => inner.split(',').map(str::to_string).collect(),
        None => e.cont.clone(),
    };
    pairs
        .iter()
        .filter_map(|p| p.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn headings(body: &str) -> Vec<String> {
    let mut fence: Option<&str> = None;
    let mut out = Vec::new();
    for line in body.lines() {
        let t = line.trim_start();
        for marker in ["```", "~~~"] {
            if t.starts_with(marker) {
                fence = match fence {
                    None => Some(marker),
                    Some(m) if m == marker => None,
                    other => other,
                };
            }
        }
        if fence.is_some() || t.starts_with("```") || t.starts_with("~~~") {
            continue;
        }
        let hashes = t.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with([' ', '\t']) {
            out.push(t[hashes..].trim().trim_end_matches('#').trim().to_string());
        }
    }
    out
}

pub fn lint(text: &str, folder_name: Option<&str>) -> Vec<LintFinding> {
    let mut out = Vec::new();
    let mut push = |severity, code, message: String| {
        out.push(LintFinding {
            severity,
            code,
            message,
        })
    };
    let (err, warn) = (Severity::Error, Severity::Warning);
    let normalized = text.replace("\r\n", "\n");

    let body = match super::split_frontmatter(&normalized) {
        Err(_) => {
            let why = if normalized.starts_with("---\n") {
                "frontmatter is not closed with `---`"
            } else {
                "SKILL.md must start with `---` YAML frontmatter"
            };
            push(
                err,
                "frontmatter-missing",
                format!("{why}; Pi does not load the skill"),
            );
            normalized.clone()
        }
        Ok((front, body)) => {
            let es = entries(&front);
            let get = |k: &str| es.iter().find(|e| e.key == k);

            let name = get("name")
                .map(|e| unquote(plain(&e.value)))
                .filter(|n| !n.is_empty());
            match &name {
                None => push(
                    warn,
                    "name-missing",
                    "frontmatter has no `name`; Pi falls back to the folder name".into(),
                ),
                Some(n) if !valid_name(n) => push(
                    err,
                    "name-invalid",
                    format!("name `{n}` must be 1-64 lowercase letters, digits and single hyphens, no leading or trailing hyphen"),
                ),
                _ => {}
            }
            if let (Some(n), Some(folder)) = (&name, folder_name) {
                if n != folder {
                    push(
                        warn,
                        "name-folder-mismatch",
                        format!("name `{n}` differs from its folder `{folder}`"),
                    );
                }
            }

            match get("description").map(description) {
                None => push(
                    err,
                    "description-missing",
                    "frontmatter has no `description`; Pi does not load the skill".into(),
                ),
                Some(d) if d.text.trim().is_empty() => push(
                    err,
                    "description-missing",
                    "description is empty; Pi does not load the skill".into(),
                ),
                Some(d) => {
                    let len = d.text.chars().count();
                    if len > DESCRIPTION_MAX {
                        push(
                            err,
                            "description-too-long",
                            format!("description has {len} characters; max is {DESCRIPTION_MAX}"),
                        );
                    }
                    if !d.text.trim_start().starts_with("Trigger:") {
                        push(
                            warn,
                            "description-not-trigger",
                            "description should start with `Trigger: {phrases}.`".into(),
                        );
                    }
                    if d.multiline {
                        push(warn, "description-multiline", "description must be one physical line (no folded/block or wrapped scalar)".into());
                    } else if !d.quoted {
                        push(
                            warn,
                            "description-unquoted",
                            "description should be a quoted string".into(),
                        );
                    }
                }
            }

            if get("license")
                .is_none_or(|e| e.value.is_empty() && e.cont.iter().all(|l| l.trim().is_empty()))
            {
                push(
                    warn,
                    "license-missing",
                    "frontmatter has no `license`".into(),
                );
            }
            let meta = get("metadata").map(metadata).unwrap_or_default();
            let field = |k: &str| {
                meta.iter()
                    .find(|(mk, v)| mk == k && !v.is_empty())
                    .map(|(_, v)| v.clone())
            };
            if field("author").is_none() {
                push(
                    warn,
                    "metadata-author-missing",
                    "frontmatter has no `metadata.author`".into(),
                );
            }
            match field("version") {
                None => push(
                    warn,
                    "metadata-version-missing",
                    "frontmatter has no `metadata.version`".into(),
                ),
                Some(v) if !is_quoted(&v) => push(
                    warn,
                    "metadata-version-unquoted",
                    format!("metadata.version should be a quoted string, e.g. \"{v}\""),
                ),
                _ => {}
            }
            body
        }
    };

    let found = headings(&body);
    // A heading names a section when it starts with it and does not run straight on into a word,
    // so `## Hard Rules: never break these` counts and `## Rules, with Hard Rules` does not.
    let names = |h: &str, s: &str| {
        h.len() > s.len()
            && h.is_char_boundary(s.len())
            && h[..s.len()].eq_ignore_ascii_case(s)
            && h[s.len()..]
                .chars()
                .next()
                .is_some_and(|c| !c.is_alphanumeric())
    };
    let position = |s: &str| {
        found
            .iter()
            .position(|h| h.eq_ignore_ascii_case(s) || names(h, s))
    };
    for s in SECTIONS {
        if position(s).is_none() {
            push(warn, "section-missing", format!("missing section `{s}`"));
        }
    }
    let present: Vec<(usize, &str)> = SECTIONS
        .iter()
        .filter_map(|s| position(s).map(|p| (p, *s)))
        .collect();
    if present.windows(2).any(|w| w[0].0 > w[1].0) {
        let mut actual = present.clone();
        actual.sort();
        let order: Vec<&str> = actual.iter().map(|(_, s)| *s).collect();
        push(
            warn,
            "section-order",
            format!(
                "sections out of order: {}; expected {}",
                order.join(", "),
                SECTIONS.join(", ")
            ),
        );
    }
    if found
        .iter()
        .any(|h| h.eq_ignore_ascii_case("keywords") || names(h, "keywords"))
    {
        push(
            warn,
            "section-keywords",
            "remove the `Keywords` section; put trigger words in the description".into(),
        );
    }

    let tokens = estimate_tokens(&normalized);
    if tokens > BUDGET_HARD {
        push(
            err,
            "budget-hard",
            format!("~{tokens} tokens (estimate) exceeds the hard max of {BUDGET_HARD}"),
        );
    } else if tokens > BUDGET_RECOMMENDED {
        push(
            warn,
            "budget-recommended",
            format!(
                "~{tokens} tokens (estimate) exceeds the recommended max of {BUDGET_RECOMMENDED}"
            ),
        );
    } else if tokens > BUDGET_TARGET {
        push(
            warn,
            "budget-target",
            format!("~{tokens} tokens (estimate) exceeds the target of {BUDGET_TARGET}"),
        );
    }

    out.sort_by_key(|f| f.severity);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "## Activation Contract\n\nUse it.\n\n## Hard Rules\n\n- Rule.\n\n## Decision Gates\n\n| a | b |\n\n## Execution Steps\n\n1. Do.\n\n## Output Contract\n\nReturn x.\n\n## References\n\n- `a.md`\n";

    fn doc(front: &str, body: &str) -> String {
        format!("---\n{front}\n---\n\n{body}")
    }

    fn front() -> String {
        "name: demo-skill\ndescription: \"Trigger: demo, try it. Shows a demo.\"\nlicense: Apache-2.0\nmetadata:\n  author: me\n  version: \"1.0\"".to_string()
    }

    fn good() -> String {
        doc(&front(), BODY)
    }

    fn codes(f: &[LintFinding]) -> Vec<(Severity, &'static str)> {
        f.iter().map(|x| (x.severity, x.code)).collect()
    }

    fn has(f: &[LintFinding], sev: Severity, code: &str) -> bool {
        f.iter().any(|x| x.severity == sev && x.code == code)
    }

    #[test]
    fn estimate_is_ceil_chars_over_four() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("ééééé"), 2, "counts chars, not bytes");
    }

    #[test]
    fn a_guide_conforming_skill_is_clean() {
        assert_eq!(lint(&good(), Some("demo-skill")), vec![]);
        assert_eq!(lint(&good(), None), vec![]);
        assert_eq!(
            lint(&good().replace('\n', "\r\n"), Some("demo-skill")),
            vec![]
        );
    }

    #[test]
    fn missing_or_unclosed_frontmatter_is_an_error() {
        let f = lint("# Title\n\nbody", None);
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].code, "frontmatter-missing");
        assert!(
            !has(&f, Severity::Error, "description-missing"),
            "no field rules without frontmatter"
        );
        let f = lint("---\nname: a\ndescription: \"d\"\n", None);
        assert_eq!(
            (f[0].severity, f[0].code),
            (Severity::Error, "frontmatter-missing")
        );
        assert!(f[0].message.contains("not closed"), "{}", f[0].message);
    }

    #[test]
    fn invalid_names_are_errors_and_missing_name_warns() {
        for bad in ["Bad_Name", "a--b", "-a", "a-", "\"Has Space\""] {
            let f = lint(
                &good().replace("name: demo-skill", &format!("name: {bad}")),
                None,
            );
            assert!(has(&f, Severity::Error, "name-invalid"), "{bad}: {f:?}");
        }
        let long = "x".repeat(65);
        assert!(has(
            &lint(&good().replace("demo-skill", &long), None),
            Severity::Error,
            "name-invalid"
        ));
        assert!(!has(
            &lint(&good().replace("demo-skill", &"x".repeat(64)), None),
            Severity::Error,
            "name-invalid"
        ));
        assert!(lint(
            &good().replace("name: demo-skill", "name: \"demo-skill\""),
            Some("demo-skill")
        )
        .is_empty());
        let f = lint(
            &good().replace("name: demo-skill\n", ""),
            Some("demo-skill"),
        );
        assert_eq!(codes(&f), vec![(Severity::Warning, "name-missing")]);
    }

    #[test]
    fn name_must_match_folder_when_known() {
        let f = lint(&good(), Some("other"));
        assert_eq!(codes(&f), vec![(Severity::Warning, "name-folder-mismatch")]);
        assert!(f[0].message.contains("demo-skill") && f[0].message.contains("other"));
    }

    #[test]
    fn missing_empty_or_too_long_description_is_an_error() {
        let no_desc = good().replace(
            "description: \"Trigger: demo, try it. Shows a demo.\"\n",
            "",
        );
        assert_eq!(
            codes(&lint(&no_desc, None)),
            vec![(Severity::Error, "description-missing")]
        );
        let empty = good().replace("\"Trigger: demo, try it. Shows a demo.\"", "\"  \"");
        assert!(has(
            &lint(&empty, None),
            Severity::Error,
            "description-missing"
        ));
        let at = format!("Trigger: x. {}", "y".repeat(DESCRIPTION_MAX - 12));
        assert_eq!(at.chars().count(), DESCRIPTION_MAX);
        let ok = good().replace("Trigger: demo, try it. Shows a demo.", &at);
        assert!(!has(
            &lint(&ok, None),
            Severity::Error,
            "description-too-long"
        ));
        let over = good().replace("Trigger: demo, try it. Shows a demo.", &format!("{at}z"));
        assert!(has(
            &lint(&over, None),
            Severity::Error,
            "description-too-long"
        ));
    }

    #[test]
    fn description_style_problems_warn() {
        let f = lint(&good().replace("Trigger: demo, try it. ", ""), None);
        assert_eq!(
            codes(&f),
            vec![(Severity::Warning, "description-not-trigger")]
        );
        let f = lint(
            &good().replace(
                "\"Trigger: demo, try it. Shows a demo.\"",
                "Trigger: demo. Shows a demo.",
            ),
            None,
        );
        assert_eq!(codes(&f), vec![(Severity::Warning, "description-unquoted")]);
        let folded = good().replace(
            "\"Trigger: demo, try it. Shows a demo.\"",
            ">-\n  Trigger: demo, try it.\n  Shows a demo.",
        );
        assert_eq!(
            codes(&lint(&folded, None)),
            vec![(Severity::Warning, "description-multiline")]
        );
        let quoted_wrap = good().replace(
            "\"Trigger: demo, try it. Shows a demo.\"",
            "\"Trigger: demo, try it.\n  Shows a demo.\"",
        );
        assert_eq!(
            codes(&lint(&quoted_wrap, None)),
            vec![(Severity::Warning, "description-multiline")]
        );
        let single = good().replace(
            "\"Trigger: demo, try it. Shows a demo.\"",
            "'Trigger: it''s a demo.'",
        );
        assert!(lint(&single, None).is_empty());
    }

    #[test]
    fn license_and_metadata_fields_warn_when_missing() {
        let f = lint(&good().replace("license: Apache-2.0\n", ""), None);
        assert_eq!(codes(&f), vec![(Severity::Warning, "license-missing")]);
        let f = lint(&good().replace("  author: me\n", ""), None);
        assert_eq!(
            codes(&f),
            vec![(Severity::Warning, "metadata-author-missing")]
        );
        let f = lint(&good().replace("\n  version: \"1.0\"", ""), None);
        assert_eq!(
            codes(&f),
            vec![(Severity::Warning, "metadata-version-missing")]
        );
        let f = lint(&good().replace("version: \"1.0\"", "version: 1.0"), None);
        assert_eq!(
            codes(&f),
            vec![(Severity::Warning, "metadata-version-unquoted")]
        );
        let f = lint(
            &good().replace("metadata:\n  author: me\n  version: \"1.0\"", "author: me"),
            None,
        );
        assert_eq!(
            codes(&f),
            vec![
                (Severity::Warning, "metadata-author-missing"),
                (Severity::Warning, "metadata-version-missing")
            ],
            "a top-level author is not metadata.author"
        );
        let flow = good().replace(
            "metadata:\n  author: me\n  version: \"1.0\"",
            "metadata: {author: me, version: \"1.0\"}",
        );
        assert!(lint(&flow, None).is_empty());
    }

    #[test]
    fn section_headings_may_carry_a_parenthetical_or_trailing_words() {
        let body = BODY
            .replace(
                "## Activation Contract",
                "## Activation Contract (when to use the skill)",
            )
            .replace("## Hard Rules", "## Hard Rules: never break these")
            .replace("## Decision Gates", "## Decision gates (choose a path)");
        let f = lint(&doc(&front(), &body), None);
        assert!(
            !has(&f, Severity::Warning, "section-missing"),
            "trailing text must not hide a section: {f:?}"
        );
        assert!(!has(&f, Severity::Warning, "section-order"), "{f:?}");
        // A heading with the section name only at the end is not that section.
        let wrong = BODY.replace("## Hard Rules", "## Rules that matter, with Hard Rules");
        assert!(
            has(
                &lint(&doc(&front(), &wrong), None),
                Severity::Warning,
                "section-missing"
            ),
            "the name must come first"
        );
        let kw = BODY.replace(
            "## References",
            "## Keywords (trigger words)\n\n- a\n\n## References",
        );
        assert!(
            has(
                &lint(&doc(&front(), &kw), None),
                Severity::Warning,
                "section-keywords"
            ),
            "{kw}"
        );
    }

    #[test]
    fn sections_missing_out_of_order_or_keywords_warn() {
        let f = lint(
            &doc(&front(), &BODY.replace("## References\n\n- `a.md`\n", "")),
            None,
        );
        assert_eq!(codes(&f), vec![(Severity::Warning, "section-missing")]);
        assert!(f[0].message.contains("References"));
        let f = lint(&doc(&front(), "# Title\n\nJust text.\n"), None);
        assert_eq!(f.iter().filter(|x| x.code == "section-missing").count(), 6);
        let swapped = BODY
            .replace("## Hard Rules", "## TMP")
            .replace("## Decision Gates", "## Hard Rules")
            .replace("## TMP", "## Decision Gates");
        let f = lint(&doc(&front(), &swapped), None);
        assert_eq!(codes(&f), vec![(Severity::Warning, "section-order")]);
        let f = lint(&doc(&front(), &format!("{BODY}\n## Keywords\n\nx\n")), None);
        assert_eq!(codes(&f), vec![(Severity::Warning, "section-keywords")]);
        let fenced = BODY.replace("## References\n\n- `a.md`\n", "```\n## References\n```\n");
        assert!(
            has(
                &lint(&doc(&front(), &fenced), None),
                Severity::Warning,
                "section-missing"
            ),
            "headings in code fences do not count"
        );
        let lower = BODY.replace("## Hard Rules", "### hard rules");
        assert!(
            lint(&doc(&front(), &lower), None).is_empty(),
            "any heading level, case-insensitive"
        );
    }

    fn padded(tokens: usize) -> String {
        let base = good();
        let pad = tokens * 4 - base.chars().count();
        let text = format!("{base}{}", "x".repeat(pad));
        assert_eq!(estimate_tokens(&text), tokens);
        text
    }

    #[test]
    fn token_budget_thresholds() {
        assert!(lint(&padded(BUDGET_TARGET), None).is_empty());
        assert_eq!(
            codes(&lint(&padded(BUDGET_TARGET + 1), None)),
            vec![(Severity::Warning, "budget-target")]
        );
        assert_eq!(
            codes(&lint(&padded(BUDGET_RECOMMENDED), None)),
            vec![(Severity::Warning, "budget-target")]
        );
        assert_eq!(
            codes(&lint(&padded(BUDGET_RECOMMENDED + 1), None)),
            vec![(Severity::Warning, "budget-recommended")]
        );
        assert_eq!(
            codes(&lint(&padded(BUDGET_HARD), None)),
            vec![(Severity::Warning, "budget-recommended")]
        );
        let f = lint(&padded(BUDGET_HARD + 1), None);
        assert_eq!(codes(&f), vec![(Severity::Error, "budget-hard")]);
        assert!(f[0].message.contains("estimate"), "{}", f[0].message);
    }

    #[test]
    fn errors_come_first_then_rule_order_and_output_is_deterministic() {
        let text = doc("name: Bad\ndescription: plain", "# nothing\n");
        let a = lint(&text, Some("x"));
        assert_eq!(a, lint(&text, Some("x")));
        let sev: Vec<_> = a.iter().map(|f| f.severity).collect();
        let mut sorted = sev.clone();
        sorted.sort();
        assert_eq!(sev, sorted);
        assert_eq!(a[0].code, "name-invalid");
        let warn_codes: Vec<_> = a
            .iter()
            .filter(|f| f.severity == Severity::Warning)
            .map(|f| f.code)
            .collect();
        assert_eq!(
            &warn_codes[..5],
            &[
                "name-folder-mismatch",
                "description-not-trigger",
                "description-unquoted",
                "license-missing",
                "metadata-author-missing"
            ]
        );
    }
}
