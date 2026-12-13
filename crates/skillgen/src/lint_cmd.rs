//! `skillgen lint <path>` (S11): lint a SKILL.md file or a skill folder and report findings.
use skillgen_core::{estimate_tokens, lint, LintFinding, Severity};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The SKILL.md to read and the folder name to compare `name` against.
/// A directory, or any path not ending in `.md`, is a skill folder: its `SKILL.md` is linted.
/// A `SKILL.md` file is compared against its parent folder; other `.md` files have no folder name.
pub fn resolve(path: &Path) -> (PathBuf, Option<String>) {
    let is_md = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    let folder_name = |dir: &Path| {
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        canon.file_name().map(|n| n.to_string_lossy().into_owned())
    };
    if path.is_dir() || !is_md {
        (path.join("SKILL.md"), folder_name(path))
    } else if path.file_name().is_some_and(|n| n == "SKILL.md") {
        (path.to_path_buf(), path.parent().and_then(folder_name))
    } else {
        (path.to_path_buf(), None)
    }
}

/// Prints one line per finding then a summary. Returns the exit code: 0 no errors (warnings
/// allowed), 1 at least one error, 2 unreadable file.
pub fn run(path: &Path, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match read_and_lint(path, err) {
        Ok((_, text, findings)) => i32::from(report(&findings, &text, out) > 0),
        Err(_) => 2,
    }
}

/// The resolved file, its text and findings; an unreadable file is reported on `err`.
fn read_and_lint(
    path: &Path,
    err: &mut dyn Write,
) -> Result<(PathBuf, String, Vec<LintFinding>), PathBuf> {
    let (file, folder) = resolve(path);
    match std::fs::read_to_string(&file) {
        Ok(text) => {
            let findings = lint(&text, folder.as_deref());
            Ok((file, text, findings))
        }
        Err(e) => {
            let _ = writeln!(err, "cannot read {}: {e}", file.display());
            Err(file)
        }
    }
}

/// `skillgen lint <path> --json`: same exit codes as [`run`]; one JSON object on `out`. The
/// per-finding lines and summary are not printed (the object carries them). An unreadable file
/// gives `ok:false` with zero counts and its reason on `err`.
pub fn run_json(path: &Path, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let (file, summary, code) = match read_and_lint(path, err) {
        Ok((file, text, findings)) => {
            let s = crate::json::lint_summary(&findings, &text);
            let code = i32::from(s.errors > 0);
            (file, s, code)
        }
        Err(file) => (file, crate::json::lint_summary(&[], ""), 2),
    };
    let body = crate::json::LintJson {
        ok: code == 0,
        path: file.display().to_string(),
        summary,
    };
    crate::json::emit(out, "lint", &body);
    code
}

/// One line per finding, then `summary: N errors, M warnings, ~T tokens (estimate)`.
/// Returns the number of errors. Shared by `skillgen lint` and `skillgen create`.
pub fn report(findings: &[LintFinding], text: &str, out: &mut dyn Write) -> usize {
    for f in findings {
        let _ = writeln!(out, "{}", crate::finding_line(f));
    }
    let errors = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let _ = writeln!(
        out,
        "summary: {errors} errors, {} warnings, ~{} tokens (estimate)",
        findings.len() - errors,
        estimate_tokens(text)
    );
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "## Activation Contract\n\na\n\n## Hard Rules\n\nb\n\n## Decision Gates\n\nc\n\n## Execution Steps\n\nd\n\n## Output Contract\n\ne\n\n## References\n\nf\n";

    fn skill(name: &str, desc: &str, body: &str) -> String {
        format!("---\nname: {name}\ndescription: \"{desc}\"\nlicense: MIT\nmetadata:\n  author: me\n  version: \"1.0\"\n---\n\n{body}")
    }

    fn run_on(path: &Path) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(path, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn clean_skill_folder_exits_zero() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("demo");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            skill("demo", "Trigger: demo. Does it.", BODY),
        )
        .unwrap();
        let (code, out, err) = run_on(&folder);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(out.starts_with("summary: 0 errors, 0 warnings, ~"), "{out}");
        assert!(out.trim_end().ends_with("tokens (estimate)"), "{out}");
        assert_eq!(out.lines().count(), 1);
    }

    #[test]
    fn warnings_only_exit_zero_and_folder_name_comes_from_the_file_parent() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("other");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("SKILL.md");
        std::fs::write(&file, skill("demo", "Does it.", BODY)).unwrap();
        let (code, out, _) = run_on(&file);
        assert_eq!(code, 0, "{out}");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[0],
            "WARN name-folder-mismatch: name `demo` differs from its folder `other`"
        );
        assert_eq!(
            lines[1],
            "WARN description-not-trigger: description should start with `Trigger: {phrases}.`"
        );
        assert!(
            lines[2].starts_with("summary: 0 errors, 2 warnings, ~"),
            "{out}"
        );
    }

    #[test]
    fn errors_exit_one_and_come_first() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("notes.md");
        std::fs::write(&file, skill("Bad_Name", "Trigger: x. y.", BODY)).unwrap();
        let (code, out, _) = run_on(&file);
        assert_eq!(code, 1, "{out}");
        assert!(
            out.lines()
                .next()
                .unwrap()
                .starts_with("ERROR name-invalid: name `Bad_Name`"),
            "{out}"
        );
        assert!(
            !out.contains("name-folder-mismatch"),
            "a non-SKILL.md file has no folder name to compare: {out}"
        );
        assert!(
            out.lines()
                .last()
                .unwrap()
                .starts_with("summary: 1 errors, 0 warnings"),
            "{out}"
        );
    }

    #[test]
    fn unreadable_path_exits_two_on_stderr() {
        let d = tempfile::tempdir().unwrap();
        let (code, out, err) = run_on(&d.path().join("missing"));
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(
            err.starts_with("cannot read ") && err.contains("SKILL.md"),
            "{err}"
        );
        let (code, _, err) = run_on(&d.path().join("nope.md"));
        assert_eq!(code, 2);
        assert!(err.contains("nope.md"), "{err}");
    }

    // ---- --json ----

    use crate::json::test_support::{keys_of, one_object, sorted};
    use serde_json::Value;

    const LINT_KEYS: &[&str] = &["ok", "path", "errors", "warnings", "tokens", "findings"];

    fn run_json_on(path: &Path) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_json(path, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn lint_json_clean_warnings_and_errors() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("demo");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            skill("demo", "Trigger: demo. Does it.", BODY),
        )
        .unwrap();
        let (code, out, err) = run_json_on(&folder);
        assert_eq!((code, err.as_str()), (0, ""));
        let v = one_object(&out, "lint", LINT_KEYS);
        assert_eq!(v["ok"], true);
        assert_eq!(v["path"], folder.join("SKILL.md").display().to_string());
        assert_eq!(
            (v["errors"].as_u64(), v["warnings"].as_u64()),
            (Some(0), Some(0))
        );
        assert!(v["tokens"].as_u64().unwrap() > 0);
        assert_eq!(v["findings"], Value::Array(vec![]));

        let other = d.path().join("other");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("SKILL.md"), skill("demo", "Does it.", BODY)).unwrap();
        let (code, out, _) = run_json_on(&other.join("SKILL.md"));
        assert_eq!(code, 0);
        let v = one_object(&out, "lint", LINT_KEYS);
        assert_eq!(
            (v["ok"].as_bool(), v["warnings"].as_u64()),
            (Some(true), Some(2))
        );
        assert_eq!(v["findings"][0]["severity"], "warning");
        assert_eq!(v["findings"][0]["code"], "name-folder-mismatch");
        assert_eq!(
            v["findings"][0]["message"],
            "name `demo` differs from its folder `other`"
        );

        let bad = d.path().join("notes.md");
        std::fs::write(&bad, skill("Bad_Name", "Trigger: x. y.", BODY)).unwrap();
        let (code, out, _) = run_json_on(&bad);
        assert_eq!(code, 1);
        let v = one_object(&out, "lint", LINT_KEYS);
        assert_eq!(
            (v["ok"].as_bool(), v["errors"].as_u64()),
            (Some(false), Some(1))
        );
        let f = &v["findings"][0];
        assert_eq!(keys_of(f), sorted(&["severity", "code", "message"]));
        assert_eq!(
            (f["severity"].as_str(), f["code"].as_str()),
            (Some("error"), Some("name-invalid"))
        );
        // Text mode is unchanged.
        let (code, out, _) = run_on(&bad);
        assert_eq!(code, 1);
        assert!(
            out.starts_with("ERROR name-invalid: ") && out.contains("summary: 1 errors"),
            "{out}"
        );
    }

    #[test]
    fn lint_json_unreadable_path_exits_two() {
        let d = tempfile::tempdir().unwrap();
        let (code, out, err) = run_json_on(&d.path().join("missing"));
        assert_eq!(code, 2);
        let v = one_object(&out, "lint", LINT_KEYS);
        assert_eq!(
            (v["ok"].as_bool(), v["errors"].as_u64()),
            (Some(false), Some(0))
        );
        assert!(err.starts_with("cannot read "), "{err}");
    }

    #[test]
    fn resolve_maps_folders_and_skill_files() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("demo");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(
            resolve(&folder),
            (folder.join("SKILL.md"), Some("demo".into()))
        );
        assert_eq!(
            resolve(&folder.join("SKILL.md")),
            (folder.join("SKILL.md"), Some("demo".into()))
        );
        assert_eq!(resolve(&folder.join("x.md")), (folder.join("x.md"), None));
    }
}
