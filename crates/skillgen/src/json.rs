//! `--json` output (stable schema `skillgen/1`, documented in README "JSON output").
//!
//! Each command fills one of the body structs below from the data it already computed; the
//! envelope adds `schema` and `command`. stdout carries exactly one object; in JSON mode the human
//! text a command would print on stdout goes to stderr instead (see [`Shared`]).
use serde::Serialize;
use skillgen_core::{estimate_tokens, LintFinding, Severity};
use skillgen_update::patch::DiffLine;
use skillgen_update::{TopicSuggestion, UpdateItem, Verdict};
use std::cell::RefCell;
use std::io::Write;

pub const SCHEMA: &str = "skillgen/1";

#[derive(Serialize)]
struct Envelope<'a, T: Serialize> {
    schema: &'static str,
    command: &'static str,
    #[serde(flatten)]
    body: &'a T,
}

/// Writes `{"schema":"skillgen/1","command":<command>, ...body}` pretty-printed plus a newline.
pub fn emit<T: Serialize>(out: &mut dyn Write, command: &'static str, body: &T) {
    let env = Envelope {
        schema: SCHEMA,
        command,
        body,
    };
    // Serializing these plain structs cannot fail; an empty object would still be one object.
    let text = serde_json::to_string_pretty(&env).unwrap_or_else(|_| "{}".into());
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// A writer that forwards to a shared one, so a command's stdout and stderr streams can both go
/// to stderr in JSON mode while keeping their order.
pub struct Shared<'a, 'w>(pub &'a RefCell<&'w mut dyn Write>);

impl Write for Shared<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.borrow_mut().flush()
    }
}

/// Runs `f` with both of its writers pointing at `err`.
pub fn to_stderr<R>(err: &mut dyn Write, f: impl FnOnce(&mut dyn Write, &mut dyn Write) -> R) -> R {
    let cell = RefCell::new(err);
    let (mut a, mut b) = (Shared(&cell), Shared(&cell));
    f(&mut a, &mut b)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Finding {
    pub severity: &'static str,
    pub code: &'static str,
    pub message: String,
}

pub fn findings(f: &[LintFinding]) -> Vec<Finding> {
    f.iter()
        .map(|f| Finding {
            severity: if f.severity == Severity::Error {
                "error"
            } else {
                "warning"
            },
            code: f.code,
            message: f.message.clone(),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LintSummary {
    pub errors: usize,
    pub warnings: usize,
    pub tokens: usize,
    pub findings: Vec<Finding>,
}

/// Same counts as the `summary:` line of `lint_cmd::report`.
pub fn lint_summary(f: &[LintFinding], text: &str) -> LintSummary {
    let errors = f.iter().filter(|f| f.severity == Severity::Error).count();
    LintSummary {
        errors,
        warnings: f.len() - errors,
        tokens: estimate_tokens(text),
        findings: findings(f),
    }
}

/// The AI proposal of `create --idea` (`null` on the JSON object when `--idea` was not used).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProposalJson {
    pub name: String,
    pub purpose: String,
    pub stack: String,
    pub level: String,
    pub language: String,
    pub triggers: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Default, Serialize)]
pub struct CreateJson {
    pub ok: bool,
    pub path: Option<String>,
    pub written: bool,
    pub dry_run: bool,
    /// `null` when no skill was generated (refused before or during the LLM call).
    pub lint: Option<LintSummary>,
    pub error: Option<String>,
    /// `null` unless `--idea` was used.
    pub proposal: Option<ProposalJson>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Item {
    pub subject: String,
    pub registry: String,
    pub stated: String,
    pub verdict: &'static str,
    pub latest: Option<String>,
    pub source_url: Option<String>,
    pub reason: Option<String>,
    pub changed: bool,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// `changed` matches the `[x]` of `item_row`: the change is proposed and accepted.
pub fn item(i: &UpdateItem) -> Item {
    let (verdict, latest, source_url, reason) = match &i.verdict {
        Verdict::Current { source_url } => ("current", None, Some(source_url.clone()), None),
        Verdict::Outdated {
            latest, source_url, ..
        } => {
            let why = i.change.is_none().then(|| {
                i.error
                    .clone()
                    .unwrap_or_else(|| "no change proposed".into())
            });
            (
                "outdated",
                Some(latest.clone()),
                Some(source_url.clone()),
                why,
            )
        }
        Verdict::Unverified { reason } => ("unverified", None, None, Some(reason.clone())),
    };
    let change = i.change.as_ref();
    Item {
        subject: i.claim.subject.clone(),
        registry: i.claim.registry.clone(),
        stated: i.claim.stated_version.clone(),
        verdict,
        latest,
        source_url,
        reason,
        changed: i.accepted && i.change.is_some(),
        old: change.map(|c| c.old.clone()),
        new: change.map(|c| c.new.clone()),
    }
}

/// The whole-file line diff as one unified diff hunk (`---`/`+++` headers, one `@@` header).
pub fn unified_diff(path: &str, diff: &[DiffLine]) -> String {
    if diff.is_empty() {
        return String::new();
    }
    let old = diff
        .iter()
        .filter(|d| !matches!(d, DiffLine::Added(_)))
        .count();
    let new = diff
        .iter()
        .filter(|d| !matches!(d, DiffLine::Removed(_)))
        .count();
    let start = |n: usize| usize::from(n > 0);
    let mut o = format!(
        "--- {path}\n+++ {path}\n@@ -{},{old} +{},{new} @@\n",
        start(old),
        start(new)
    );
    for d in diff {
        let (p, l) = match d {
            DiffLine::Same(l) => (' ', l),
            DiffLine::Removed(l) => ('-', l),
            DiffLine::Added(l) => ('+', l),
        };
        o.push(p);
        o.push_str(l);
        o.push('\n');
    }
    o
}

#[derive(Debug, Default, Serialize)]
pub struct UpdateJson {
    pub ok: bool,
    pub path: String,
    pub written: bool,
    pub items: Vec<Item>,
    pub diff: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Topic {
    pub title: String,
    pub why: String,
    pub evidence_url: String,
}

pub fn topics(t: &[TopicSuggestion]) -> Vec<Topic> {
    t.iter()
        .map(|t| Topic {
            title: t.title.clone(),
            why: t.why.clone(),
            evidence_url: t.evidence_url.clone(),
        })
        .collect()
}

#[derive(Debug, Default, Serialize)]
pub struct SuggestJson {
    pub ok: bool,
    pub path: String,
    pub suggestions: Vec<Topic>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LintJson {
    pub ok: bool,
    pub path: String,
    #[serde(flatten)]
    pub summary: LintSummary,
}

/// The text after a leading `error: `, as stored in the `error` field.
pub fn strip_error(line: &str) -> String {
    line.strip_prefix("error: ").unwrap_or(line).to_string()
}

#[cfg(test)]
pub(crate) mod test_support {
    use serde_json::Value;

    /// stdout must be exactly one JSON object (from_str rejects trailing content) with the
    /// envelope fields and exactly the documented keys.
    pub fn one_object(out: &str, command: &str, keys: &[&str]) -> Value {
        let v: Value = serde_json::from_str(out)
            .unwrap_or_else(|e| panic!("not one JSON object ({e}):\n{out}"));
        let obj = v.as_object().expect("an object");
        assert_eq!(obj["schema"], "skillgen/1");
        assert_eq!(obj["command"], command);
        let mut got: Vec<&str> = obj
            .keys()
            .map(String::as_str)
            .filter(|k| *k != "schema" && *k != "command")
            .collect();
        let mut want = keys.to_vec();
        got.sort();
        want.sort();
        assert_eq!(got, want, "{out}");
        assert!(!out.contains('\u{1b}'), "no ANSI colours: {out}");
        v
    }

    pub fn keys_of(v: &Value) -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    }

    pub fn sorted(k: &[&str]) -> Vec<String> {
        let mut k: Vec<String> = k.iter().map(|s| s.to_string()).collect();
        k.sort();
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_diff_has_headers_and_one_hunk() {
        let d = vec![
            DiffLine::Same("a".into()),
            DiffLine::Removed("b".into()),
            DiffLine::Added("c".into()),
        ];
        assert_eq!(
            unified_diff("p/SKILL.md", &d),
            "--- p/SKILL.md\n+++ p/SKILL.md\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n"
        );
        assert_eq!(unified_diff("p", &[]), "");
    }
}
