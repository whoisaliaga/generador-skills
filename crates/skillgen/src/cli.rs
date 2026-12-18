//! Non-interactive `skillgen create` and `skillgen update` (S12), so an agent can call the tool
//! from bash. `main.rs` only wires the real LLM `ask`, registry sources and web search.
use crate::guided::purpose_with_triggers;
use crate::json;
use crate::setup::{Input, Terminal};
use crate::update::{item_row, topic_block, NOTHING_TO_UPDATE};
use crate::{generate_skill, save_created, CreatePreview, FileConfig, Form, RELOAD_HINT};
use crate::{LANGUAGE, LEVEL, NAME, PURPOSE, STACK};
use skillgen_core::Skill;
use skillgen_export::{load_skill, save_text, ExportError};
use skillgen_research::WebSearch;
use skillgen_update::guide::{self, Answer, Interview, Proposal};
use skillgen_update::patch::DiffLine;
use skillgen_update::{preview, UpdateItem, Verdict};
use skillgen_update::{suggest_from_analysis, suggest_topics};
use std::io::Write;
use std::path::Path;

/// Flags of `skillgen create`. `None` means the flag was not given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreateArgs {
    pub name: Option<String>,
    pub purpose: Option<String>,
    pub stack: Option<String>,
    pub level: Option<String>,
    pub language: Option<String>,
    pub out: Option<String>,
    pub overwrite: bool,
    pub dry_run: bool,
    /// `--idea`: let the AI propose the whole skill from one rough idea.
    pub idea: Option<String>,
    /// `--guided`: interview the user in the terminal before proposing.
    pub guided: bool,
}

/// Flags after `create`. `None` on an unknown flag, a positional argument, a repeated flag or a
/// flag without its value.
pub fn parse_create(rest: &[&str]) -> Option<CreateArgs> {
    let mut a = CreateArgs::default();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let slot = match *flag {
            "--overwrite" | "--dry-run" | "--guided" => {
                let b = if *flag == "--overwrite" {
                    &mut a.overwrite
                } else if *flag == "--dry-run" {
                    &mut a.dry_run
                } else {
                    &mut a.guided
                };
                if *b {
                    return None;
                }
                *b = true;
                continue;
            }
            "--name" => &mut a.name,
            "--purpose" => &mut a.purpose,
            "--stack" => &mut a.stack,
            "--level" => &mut a.level,
            "--language" => &mut a.language,
            "--out" => &mut a.out,
            "--idea" => &mut a.idea,
            _ => return None,
        };
        let value = it.next().filter(|v| !v.starts_with("--"))?;
        if slot.replace(value.to_string()).is_some() {
            return None;
        }
    }
    if a.idea.is_some() && (a.name.is_some() || a.purpose.is_some()) {
        return None;
    }
    if a.guided && a.idea.is_none() {
        return None;
    }
    Some(a)
}

/// `<path> [--yes]` after `update`, in any order. `None` unless exactly one path is given.
pub fn parse_update(rest: &[&str]) -> Option<(String, bool)> {
    let (mut path, mut yes) = (None, false);
    for arg in rest {
        match *arg {
            "--yes" if !yes => yes = true,
            a if a.starts_with("--") => return None,
            a if path.is_none() => path = Some(a.to_string()),
            _ => return None,
        }
    }
    Some((path?, yes))
}

pub const SUGGEST_NEEDS_TAVILY: &str =
    "suggest needs TAVILY_API_KEY (web search is the market source)";
pub const NO_NEW_TOPICS: &str = "No new topics found.";

/// Exactly one `<path>` after `suggest`; flags are not accepted.
pub fn parse_suggest(rest: &[&str]) -> Option<String> {
    match rest {
        [path] if !path.starts_with("--") => Some(path.to_string()),
        _ => None,
    }
}

/// Writes `line` to `err`, records it (without a leading `error: `) and returns `code`.
fn fail(err: &mut dyn Write, slot: &mut Option<String>, line: String, code: i32) -> i32 {
    let _ = writeln!(err, "{line}");
    *slot = Some(json::strip_error(&line));
    code
}

/// `skillgen suggest <path>`: report missing market topics, each with a search-result URL.
/// Never writes a file. Exit 0 ok (with or without suggestions), 1 runtime failure (no Tavily
/// key, search/LLM error, malformed SKILL.md), 2 unreadable path.
pub fn suggest(
    path: &Path,
    search: Option<&dyn WebSearch>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    suggest_inner(
        path,
        search,
        ask,
        out,
        err,
        &mut json::SuggestJson::default(),
    )
}

fn suggest_inner(
    path: &Path,
    search: Option<&dyn WebSearch>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    rec: &mut json::SuggestJson,
) -> i32 {
    let (file, _) = crate::lint_cmd::resolve(path);
    rec.path = file.display().to_string();
    let skill = match load_skill(&file) {
        Ok((skill, _)) => skill,
        Err(ExportError::Io(e)) => {
            return fail(
                err,
                &mut rec.error,
                format!("cannot read {}: {e}", file.display()),
                2,
            )
        }
        Err(e) => return fail(err, &mut rec.error, format!("error: {e}"), 1),
    };
    // Web search is the only market source: without it the LLM is never called.
    let Some(search) = search else {
        return fail(err, &mut rec.error, SUGGEST_NEEDS_TAVILY.to_string(), 1);
    };
    let topics = match suggest_topics(&skill, search, ask) {
        Ok(t) => t,
        Err(e) => return fail(err, &mut rec.error, format!("error: {e}"), 1),
    };
    rec.suggestions = json::topics(&topics);
    if topics.is_empty() {
        let _ = writeln!(out, "{NO_NEW_TOPICS}");
    }
    for t in &topics {
        let _ = writeln!(out, "{}", topic_block(t));
    }
    let _ = writeln!(out, "{}", suggest_from_analysis(topics.len()));
    0
}

/// `skillgen create`: same prompt/parse/lint/render path as the TUI. Exit 0 written or dry run
/// ok, 1 runtime failure (LLM/config, already exists, lint errors), 2 validation error.
pub fn create(
    args: &CreateArgs,
    file: &FileConfig,
    env: &dyn Fn(&str) -> Option<String>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    create_inner(
        args,
        file,
        env,
        ask,
        out,
        err,
        &mut json::CreateJson::default(),
    )
}

fn create_inner(
    args: &CreateArgs,
    file: &FileConfig,
    env: &dyn Fn(&str) -> Option<String>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    rec: &mut json::CreateJson,
) -> i32 {
    if let Some(idea) = args.idea.clone() {
        return create_from_idea(args, idea, file, env, ask, out, err, rec);
    }
    let out_dir = args.out.clone().unwrap_or_else(|| file.out_dir(env));
    let mut form = Form::with_out_dir(&out_dir);
    for (i, v) in [
        (NAME, &args.name),
        (PURPOSE, &args.purpose),
        (STACK, &args.stack),
        (LEVEL, &args.level),
        (LANGUAGE, &args.language),
    ] {
        if let Some(v) = v {
            form.fields[i].value = v.clone();
        }
    }
    let prefs = match form.prefs() {
        Ok(p) if p.out_dir.is_empty() => {
            return fail(
                err,
                &mut rec.error,
                "error: output directory must not be empty".into(),
                2,
            );
        }
        Ok(p) => p,
        Err(e) => return fail(err, &mut rec.error, format!("error: {e}"), 2),
    };
    let root = Path::new(&prefs.out_dir);
    let target = root.join(&prefs.name).join("SKILL.md");
    rec.path = Some(target.display().to_string());
    // Checked before the LLM call so a refused run spends no tokens; `save_created` checks again.
    if !args.dry_run && !args.overwrite && target.exists() {
        let line = format!(
            "error: {} already exists; pass --overwrite to replace it",
            target.display()
        );
        return fail(err, &mut rec.error, line, 1);
    }
    let (skill, shortened) = match generate_skill(&prefs, &ask) {
        Ok(x) => x,
        Err(e) => {
            return fail(
                err,
                &mut rec.error,
                format!("error: cannot use the model reply: {e}"),
                1,
            )
        }
    };
    if shortened.is_some() {
        let _ = writeln!(
            err,
            "note: the first reply was over the token budget; asked once for a shorter version"
        );
    }
    let preview = CreatePreview::new(skill, &file.meta());
    rec.lint = Some(json::lint_summary(&preview.findings, &preview.text));
    if args.dry_run {
        // stdout carries only the SKILL.md, so it can be piped; the lint report goes to stderr.
        let errors = crate::lint_cmd::report(&preview.findings, &preview.text, err);
        let _ = write!(out, "{}", preview.text);
        if errors > 0 {
            let line =
                format!("dry run: {errors} lint errors; a real run would not write this skill");
            return fail(err, &mut rec.error, line, 1);
        }
        return 0;
    }
    let errors = crate::lint_cmd::report(&preview.findings, &preview.text, out);
    if errors > 0 {
        let line = format!(
            "error: not written: {errors} lint errors (skillgen create has no interactive confirmation; \
             adjust --purpose and retry, or save it from the TUI after review)"
        );
        return fail(err, &mut rec.error, line, 1);
    }
    match save_created(&preview, root, args.overwrite) {
        Ok(path) => {
            rec.written = true;
            rec.path = Some(path.display().to_string());
            let _ = writeln!(out, "Saved {}\n{RELOAD_HINT}", path.display());
            0
        }
        Err(ExportError::AlreadyExists(p)) => fail(
            err,
            &mut rec.error,
            format!(
                "error: {} already exists; pass --overwrite to replace it",
                p.display()
            ),
            1,
        ),
        Err(e) => fail(
            err,
            &mut rec.error,
            format!("error: cannot write {}: {e}", target.display()),
            1,
        ),
    }
}

fn proposal_json(p: &Proposal) -> json::ProposalJson {
    json::ProposalJson {
        name: p.name.clone(),
        purpose: p.purpose.clone(),
        stack: p.stack.clone(),
        level: p.level.clone(),
        language: p.language.clone(),
        triggers: p.triggers.clone(),
        notes: p.notes.clone(),
    }
}

fn apply_overrides(mut p: Proposal, args: &CreateArgs) -> Proposal {
    if let Some(v) = &args.stack {
        p.stack = v.clone();
    }
    if let Some(v) = &args.level {
        p.level = v.clone();
    }
    if let Some(v) = &args.language {
        p.language = v.clone();
    }
    p
}

fn proposal_for(
    idea: &str,
    ask: &dyn Fn(&str, &str) -> Result<String, String>,
) -> Result<Proposal, String> {
    let interviewed = Interview {
        summary: idea.trim().to_string(),
        questions: Vec::new(),
    };
    guide::run_proposal(idea, &interviewed, &[], |system, user| ask(system, user))
}

fn plain_args_from_proposal(args: &CreateArgs, p: &Proposal) -> CreateArgs {
    CreateArgs {
        name: Some(p.name.clone()),
        purpose: Some(purpose_with_triggers(p)),
        stack: Some(p.stack.clone()),
        level: Some(p.level.clone()),
        language: Some(p.language.clone()),
        out: args.out.clone(),
        overwrite: args.overwrite,
        dry_run: args.dry_run,
        idea: None,
        guided: false,
    }
}

#[allow(clippy::too_many_arguments)]
fn create_from_idea(
    args: &CreateArgs,
    idea: String,
    file: &FileConfig,
    env: &dyn Fn(&str) -> Option<String>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    rec: &mut json::CreateJson,
) -> i32 {
    if idea.trim().is_empty() {
        return fail(
            err,
            &mut rec.error,
            "error: the idea must not be empty".into(),
            2,
        );
    }
    if args.guided {
        let mut terminal = crate::setup::RealTerminal;
        return create_guided_idea(&mut terminal, args, &idea, file, env, &ask, out, err, rec);
    }
    let proposal = match proposal_for(&idea, &ask) {
        Ok(p) => apply_overrides(p, args),
        Err(e) => {
            return fail(
                err,
                &mut rec.error,
                format!("error: cannot build the proposal: {e}"),
                1,
            )
        }
    };
    rec.proposal = Some(proposal_json(&proposal));
    let _ = writeln!(err, "{}", guide::guided_prefs_text(&proposal));
    let plain = plain_args_from_proposal(args, &proposal);
    create_inner(&plain, file, env, ask, out, err, rec)
}

#[allow(clippy::too_many_arguments)]
fn create_guided_idea(
    term: &mut dyn Terminal,
    args: &CreateArgs,
    idea: &str,
    file: &FileConfig,
    env: &dyn Fn(&str) -> Option<String>,
    ask: &dyn Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    rec: &mut json::CreateJson,
) -> i32 {
    if !term.is_interactive() {
        term.print_err(
            "error: create --guided needs an interactive terminal (stdin and stdout must be a TTY)\n",
        );
        return 2;
    }
    let interview = match guide::run_interview(idea, |system, user| ask(system, user)) {
        Ok(iv) => iv,
        Err(e) => {
            term.print_err(&format!("error: {e}\n"));
            return 1;
        }
    };
    term.print(&format!("{}\n\n", interview.summary));
    let mut answers: Vec<Answer> = Vec::new();
    for (i, question) in interview.questions.iter().enumerate() {
        term.print(&format!(
            "Question {}/{}\n{}\n",
            i + 1,
            interview.questions.len(),
            question.question
        ));
        if !question.why.is_empty() {
            term.print(&format!("why: {}\n", question.why));
        }
        for (n, suggestion) in question.suggestions.iter().enumerate() {
            term.print(&format!("  {}. {}\n", n + 1, suggestion));
        }
        let input = match term.read_line("Your answer (number picks a suggestion, Enter skips): ") {
            Ok(Input::Text(text)) => text,
            Ok(Input::Cancel) => return 130,
            Err(e) => {
                term.print_err(&format!("error: {e}\n"));
                return 1;
            }
        };
        let trimmed = input.trim();
        let text = match trimmed.parse::<usize>() {
            Ok(n) if n >= 1 && n <= question.suggestions.len() => {
                question.suggestions[n - 1].clone()
            }
            _ => trimmed.to_string(),
        };
        answers.push(Answer {
            id: question.id.clone(),
            text,
        });
    }
    let proposal =
        match guide::run_proposal(idea, &interview, &answers, |system, user| ask(system, user)) {
            Ok(p) => apply_overrides(p, args),
            Err(e) => {
                term.print_err(&format!("error: {e}\n"));
                return 1;
            }
        };
    term.print(&format!("\n{}\n", guide::guided_prefs_text(&proposal)));
    if !proposal.notes.trim().is_empty() {
        term.print(&format!("Notes: {}\n", proposal.notes));
    }
    match term.read_line("Continue with this proposal? [Y/n] ") {
        Ok(Input::Text(text)) => {
            let answer = text.trim().to_ascii_lowercase();
            if answer == "n" || answer == "no" {
                term.print("Aborted; nothing written.\n");
                return 130;
            }
        }
        Ok(Input::Cancel) => return 130,
        Err(e) => {
            term.print_err(&format!("error: {e}\n"));
            return 1;
        }
    }
    rec.proposal = Some(proposal_json(&proposal));
    let plain = plain_args_from_proposal(args, &proposal);
    create_inner(
        &plain,
        file,
        env,
        |system, user| ask(system, user),
        out,
        err,
        rec,
    )
}

/// `skillgen update <path> [--yes]`: `run` is the update pipeline with real or fake deps.
/// Exit 0 ok (dry run, nothing to update, written), 1 runtime failure, 2 unreadable path.
pub fn update(
    path: &Path,
    yes: bool,
    run: impl FnOnce(&Skill) -> Result<Vec<UpdateItem>, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    update_inner(path, yes, run, out, err, &mut json::UpdateJson::default())
}

fn update_inner(
    path: &Path,
    yes: bool,
    run: impl FnOnce(&Skill) -> Result<Vec<UpdateItem>, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    rec: &mut json::UpdateJson,
) -> i32 {
    let (file, _) = crate::lint_cmd::resolve(path);
    rec.path = file.display().to_string();
    let (skill, raw) = match load_skill(&file) {
        Ok(x) => x,
        Err(ExportError::Io(e)) => {
            return fail(
                err,
                &mut rec.error,
                format!("cannot read {}: {e}", file.display()),
                2,
            )
        }
        Err(e) => return fail(err, &mut rec.error, format!("error: {e}"), 1),
    };
    let items = match run(&skill) {
        Ok(items) => items,
        Err(e) => {
            return fail(
                err,
                &mut rec.error,
                format!("error: analysis failed: {e}"),
                1,
            )
        }
    };
    rec.items = items.iter().map(json::item).collect();
    for item in &items {
        let _ = writeln!(out, "{}", item_row(item));
    }
    if !items.iter().any(|i| i.accepted && i.change.is_some()) {
        let msg = if items
            .iter()
            .any(|i| matches!(i.verdict, Verdict::Outdated { .. }))
        {
            "Nothing to update: no change could be proposed for the outdated claims"
        } else {
            NOTHING_TO_UPDATE
        };
        let _ = writeln!(out, "{msg}");
        return 0;
    }
    let (new_text, diff) = match preview(&raw, &skill, &items) {
        Ok(x) => x,
        Err(e) => {
            return fail(
                err,
                &mut rec.error,
                format!("error: cannot build the preview: {e}"),
                1,
            )
        }
    };
    rec.diff = json::unified_diff(&file.display().to_string(), &diff);
    let _ = writeln!(out, "\nDiff: {}", file.display());
    for d in &diff {
        let _ = match d {
            DiffLine::Same(l) => writeln!(out, "  {l}"),
            DiffLine::Removed(l) => writeln!(out, "- {l}"),
            DiffLine::Added(l) => writeln!(out, "+ {l}"),
        };
    }
    if !yes {
        let _ = writeln!(out, "\ndry run: pass --yes to write");
        return 0;
    }
    match save_text(&file, &new_text) {
        Ok(()) => {
            rec.written = true;
            let _ = writeln!(out, "Updated {}\n{RELOAD_HINT}", file.display());
            0
        }
        Err(e) => fail(
            err,
            &mut rec.error,
            format!("error: cannot write {}: {e}", file.display()),
            1,
        ),
    }
}

/// `skillgen suggest <path> --json`: same exit codes as [`suggest`]; one JSON object on `out`.
pub fn suggest_json(
    path: &Path,
    search: Option<&dyn WebSearch>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut rec = json::SuggestJson::default();
    let code = json::to_stderr(err, |o, e| suggest_inner(path, search, ask, o, e, &mut rec));
    rec.ok = code == 0;
    json::emit(out, "suggest", &rec);
    code
}

/// `skillgen create ... --json`: same exit codes as [`create`]; one JSON object on `out`.
pub fn create_json(
    args: &CreateArgs,
    file: &FileConfig,
    env: &dyn Fn(&str) -> Option<String>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut rec = json::CreateJson {
        dry_run: args.dry_run,
        ..Default::default()
    };
    let code = json::to_stderr(err, |o, e| {
        create_inner(args, file, env, ask, o, e, &mut rec)
    });
    rec.ok = code == 0;
    json::emit(out, "create", &rec);
    code
}

/// `skillgen update <path> [--yes] --json`: same exit codes as [`update`]; one JSON object on `out`.
pub fn update_json(
    path: &Path,
    yes: bool,
    run: impl FnOnce(&Skill) -> Result<Vec<UpdateItem>, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut rec = json::UpdateJson::default();
    let code = json::to_stderr(err, |o, e| update_inner(path, yes, run, o, e, &mut rec));
    rec.ok = code == 0;
    json::emit(out, "update", &rec);
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_research::{Finding, ResearchError, Source};
    use skillgen_update::patch::Change;
    use skillgen_update::{Claim, Verdict};
    use std::cell::Cell;

    const SIX: &str = "## Activation Contract\n\na\n\n## Hard Rules\n\nb\n\n## Decision Gates\n\nc\n\n## Execution Steps\n\nd\n\n## Output Contract\n\ne\n\n## References\n\nf";

    fn reply() -> String {
        format!("DESCRIPTION: Trigger: demo. Does it.\n\n{SIX}")
    }

    fn cargs(name: &str, out: &Path) -> CreateArgs {
        CreateArgs {
            name: Some(name.into()),
            purpose: Some("Do things".into()),
            out: Some(out.display().to_string()),
            ..Default::default()
        }
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn run_create(
        args: &CreateArgs,
        file: &FileConfig,
        env: &dyn Fn(&str) -> Option<String>,
        reply: &str,
    ) -> (i32, String, String, bool) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let called = Cell::new(false);
        let code = create(
            args,
            file,
            env,
            |_, _| {
                called.set(true);
                Ok(reply.to_string())
            },
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            called.get(),
        )
    }

    // ---- create: args ----

    #[test]
    fn parse_create_reads_every_flag() {
        let a = parse_create(&[
            "--name",
            "n",
            "--purpose",
            "p q",
            "--stack",
            "s",
            "--level",
            "l",
            "--language",
            "es",
            "--out",
            "/o",
            "--overwrite",
            "--dry-run",
        ])
        .unwrap();
        assert_eq!(
            a,
            CreateArgs {
                name: Some("n".into()),
                purpose: Some("p q".into()),
                stack: Some("s".into()),
                level: Some("l".into()),
                language: Some("es".into()),
                out: Some("/o".into()),
                overwrite: true,
                dry_run: true,
                ..Default::default()
            }
        );
        assert_eq!(parse_create(&[]), Some(CreateArgs::default()));
    }

    #[test]
    fn parse_create_rejects_unknown_repeated_valueless_and_positional() {
        for bad in [
            &["--nme", "x"][..],
            &["--name"],
            &["--name", "--purpose", "p"],
            &["--name", "a", "--name", "b"],
            &["--overwrite", "--overwrite"],
            &["extra"],
            &["--dry-run", "x"],
        ] {
            assert_eq!(parse_create(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parse_update_takes_one_path_and_optional_yes() {
        assert_eq!(parse_update(&["a/b"]), Some(("a/b".into(), false)));
        assert_eq!(parse_update(&["a/b", "--yes"]), Some(("a/b".into(), true)));
        assert_eq!(parse_update(&["--yes", "a/b"]), Some(("a/b".into(), true)));
        for bad in [
            &[][..],
            &["--yes"],
            &["a", "b"],
            &["a", "--yes", "--yes"],
            &["a", "--force"],
        ] {
            assert_eq!(parse_update(bad), None, "{bad:?}");
        }
    }

    // ---- create: behavior ----

    #[test]
    fn create_writes_gentle_skill_prints_lint_and_hint() {
        let d = tempfile::tempdir().unwrap();
        let (code, out, err, _) = run_create(
            &cargs("demo", d.path()),
            &FileConfig::default(),
            &no_env,
            &reply(),
        );
        let path = d.path().join("demo").join("SKILL.md");
        assert_eq!(code, 0, "{out}{err}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("---\nname: demo\ndescription: \"Trigger: demo. Does it.\"\nlicense: Apache-2.0\nmetadata:\n  author: skillgen\n  version: \"1.0\"\n---"), "{text}");
        assert!(text.contains("## References"));
        let lines: Vec<&str> = out.lines().collect();
        assert!(
            lines[0].starts_with("summary: 0 errors, 0 warnings, ~"),
            "{out}"
        );
        assert_eq!(lines[1], format!("Saved {}", path.display()));
        assert_eq!(lines[2], RELOAD_HINT);
        assert_eq!(err, "");
    }

    #[test]
    fn create_passes_form_defaults_and_flags_into_the_prompt() {
        let d = tempfile::tempdir().unwrap();
        let seen = std::cell::RefCell::new(String::new());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut a = cargs("demo", d.path());
        a.stack = Some("clap".into());
        let code = create(
            &a,
            &FileConfig::default(),
            &no_env,
            |_, u| {
                *seen.borrow_mut() = u.to_string();
                Ok(reply())
            },
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0);
        let u = seen.into_inner();
        for needle in ["demo", "Do things", "clap", "intermediate", "English"] {
            assert!(u.contains(needle), "{u} lacks {needle}");
        }
        a.level = Some("expert".into());
        a.language = Some("Spanish".into());
        a.overwrite = true;
        let seen = std::cell::RefCell::new(String::new());
        create(
            &a,
            &FileConfig::default(),
            &no_env,
            |_, u| {
                *seen.borrow_mut() = u.to_string();
                Ok(reply())
            },
            &mut out,
            &mut err,
        );
        let u = seen.into_inner();
        assert!(u.contains("expert") && u.contains("Spanish"), "{u}");
    }

    #[test]
    fn create_refuses_to_overwrite_without_the_flag_and_replaces_with_it() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("demo").join("SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "old").unwrap();
        let (code, out, err, called) = run_create(
            &cargs("demo", d.path()),
            &FileConfig::default(),
            &no_env,
            &reply(),
        );
        assert_eq!(code, 1, "{out}");
        assert!(!called, "no LLM call when the file already exists");
        assert!(
            err.contains("already exists") && err.contains("--overwrite"),
            "{err}"
        );
        assert!(!out.contains(RELOAD_HINT));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        let mut a = cargs("demo", d.path());
        a.overwrite = true;
        let (code, out, _, _) = run_create(&a, &FileConfig::default(), &no_env, &reply());
        assert_eq!(code, 0, "{out}");
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("Trigger: demo"));
        assert!(out.contains(RELOAD_HINT));
    }

    #[test]
    fn create_dry_run_prints_the_skill_and_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut a = cargs("demo", d.path());
        a.dry_run = true;
        let (code, out, err, _) = run_create(&a, &FileConfig::default(), &no_env, &reply());
        assert_eq!(code, 0, "{err}");
        assert!(
            out.starts_with("---\nname: demo\n") && out.contains("## References"),
            "{out}"
        );
        assert!(!out.contains(RELOAD_HINT) && !err.contains(RELOAD_HINT));
        assert!(
            err.contains("summary: 0 errors"),
            "lint report goes to stderr in a dry run: {err}"
        );
        assert!(!d.path().join("demo").exists());
    }

    #[test]
    fn create_with_lint_errors_writes_nothing_and_exits_one() {
        let d = tempfile::tempdir().unwrap();
        let big = format!("DESCRIPTION: Trigger: t. d.\n\n{SIX}\n{}", "x".repeat(5000));
        let (code, out, err, _) = run_create(
            &cargs("demo", d.path()),
            &FileConfig::default(),
            &no_env,
            &big,
        );
        assert_eq!(code, 1);
        assert!(
            out.lines()
                .next()
                .unwrap()
                .starts_with("ERROR budget-hard: "),
            "{out}"
        );
        assert!(out.contains("summary: 1 errors"), "{out}");
        assert!(
            err.contains("not written") && err.contains("no interactive confirmation"),
            "{err}"
        );
        assert!(!out.contains(RELOAD_HINT));
        assert!(!d.path().join("demo").exists());
    }

    #[test]
    fn create_validation_errors_exit_two_without_calling_the_llm() {
        let d = tempfile::tempdir().unwrap();
        for (a, needle) in [
            (
                CreateArgs {
                    purpose: Some("p".into()),
                    ..cargs("x", d.path())
                }
                .with_name(None),
                "invalid skill name",
            ),
            (cargs("Bad Name", d.path()), "invalid skill name"),
            (
                CreateArgs {
                    purpose: None,
                    ..cargs("ok", d.path())
                },
                "purpose must not be empty",
            ),
        ] {
            let (code, out, err, called) =
                run_create(&a, &FileConfig::default(), &no_env, &reply());
            assert_eq!((code, out.as_str(), called), (2, "", false), "{err}");
            assert!(err.contains(needle), "{err}");
        }
    }

    impl CreateArgs {
        fn with_name(mut self, n: Option<String>) -> Self {
            self.name = n;
            self
        }
    }

    #[test]
    fn create_llm_or_reply_failure_exits_one() {
        let d = tempfile::tempdir().unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = create(
            &cargs("demo", d.path()),
            &FileConfig::default(),
            &no_env,
            |_, _| Err("LLM_API_KEY is not set".into()),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(String::from_utf8(err)
            .unwrap()
            .contains("LLM_API_KEY is not set"));
        let (code, _, err, _) = run_create(
            &cargs("demo", d.path()),
            &FileConfig::default(),
            &no_env,
            "no description",
        );
        assert_eq!(code, 1);
        assert!(err.contains("DESCRIPTION"), "{err}");
        assert!(!d.path().join("demo").exists());
    }

    #[test]
    fn create_out_flag_beats_env_toml_and_default() {
        let d = tempfile::tempdir().unwrap();
        let (flag, envd, toml, home) = (
            d.path().join("flag"),
            d.path().join("env"),
            d.path().join("toml"),
            d.path().join("home"),
        );
        let file = FileConfig {
            out_dir: Some(toml.display().to_string()),
            ..Default::default()
        };
        let (e, h) = (envd.display().to_string(), home.display().to_string());
        let env = move |k: &str| match k {
            "SKILLGEN_OUT_DIR" => Some(e.clone()),
            "HOME" => Some(h.clone()),
            _ => None,
        };
        let mut a = cargs("demo", &flag);
        assert_eq!(run_create(&a, &file, &env, &reply()).0, 0);
        assert!(flag.join("demo/SKILL.md").exists());
        a.out = None;
        assert_eq!(run_create(&a, &file, &env, &reply()).0, 0);
        assert!(envd.join("demo/SKILL.md").exists());
        let h = home.display().to_string();
        let only_home = move |k: &str| (k == "HOME").then(|| h.clone());
        assert_eq!(run_create(&a, &file, &only_home, &reply()).0, 0);
        assert!(toml.join("demo/SKILL.md").exists());
        assert_eq!(
            run_create(&a, &FileConfig::default(), &only_home, &reply()).0,
            0
        );
        assert!(home.join(".agents/skills/demo/SKILL.md").exists());
    }

    // ---- update ----

    const RAW: &str = "---\nname: demo\ndescription: \"Demo\"\nlicense: MIT\nx-custom: keep me\nmetadata:\n  author: jane\n  version: \"1.0\"\n---\n\nUse clap 3 for args.\n\nUse react 17 for UI.\n";

    fn setup() -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("demo");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), RAW).unwrap();
        (d, folder)
    }

    fn claim(subject: &str, text: &str) -> Claim {
        Claim {
            text: text.into(),
            registry: "crates.io".into(),
            subject: subject.into(),
            stated_version: "3".into(),
        }
    }

    fn outdated(subject: &str, text: &str, new: Option<&str>) -> UpdateItem {
        let c = claim(subject, text);
        let url = format!("https://crates.io/crates/{subject}");
        let change = new.map(|n| Change {
            claim: c.clone(),
            old: text.into(),
            new: n.into(),
            source_url: url.clone(),
        });
        UpdateItem {
            claim: c,
            verdict: Verdict::Outdated {
                latest: "4.6.10".into(),
                source_url: url,
                note: None,
            },
            accepted: change.is_some(),
            error: change.is_none().then(|| "model down".into()),
            change,
        }
    }

    fn items() -> Vec<UpdateItem> {
        vec![
            outdated("clap", "Use clap 3 for args.", Some("Use clap 4 for args.")),
            UpdateItem {
                claim: claim("tokio", "x"),
                verdict: Verdict::Unverified {
                    reason: "no source".into(),
                },
                change: None,
                error: None,
                accepted: false,
            },
            outdated("react", "Use react 17 for UI.", None),
        ]
    }

    fn run_update(path: &Path, yes: bool, items: Vec<UpdateItem>) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = update(
            path,
            yes,
            |s| {
                assert_eq!(s.name, "demo");
                Ok(items)
            },
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn update_without_yes_prints_rows_sources_and_diff_and_never_writes() {
        let (_d, folder) = setup();
        let (code, out, err) = run_update(&folder, false, items());
        assert_eq!(code, 0, "{err}");
        for row in items().iter().map(crate::update::item_row) {
            assert!(out.contains(&row), "{out} lacks {row}");
        }
        assert!(
            out.contains("      source: https://crates.io/crates/clap"),
            "{out}"
        );
        assert!(
            out.contains("\n- Use clap 3 for args.\n+ Use clap 4 for args.\n"),
            "{out}"
        );
        assert!(out.contains("\n  Use react 17 for UI.\n"), "{out}");
        assert_eq!(out.lines().last().unwrap(), "dry run: pass --yes to write");
        assert!(!out.contains(RELOAD_HINT));
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            RAW
        );
    }

    #[test]
    fn update_with_yes_writes_exactly_the_accepted_changes_and_keeps_frontmatter() {
        let (_d, folder) = setup();
        let file = folder.join("SKILL.md");
        let (code, out, err) = run_update(&file, true, items());
        assert_eq!(code, 0, "{err}");
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(
            written.contains("Use clap 4 for args.") && written.contains("Use react 17 for UI."),
            "{written}"
        );
        assert!(written.starts_with("---\nname: demo\ndescription: \"Demo\"\nlicense: MIT\nx-custom: keep me\nmetadata:\n  author: jane\n"), "{written}");
        let tail: Vec<&str> = out.lines().rev().take(2).collect();
        assert_eq!(
            tail,
            [
                RELOAD_HINT.to_string(),
                format!("Updated {}", file.display())
            ]
        );
        assert!(!out.contains("dry run"));
    }

    #[test]
    fn update_with_nothing_to_change_says_so_and_never_writes() {
        let (_d, folder) = setup();
        for yes in [false, true] {
            let (code, out, _) = run_update(&folder, yes, vec![]);
            assert_eq!(code, 0);
            assert!(out.contains("Nothing to update"), "{out}");
            assert!(!out.contains(RELOAD_HINT) && !out.contains("dry run"));
            let (code, out, _) =
                run_update(&folder, yes, vec![items()[1].clone(), items()[2].clone()]);
            assert_eq!(code, 0);
            assert!(
                out.contains("Nothing to update") && out.contains("tokio"),
                "{out}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            RAW
        );
    }

    #[test]
    fn update_unreadable_path_exits_two_and_parse_or_pipeline_errors_exit_one() {
        let d = tempfile::tempdir().unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let called = Cell::new(false);
        let code = update(
            &d.path().join("missing"),
            true,
            |_| {
                called.set(true);
                Ok(vec![])
            },
            &mut out,
            &mut err,
        );
        assert_eq!((code, called.get()), (2, false));
        assert!(String::from_utf8(err).unwrap().starts_with("cannot read "));
        let bad = d.path().join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("SKILL.md"), "no frontmatter").unwrap();
        let (code, _, err) = run_update(&bad, true, vec![]);
        assert_eq!(code, 1, "{err}");
        let (_d2, folder) = setup();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = update(
            &folder,
            true,
            |_| Err("LLM_API_KEY is not set".into()),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(String::from_utf8(err)
            .unwrap()
            .contains("LLM_API_KEY is not set"));
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            RAW
        );
    }

    struct FakeCrates;
    impl Source for FakeCrates {
        fn name(&self) -> &'static str {
            "crates.io"
        }
        fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
            Ok(Some(Finding {
                subject: subject.into(),
                latest: "4.6.10".into(),
                source_url: format!("https://crates.io/crates/{subject}"),
                note: None,
            }))
        }
    }

    // ---- suggest ----

    struct FakeWeb(Vec<skillgen_research::Hit>);
    impl WebSearch for FakeWeb {
        fn search(
            &self,
            _q: &str,
            _n: usize,
        ) -> Result<Vec<skillgen_research::Hit>, ResearchError> {
            Ok(self.0.clone())
        }
    }
    fn web() -> FakeWeb {
        FakeWeb(vec![
            skillgen_research::Hit {
                title: "Clap guide".into(),
                url: "https://hit.test/1".into(),
                content: "completions".into(),
                score: None,
            },
            skillgen_research::Hit {
                title: "Errors".into(),
                url: "https://hit.test/2".into(),
                content: "thiserror".into(),
                score: None,
            },
        ])
    }
    const TOPICS: &str = r#"[
        {"title":"Shell completions","why":"users expect them","evidence_url":"https://hit.test/1"},
        {"title":"Invented","why":"w","evidence_url":"https://made.up/page"},
        {"title":"Typed errors","why":"libraries prefer thiserror","evidence_url":"https://hit.test/2"}
    ]"#;

    /// Every file under `dir` with its bytes, to prove a run wrote nothing.
    fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p.clone());
                    out.push((p, vec![]));
                } else {
                    let b = std::fs::read(&p).unwrap();
                    out.push((p, b));
                }
            }
        }
        out.sort();
        out
    }

    fn run_suggest(
        path: &Path,
        search: Option<&dyn WebSearch>,
        reply: Result<&str, &str>,
    ) -> (i32, String, String, usize) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let calls = Cell::new(0);
        let code = suggest(
            path,
            search,
            |_, _| {
                calls.set(calls.get() + 1);
                reply.map(str::to_string).map_err(str::to_string)
            },
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            calls.get(),
        )
    }

    #[test]
    fn parse_suggest_takes_exactly_one_path() {
        assert_eq!(parse_suggest(&["a/b"]), Some("a/b".into()));
        for bad in [&[][..], &["a", "b"], &["--yes"], &["a", "--yes"]] {
            assert_eq!(parse_suggest(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn suggest_without_tavily_exits_one_and_never_calls_the_llm() {
        let (d, folder) = setup();
        let before = snapshot(d.path());
        let (code, out, err, calls) = run_suggest(&folder, None, Ok(TOPICS));
        assert_eq!((code, out.as_str(), calls), (1, "", 0));
        assert_eq!(err, format!("{SUGGEST_NEEDS_TAVILY}\n"));
        assert_eq!(
            SUGGEST_NEEDS_TAVILY,
            "suggest needs TAVILY_API_KEY (web search is the market source)"
        );
        assert_eq!(snapshot(d.path()), before);
    }

    #[test]
    fn suggest_prints_cited_topics_drops_invented_and_writes_nothing() {
        let (d, folder) = setup();
        let before = snapshot(d.path());
        let w = web();
        for path in [folder.clone(), folder.join("SKILL.md")] {
            let (code, out, err, calls) = run_suggest(&path, Some(&w), Ok(TOPICS));
            assert_eq!((code, err.as_str(), calls), (0, "", 1));
            assert_eq!(
                out,
                "- Shell completions\n  users expect them\n  source: https://hit.test/1\n\
                 - Typed errors\n  libraries prefer thiserror\n  source: https://hit.test/2\n\
                 Suggestions: 2 topics\n"
            );
            assert!(!out.contains("made.up") && !out.contains("Invented"));
        }
        assert_eq!(snapshot(d.path()), before, "suggest never writes");
    }

    #[test]
    fn suggest_with_no_topics_says_so_and_exits_zero() {
        let (d, folder) = setup();
        let before = snapshot(d.path());
        let only_invented =
            r#"[{"title":"Invented","why":"w","evidence_url":"https://made.up/page"}]"#;
        let (code, out, err, _) = run_suggest(&folder, Some(&web()), Ok(only_invented));
        assert_eq!((code, err.as_str()), (0, ""));
        assert_eq!(out, format!("{NO_NEW_TOPICS}\nSuggestions: none\n"));
        assert_eq!(snapshot(d.path()), before);
    }

    #[test]
    fn suggest_runtime_failures_exit_one_and_unreadable_path_exits_two() {
        let (d, folder) = setup();
        let before = snapshot(d.path());
        let (code, out, err, _) = run_suggest(&folder, Some(&web()), Err("LLM_API_KEY is not set"));
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(
            err.starts_with("error: ") && err.contains("LLM_API_KEY is not set"),
            "{err}"
        );
        let (code, _, err, _) = run_suggest(&folder, Some(&web()), Ok("not json"));
        assert_eq!(code, 1, "{err}");
        let (code, _, err, _) = run_suggest(&folder, Some(&FakeWeb(vec![])), Ok(TOPICS));
        assert!(code == 1 && err.contains("no results"), "{err}");
        let (code, out, err, calls) =
            run_suggest(&d.path().join("missing"), Some(&web()), Ok(TOPICS));
        assert_eq!((code, out.as_str(), calls), (2, "", 0));
        assert!(err.starts_with("cannot read "), "{err}");
        // An unreadable path is a usage problem even without the key.
        assert_eq!(
            run_suggest(&d.path().join("missing"), None, Ok(TOPICS)).0,
            2
        );
        let bad = d.path().join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("SKILL.md"), "no frontmatter").unwrap();
        let before_bad = snapshot(d.path());
        assert_eq!(run_suggest(&bad, Some(&web()), Ok(TOPICS)).0, 1);
        assert_eq!(snapshot(d.path()), before_bad);
        assert_ne!(before, before_bad);
    }

    #[test]
    fn update_runs_the_real_pipeline_with_fake_ask_and_source() {
        let (_d, folder) = setup();
        let ask = |system: &str, _: &str| -> Result<String, String> {
            if system.contains("extract") {
                Ok(r#"[{"text":"Use clap 3 for args.","registry":"crates.io","subject":"clap","stated_version":"3"}]"#.into())
            } else {
                Ok("Use clap 4 for args.".into())
            }
        };
        let sources: Vec<Box<dyn Source>> = vec![Box::new(FakeCrates)];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = update(
            &folder,
            true,
            |s| skillgen_update::run_update_with_web(s, ask, &sources, None),
            &mut out,
            &mut err,
        );
        let out = String::from_utf8(out).unwrap();
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains("clap (crates.io): 3 -> 4.6.10 · outdated")
                && out.contains("source: https://crates.io/crates/clap"),
            "{out}"
        );
        let written = std::fs::read_to_string(folder.join("SKILL.md")).unwrap();
        assert!(
            written.contains("Use clap 4 for args.") && written.contains("x-custom: keep me"),
            "{written}"
        );
    }

    // ---- --json ----

    use crate::json::test_support::{keys_of, one_object, sorted};
    use serde_json::Value;

    const CREATE_KEYS: &[&str] = &[
        "ok", "path", "written", "dry_run", "lint", "error", "proposal",
    ];
    const UPDATE_KEYS: &[&str] = &["ok", "path", "written", "items", "diff", "error"];
    const ITEM_KEYS: &[&str] = &[
        "subject",
        "registry",
        "stated",
        "verdict",
        "latest",
        "source_url",
        "reason",
        "changed",
        "old",
        "new",
    ];
    const SUGGEST_KEYS: &[&str] = &["ok", "path", "suggestions", "error"];

    fn run_create_json(args: &CreateArgs, reply: &str) -> (i32, String, String, bool) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let called = Cell::new(false);
        let code = create_json(
            args,
            &FileConfig::default(),
            &no_env,
            |_, _| {
                called.set(true);
                Ok(reply.to_string())
            },
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            called.get(),
        )
    }

    #[test]
    fn create_json_writes_and_emits_one_object_with_lint() {
        let d = tempfile::tempdir().unwrap();
        let (code, out, err, _) = run_create_json(&cargs("demo", d.path()), &reply());
        let path = d.path().join("demo").join("SKILL.md");
        assert_eq!(code, 0, "{out}{err}");
        let v = one_object(&out, "create", CREATE_KEYS);
        assert_eq!(v["ok"], true);
        assert_eq!(v["path"], path.display().to_string());
        assert_eq!(
            (
                v["written"].clone(),
                v["dry_run"].clone(),
                v["error"].clone()
            ),
            (Value::Bool(true), Value::Bool(false), Value::Null)
        );
        assert_eq!(
            keys_of(&v["lint"]),
            sorted(&["errors", "warnings", "tokens", "findings"])
        );
        assert_eq!(
            (v["lint"]["errors"].as_u64(), v["lint"]["warnings"].as_u64()),
            (Some(0), Some(0))
        );
        assert!(v["lint"]["tokens"].as_u64().unwrap() > 0);
        assert!(v["lint"]["findings"].as_array().unwrap().is_empty());
        assert!(path.exists());
        // The human text moved to stderr, unchanged.
        assert!(
            err.contains("summary: 0 errors, 0 warnings")
                && err.contains(&format!("Saved {}", path.display()))
                && err.contains(RELOAD_HINT),
            "{err}"
        );
        // Text mode is unchanged.
        let d2 = tempfile::tempdir().unwrap();
        let (code, out, _, _) = run_create(
            &cargs("demo", d2.path()),
            &FileConfig::default(),
            &no_env,
            &reply(),
        );
        assert_eq!(code, 0);
        assert!(
            out.starts_with("summary: 0 errors") && out.contains("Saved ") && !out.contains('{'),
            "{out}"
        );
    }

    #[test]
    fn create_json_dry_run_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut a = cargs("demo", d.path());
        a.dry_run = true;
        let (code, out, err, _) = run_create_json(&a, &reply());
        assert_eq!(code, 0, "{err}");
        let v = one_object(&out, "create", CREATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["dry_run"].clone(), v["written"].clone()),
            (Value::Bool(true), Value::Bool(true), Value::Bool(false))
        );
        assert!(
            err.contains("name: demo") && err.contains("summary: 0 errors"),
            "{err}"
        );
        assert!(!d.path().join("demo").exists());
    }

    #[test]
    fn create_json_lint_errors_are_ok_false_exit_one_with_findings() {
        let d = tempfile::tempdir().unwrap();
        let big = format!("DESCRIPTION: Trigger: t. d.\n\n{SIX}\n{}", "x".repeat(5000));
        let (code, out, err, _) = run_create_json(&cargs("demo", d.path()), &big);
        assert_eq!(code, 1, "{err}");
        let v = one_object(&out, "create", CREATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["written"].clone()),
            (Value::Bool(false), Value::Bool(false))
        );
        assert!(
            v["error"].as_str().unwrap().contains("not written"),
            "{out}"
        );
        assert_eq!(v["lint"]["errors"], 1);
        let f = &v["lint"]["findings"][0];
        assert_eq!(keys_of(f), sorted(&["severity", "code", "message"]));
        assert_eq!(
            (f["severity"].as_str(), f["code"].as_str()),
            (Some("error"), Some("budget-hard"))
        );
        assert!(!f["message"].as_str().unwrap().is_empty());
        assert!(
            err.contains("ERROR budget-hard: ") && err.contains("error: not written"),
            "{err}"
        );
        assert!(!d.path().join("demo").exists());
    }

    #[test]
    fn create_json_refusals_set_error_and_keep_exit_codes() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("demo").join("SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "old").unwrap();
        let (code, out, err, called) = run_create_json(&cargs("demo", d.path()), &reply());
        assert_eq!((code, called), (1, false));
        let v = one_object(&out, "create", CREATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["written"].clone(), v["lint"].clone()),
            (Value::Bool(false), Value::Bool(false), Value::Null)
        );
        assert_eq!(v["path"], path.display().to_string());
        assert!(
            v["error"].as_str().unwrap().contains("already exists"),
            "{out}"
        );
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        let (code, out, err, called) = run_create_json(&cargs("Bad Name", d.path()), &reply());
        assert_eq!((code, called), (2, false));
        let v = one_object(&out, "create", CREATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["path"].clone()),
            (Value::Bool(false), Value::Null)
        );
        assert!(
            v["error"].as_str().unwrap().contains("invalid skill name")
                && err.contains("invalid skill name"),
            "{out}{err}"
        );
    }

    fn run_update_json(path: &Path, yes: bool, items: Vec<UpdateItem>) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = update_json(path, yes, |_| Ok(items), &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn update_json_without_yes_reports_items_and_diff_and_never_writes() {
        let (_d, folder) = setup();
        let (code, out, err) = run_update_json(&folder, false, items());
        assert_eq!(code, 0, "{err}");
        let v = one_object(&out, "update", UPDATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["written"].clone(), v["error"].clone()),
            (Value::Bool(true), Value::Bool(false), Value::Null)
        );
        assert_eq!(v["path"], folder.join("SKILL.md").display().to_string());
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        for i in items {
            assert_eq!(keys_of(i), sorted(ITEM_KEYS));
        }
        assert_eq!(items[0]["subject"], "clap");
        assert_eq!(items[0]["registry"], "crates.io");
        assert_eq!(items[0]["stated"], "3");
        assert_eq!(items[0]["verdict"], "outdated");
        assert_eq!(items[0]["latest"], "4.6.10");
        assert_eq!(items[0]["source_url"], "https://crates.io/crates/clap");
        assert_eq!(
            (items[0]["changed"].clone(), items[0]["reason"].clone()),
            (Value::Bool(true), Value::Null)
        );
        assert_eq!(
            (items[0]["old"].as_str(), items[0]["new"].as_str()),
            (Some("Use clap 3 for args."), Some("Use clap 4 for args."))
        );
        assert_eq!(
            (items[1]["verdict"].as_str(), items[1]["reason"].as_str()),
            (Some("unverified"), Some("no source"))
        );
        assert_eq!(
            (
                items[1]["latest"].clone(),
                items[1]["source_url"].clone(),
                items[1]["changed"].clone()
            ),
            (Value::Null, Value::Null, Value::Bool(false))
        );
        assert_eq!(
            (
                items[2]["verdict"].as_str(),
                items[2]["reason"].as_str(),
                items[2]["changed"].as_bool()
            ),
            (Some("outdated"), Some("model down"), Some(false))
        );
        assert_eq!(
            (items[2]["old"].clone(), items[2]["new"].clone()),
            (Value::Null, Value::Null)
        );
        let diff = v["diff"].as_str().unwrap();
        assert!(
            diff.starts_with("--- ") && diff.contains("\n+++ ") && diff.contains("\n@@ -"),
            "{diff}"
        );
        assert!(
            diff.contains("\n-Use clap 3 for args.\n+Use clap 4 for args.\n")
                && diff.contains("\n Use react 17 for UI.\n"),
            "{diff}"
        );
        assert!(
            err.contains("dry run: pass --yes to write") && err.contains("- Use clap 3 for args."),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            RAW
        );
    }

    #[test]
    fn update_json_with_yes_writes_and_nothing_to_update_has_empty_diff() {
        let (_d, folder) = setup();
        let (code, out, err) = run_update_json(&folder, true, items());
        assert_eq!(code, 0, "{err}");
        let v = one_object(&out, "update", UPDATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["written"].clone()),
            (Value::Bool(true), Value::Bool(true))
        );
        assert!(std::fs::read_to_string(folder.join("SKILL.md"))
            .unwrap()
            .contains("Use clap 4 for args."));
        assert!(
            err.contains("Updated ") && err.contains(RELOAD_HINT),
            "{err}"
        );
        let (_d, folder) = setup();
        for yes in [false, true] {
            let (code, out, err) = run_update_json(&folder, yes, vec![]);
            assert_eq!(code, 0);
            let v = one_object(&out, "update", UPDATE_KEYS);
            assert_eq!(
                (v["ok"].clone(), v["written"].clone(), v["diff"].clone()),
                (Value::Bool(true), Value::Bool(false), Value::from(""))
            );
            assert!(v["items"].as_array().unwrap().is_empty());
            assert!(err.contains("Nothing to update"), "{err}");
        }
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            RAW
        );
    }

    #[test]
    fn update_json_failures_keep_exit_codes_and_set_error() {
        let d = tempfile::tempdir().unwrap();
        let (code, out, err) = run_update_json(&d.path().join("missing"), true, vec![]);
        assert_eq!(code, 2);
        let v = one_object(&out, "update", UPDATE_KEYS);
        assert_eq!(v["ok"], false);
        assert!(
            v["error"].as_str().unwrap().starts_with("cannot read ")
                && err.starts_with("cannot read "),
            "{out}{err}"
        );
        let (_d2, folder) = setup();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = update_json(
            &folder,
            true,
            |_| Err("LLM_API_KEY is not set".into()),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        let v = one_object(&String::from_utf8(out).unwrap(), "update", UPDATE_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["written"].clone()),
            (Value::Bool(false), Value::Bool(false))
        );
        assert_eq!(v["error"], "analysis failed: LLM_API_KEY is not set");
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            RAW
        );
    }

    fn run_suggest_json(
        path: &Path,
        search: Option<&dyn WebSearch>,
        reply: &str,
    ) -> (i32, String, String, usize) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let calls = Cell::new(0);
        let code = suggest_json(
            path,
            search,
            |_, _| {
                calls.set(calls.get() + 1);
                Ok(reply.to_string())
            },
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            calls.get(),
        )
    }

    #[test]
    fn suggest_json_lists_cited_topics_and_writes_nothing() {
        let (d, folder) = setup();
        let before = snapshot(d.path());
        let (code, out, err, _) = run_suggest_json(&folder, Some(&web()), TOPICS);
        assert_eq!(code, 0, "{err}");
        let v = one_object(&out, "suggest", SUGGEST_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["error"].clone()),
            (Value::Bool(true), Value::Null)
        );
        assert_eq!(v["path"], folder.join("SKILL.md").display().to_string());
        let s = v["suggestions"].as_array().unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(keys_of(&s[0]), sorted(&["title", "why", "evidence_url"]));
        assert_eq!(
            (s[0]["title"].as_str(), s[0]["evidence_url"].as_str()),
            (Some("Shell completions"), Some("https://hit.test/1"))
        );
        assert_eq!(s[1]["why"], "libraries prefer thiserror");
        assert!(err.contains("Suggestions: 2 topics"), "{err}");
        assert_eq!(snapshot(d.path()), before);
    }

    #[test]
    fn suggest_json_without_tavily_or_path_keeps_exit_codes() {
        let (d, folder) = setup();
        let (code, out, err, calls) = run_suggest_json(&folder, None, TOPICS);
        assert_eq!((code, calls), (1, 0));
        let v = one_object(&out, "suggest", SUGGEST_KEYS);
        assert_eq!(
            (v["ok"].clone(), v["error"].as_str()),
            (Value::Bool(false), Some(SUGGEST_NEEDS_TAVILY))
        );
        assert!(v["suggestions"].as_array().unwrap().is_empty());
        assert_eq!(err, format!("{SUGGEST_NEEDS_TAVILY}\n"));
        let (code, out, _, _) = run_suggest_json(&d.path().join("missing"), Some(&web()), TOPICS);
        assert_eq!(code, 2);
        assert_eq!(one_object(&out, "suggest", SUGGEST_KEYS)["ok"], false);
    }

    // ---- AI-guided creation (S18) ----

    const INTERVIEW_JSON: &str = r#"{"summary":"A skill for building CLIs","questions":[
        {"id":"audience","question":"Who is it for?","why":"the level differs","suggestions":["juniors","senior devs"]},
        {"id":"stack","question":"Which stack?","why":"the snippets differ","suggestions":["Rust","Python"]}
    ]}"#;
    const PROPOSAL_JSON: &str = r#"{"name":"Cli Builder","purpose":"Builds CLIs with clap","stack":"Rust 1.82, clap 4","level":"advanced","language":"English","triggers":["create a cli","add args"],"notes":"check the version"}"#;

    fn guided_ask() -> impl Fn(&str, &str) -> Result<String, String> {
        |system: &str, _: &str| {
            if system.contains("propose the whole skill") {
                Ok(PROPOSAL_JSON.to_string())
            } else if system.contains("reusable AI skill") {
                Ok(INTERVIEW_JSON.to_string())
            } else {
                Ok(reply())
            }
        }
    }

    struct FakeTerm {
        interactive: bool,
        lines: std::cell::RefCell<std::collections::VecDeque<Result<Input, String>>>,
        log: std::cell::RefCell<String>,
    }

    impl FakeTerm {
        fn new(interactive: bool, lines: &[Input]) -> Self {
            Self {
                interactive,
                lines: std::cell::RefCell::new(lines.iter().cloned().map(Ok).collect()),
                log: std::cell::RefCell::new(String::new()),
            }
        }

        fn log(&self) -> String {
            self.log.borrow().clone()
        }
    }

    impl Terminal for FakeTerm {
        fn print(&mut self, text: &str) {
            self.log.borrow_mut().push_str(text);
        }

        fn print_err(&mut self, text: &str) {
            self.log.borrow_mut().push_str(text);
        }

        fn read_line(&mut self, prompt: &str) -> std::io::Result<Input> {
            self.log.borrow_mut().push_str(prompt);
            match self.lines.borrow_mut().pop_front() {
                Some(Ok(input)) => Ok(input),
                Some(Err(e)) => Err(std::io::Error::other(e)),
                None => Ok(Input::Cancel),
            }
        }

        fn read_hidden(&mut self, prompt: &str) -> std::io::Result<Input> {
            self.read_line(prompt)
        }

        fn is_interactive(&self) -> bool {
            self.interactive
        }
    }

    #[test]
    fn parse_create_reads_idea_and_rejects_conflicts_and_bare_guided() {
        let a = parse_create(&["--idea", "a cli", "--guided", "--stack", "Rust"]).unwrap();
        assert_eq!(a.idea.as_deref(), Some("a cli"));
        assert!(a.guided);
        assert_eq!(a.stack.as_deref(), Some("Rust"));
        for bad in [
            &["--idea", "x", "--name", "n"][..],
            &["--idea", "x", "--purpose", "p"],
            &["--guided"],
            &["--idea", "x", "--guided", "--guided"],
            &["--idea"],
        ] {
            assert_eq!(parse_create(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn create_idea_prints_the_proposal_and_runs_the_normal_create_flow() {
        let d = tempfile::tempdir().unwrap();
        let args = CreateArgs {
            idea: Some("a skill for rust CLIs".into()),
            out: Some(d.path().display().to_string()),
            stack: Some("Rust".into()),
            ..Default::default()
        };
        let calls = Cell::new(0);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = create(
            &args,
            &FileConfig::default(),
            &no_env,
            |system, user| {
                calls.set(calls.get() + 1);
                guided_ask()(system, user)
            },
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        assert_eq!(calls.get(), 2, "one proposal call and one create call");
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("Name: cli-builder"), "{err}");
        assert!(err.contains("Triggers: create a cli, add args"), "{err}");
        assert!(err.contains("Stack: Rust"), "override applied: {err}");
        let path = d.path().join("cli-builder/SKILL.md");
        assert!(path.exists());
        let written = std::fs::read_to_string(path).unwrap();
        assert!(
            written.contains("Trigger phrases: create a cli; add args")
                || written.contains("cli-builder")
        );
    }

    #[test]
    fn create_idea_refuses_an_existing_skill_after_the_proposal_without_a_create_call() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("cli-builder/SKILL.md");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "old").unwrap();
        let args = CreateArgs {
            idea: Some("a skill for rust CLIs".into()),
            out: Some(d.path().display().to_string()),
            ..Default::default()
        };
        let calls = Cell::new(0);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = create(
            &args,
            &FileConfig::default(),
            &no_env,
            |system, user| {
                calls.set(calls.get() + 1);
                guided_ask()(system, user)
            },
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert_eq!(calls.get(), 1, "only the proposal call happened");
        let err = String::from_utf8(err).unwrap();
        assert!(
            err.contains("already exists") && err.contains("--overwrite"),
            "{err}"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
    }

    #[test]
    fn create_idea_json_adds_the_proposal_key() {
        let d = tempfile::tempdir().unwrap();
        let args = CreateArgs {
            idea: Some("a skill for rust CLIs".into()),
            out: Some(d.path().display().to_string()),
            ..Default::default()
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = create_json(
            &args,
            &FileConfig::default(),
            &no_env,
            guided_ask(),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        let v = one_object(&String::from_utf8(out).unwrap(), "create", CREATE_KEYS);
        assert_eq!(v["proposal"]["name"], "cli-builder");
        assert_eq!(v["proposal"]["notes"], "check the version");
        assert_eq!(v["proposal"]["triggers"][0], "create a cli");
        // Without --idea the key is present and null.
        let d2 = tempfile::tempdir().unwrap();
        let (mut out, mut sink) = (Vec::<u8>::new(), Vec::<u8>::new());
        create_json(
            &cargs("demo", d2.path()),
            &FileConfig::default(),
            &no_env,
            |_, _| Ok(reply()),
            &mut out,
            &mut sink,
        );
        let v = one_object(&String::from_utf8(out).unwrap(), "create", CREATE_KEYS);
        assert_eq!(v["proposal"], Value::Null);
    }

    #[test]
    fn create_guided_interviews_then_writes_or_aborts_with_130() {
        let d = tempfile::tempdir().unwrap();
        let args = CreateArgs {
            idea: Some("a skill for rust CLIs".into()),
            guided: true,
            out: Some(d.path().display().to_string()),
            ..Default::default()
        };
        let mut term = FakeTerm::new(
            true,
            &[
                Input::Text("2".into()),
                Input::Text("".into()),
                Input::Text("y".into()),
            ],
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut rec = json::CreateJson::default();
        let code = create_guided_idea(
            &mut term,
            &args,
            "a skill for rust CLIs",
            &FileConfig::default(),
            &no_env,
            &guided_ask(),
            &mut out,
            &mut err,
            &mut rec,
        );
        assert_eq!(code, 0, "{}", term.log());
        let log = term.log();
        assert!(log.contains("Who is it for?"), "{log}");
        assert!(log.contains("why: the level differs"), "{log}");
        assert!(
            log.contains("1. juniors") && log.contains("2. senior devs"),
            "{log}"
        );
        assert!(log.contains("Continue with this proposal? [Y/n]"), "{log}");
        assert!(d.path().join("cli-builder/SKILL.md").exists());

        let d2 = tempfile::tempdir().unwrap();
        let mut args2 = args.clone();
        args2.out = Some(d2.path().display().to_string());
        let mut term = FakeTerm::new(
            true,
            &[
                Input::Text("1".into()),
                Input::Text("".into()),
                Input::Text("n".into()),
            ],
        );
        let code = create_guided_idea(
            &mut term,
            &args2,
            "a skill for rust CLIs",
            &FileConfig::default(),
            &no_env,
            &guided_ask(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut json::CreateJson::default(),
        );
        assert_eq!(code, 130);
        assert_eq!(
            std::fs::read_dir(d2.path()).unwrap().count(),
            0,
            "nothing written"
        );
    }

    #[test]
    fn create_guided_needs_a_terminal_and_cancel_exits_130() {
        let d = tempfile::tempdir().unwrap();
        let args = CreateArgs {
            idea: Some("a skill for rust CLIs".into()),
            guided: true,
            out: Some(d.path().display().to_string()),
            ..Default::default()
        };
        let calls = Cell::new(0);
        let mut term = FakeTerm::new(false, &[]);
        let code = create_guided_idea(
            &mut term,
            &args,
            "a skill for rust CLIs",
            &FileConfig::default(),
            &no_env,
            &|s: &str, u: &str| {
                calls.set(calls.get() + 1);
                guided_ask()(s, u)
            },
            &mut Vec::new(),
            &mut Vec::new(),
            &mut json::CreateJson::default(),
        );
        assert_eq!(code, 2);
        assert_eq!(calls.get(), 0, "no model call without a terminal");
        assert!(
            term.log().contains("interactive terminal"),
            "{}",
            term.log()
        );

        let mut term = FakeTerm::new(true, &[Input::Cancel]);
        let code = create_guided_idea(
            &mut term,
            &args,
            "a skill for rust CLIs",
            &FileConfig::default(),
            &no_env,
            &guided_ask(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut json::CreateJson::default(),
        );
        assert_eq!(code, 130);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }
}
