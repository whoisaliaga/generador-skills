//! Testable logic behind the `skillgen` TUI: form state, prompt building, reply parsing.
use skillgen_core::{lint, validate_name, LintFinding, Meta, Severity, Skill};
use skillgen_export::{save_text, ExportError};
use std::path::{Path, PathBuf};

pub mod check;
pub mod cli;
pub mod guided;
pub mod json;
pub mod lint_cmd;
pub mod setup;
pub mod stale_cmd;
pub mod update;
pub mod userconfig;
pub mod web;

/// Default output folder when neither HOME nor USERPROFILE is set.
pub const FALLBACK_OUT_DIR: &str = "./skills";
/// Shown (or printed) after every successful write.
pub const RELOAD_HINT: &str =
    "Run /reload in your Pi session to pick it up (the skill registry refreshes on its own).";

/// Where the default output folder came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultFrom {
    Home,
    UserProfile,
    Fallback,
}

/// `<HOME>/.agents/skills` (HOME, then USERPROFILE; blank counts as unset), else `./skills`.
pub fn default_out_dir(env: impl Fn(&str) -> Option<String>) -> (String, DefaultFrom) {
    let non_blank = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    let skills = |base: String| {
        Path::new(&base)
            .join(".agents")
            .join("skills")
            .display()
            .to_string()
    };
    if let Some(home) = non_blank("HOME") {
        (skills(home), DefaultFrom::Home)
    } else if let Some(profile) = non_blank("USERPROFILE") {
        (skills(profile), DefaultFrom::UserProfile)
    } else {
        (FALLBACK_OUT_DIR.to_string(), DefaultFrom::Fallback)
    }
}

/// TUI status after a successful create save.
pub fn saved_status(path: &Path) -> String {
    format!("Saved {}. {RELOAD_HINT}", path.display())
}
pub const NAME: usize = 0;
pub const PURPOSE: usize = 1;
pub const STACK: usize = 2;
pub const LEVEL: usize = 3;
pub const LANGUAGE: usize = 4;
pub const OUT_DIR: usize = 5;

/// Optional settings from `skillgen.toml`. The API key is never read from here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileConfig {
    pub out_dir: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    /// Frontmatter `license` of created skills (default `Apache-2.0`).
    pub license: Option<String>,
    /// Frontmatter `metadata.author` of created skills (default `skillgen`).
    pub author: Option<String>,
    /// Which AI answers: `llmapi` (default), `openai-compatible`, `opencode-go`, `claude-cli`
    /// or `codex-cli`. Never a secret; the key still comes from the environment.
    pub provider: Option<String>,
}

impl FileConfig {
    /// Frontmatter metadata for created skills: file values, defaults when unset or blank.
    pub fn meta(&self) -> Meta {
        let pick = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let d = Meta::default();
        Meta {
            license: pick(&self.license).unwrap_or(d.license),
            author: pick(&self.author).unwrap_or(d.author),
            version: d.version,
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            out_dir: Option<String>,
            model: Option<String>,
            base_url: Option<String>,
            license: Option<String>,
            author: Option<String>,
            provider: Option<String>,
        }
        let table: toml::Table = text
            .parse()
            .map_err(|e| format!("invalid skillgen.toml: {e}"))?;
        if table.contains_key("api_key") {
            return Err(
                "skillgen.toml must not contain the API key; set LLM_API_KEY in the environment"
                    .into(),
            );
        }
        let raw: Raw = table
            .try_into()
            .map_err(|e| format!("invalid skillgen.toml: {e}"))?;
        Ok(Self {
            out_dir: raw.out_dir,
            model: raw.model,
            base_url: raw.base_url,
            license: raw.license,
            author: raw.author,
            provider: raw.provider,
        })
    }

    /// Missing file means defaults; an unreadable or invalid file is an error.
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    /// Output directory for both flows: `SKILLGEN_OUT_DIR` > `out_dir` in the file >
    /// `default_out_dir` (`<HOME>/.agents/skills`). HOME/USERPROFILE come from `env` too.
    pub fn out_dir(&self, env: impl Fn(&str) -> Option<String>) -> String {
        env("SKILLGEN_OUT_DIR")
            .or_else(|| self.out_dir.clone())
            .unwrap_or_else(|| default_out_dir(env).0)
    }

    /// Lookup for `skillgen_llm::Config::from_lookup`: environment wins over the file.
    pub fn lookup(&self, key: &str, env: impl Fn(&str) -> Option<String>) -> Option<String> {
        env(key).or_else(|| match key {
            "LLM_API_MODEL" => self.model.clone(),
            "LLM_API_BASE_URL" => self.base_url.clone(),
            "SKILLGEN_PROVIDER" => self.provider.clone(),
            _ => None,
        })
    }
}

/// Load KEY=VALUE pairs into the process environment. Variables already set win.
/// A missing file is fine; an unreadable or malformed one is an error.
pub fn load_env_file(path: &std::path::Path) -> Result<(), String> {
    match dotenvy::from_path(path) {
        Ok(()) => Ok(()),
        Err(e) if e.not_found() => Ok(()),
        // The error text describes the problem, not the file contents.
        Err(e) => Err(format!("cannot load {}: {e}", path.display())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub label: &'static str,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    pub name: String,
    pub purpose: String,
    pub stack: String,
    pub level: String,
    pub language: String,
    pub out_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub fields: Vec<Field>,
    pub focus: usize,
}

impl Form {
    /// Form with the default output folder from the real environment (see `default_out_dir`).
    pub fn new() -> Self {
        Self::with_out_dir(&default_out_dir(|k| std::env::var(k).ok()).0)
    }

    pub fn with_out_dir(out_dir: &str) -> Self {
        let f = |label, value: &str| Field {
            label,
            value: value.to_string(),
        };
        Self {
            fields: vec![
                f("Skill name (kebab-case)", ""),
                f("What should the skill do?", ""),
                f("Stack / technologies", ""),
                f("Reader level", "intermediate"),
                f("Skill language", "English"),
                f("Output directory", out_dir),
            ],
            focus: 0,
        }
    }
    pub fn type_char(&mut self, c: char) {
        self.fields[self.focus].value.push(c);
    }
    pub fn backspace(&mut self) {
        self.fields[self.focus].value.pop();
    }
    pub fn next(&mut self) {
        self.focus = (self.focus + 1) % self.fields.len();
    }
    pub fn prev(&mut self) {
        self.focus = (self.focus + self.fields.len() - 1) % self.fields.len();
    }
    pub fn prefs(&self) -> Result<Prefs, String> {
        let v = |i: usize| self.fields[i].value.trim().to_string();
        let name = v(NAME);
        validate_name(&name).map_err(|e| e.to_string())?;
        let purpose = v(PURPOSE);
        if purpose.is_empty() {
            return Err("purpose must not be empty".into());
        }
        Ok(Prefs {
            name,
            purpose,
            stack: v(STACK),
            level: v(LEVEL),
            language: v(LANGUAGE),
            out_dir: v(OUT_DIR),
        })
    }
}

impl Default for Form {
    fn default() -> Self {
        Self::new()
    }
}

pub fn build_prompt(p: &Prefs) -> (String, String) {
    let system = "You write skills for the Pi coding agent. A skill is a runtime instruction contract \
for an LLM: imperative rules that tell an agent when and how to do one kind of task, not a tutorial.\n\
Reply with exactly: a first line `DESCRIPTION: Trigger: <comma-separated phrases users or agents will say>. \
<What the skill does>.` written as ONE line, then a blank line, then the markdown body \
(no frontmatter, no code fence around the reply).\n\
The body must have exactly these six sections, in this order, each with a `## ` heading:\n\
## Activation Contract (when to use the skill and when not to)\n\
## Hard Rules\n\
## Decision Gates (a compact `| Situation | Action |` table)\n\
## Execution Steps\n\
## Output Contract (what the agent must return)\n\
## References\n\
Length: aim for about 450 tokens and treat 600 tokens as a hard limit; a longer skill gets \
rejected. Keep every section to 2-6 short lines, prefer bullets and tables over paragraphs, and \
cut examples unless they carry a rule. Do not add a Keywords section. \
Do not invent policies or sources."
        .to_string();
    let stack = if p.stack.is_empty() {
        "not specified"
    } else {
        p.stack.as_str()
    };
    let user = format!(
        "Create the skill `{}`.\nPurpose: {}\nStack / technologies: {}\nReader level: {}\nWrite it in: {}",
        p.name, p.purpose, stack, p.level, p.language
    );
    (system, user)
}

/// What a key press on the create Preview asks the binary to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewAction {
    None,
    /// Write the file now.
    Save {
        overwrite: bool,
    },
    /// Lint found errors: show this message and wait for `y`.
    Confirm(String),
    /// A pending save was cancelled.
    Cancelled,
}

/// The create Preview: rendered SKILL.md, its lint findings and the save confirmation state.
#[derive(Debug, Clone)]
pub struct CreatePreview {
    pub skill: Skill,
    pub text: String,
    pub findings: Vec<LintFinding>,
    /// `Some(overwrite)` while a save with lint errors waits for `y`.
    pub pending: Option<bool>,
}

impl CreatePreview {
    pub fn new(skill: Skill, meta: &Meta) -> Self {
        let text = skill.render_with(meta);
        let findings = lint(&text, Some(&skill.name));
        Self {
            skill,
            text,
            findings,
            pending: None,
        }
    }

    pub fn errors(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.findings.len() - self.errors()
    }

    /// `Lint: ok` or `Lint: N errors, M warnings`.
    pub fn summary(&self) -> String {
        if self.findings.is_empty() {
            "Lint: ok".into()
        } else {
            format!(
                "Lint: {} errors, {} warnings",
                self.errors(),
                self.warnings()
            )
        }
    }

    /// The first `max` findings as `ERROR|WARN code: message`.
    pub fn finding_lines(&self, max: usize) -> Vec<String> {
        self.findings.iter().take(max).map(finding_line).collect()
    }

    /// `s` saves, `o` overwrites; with lint errors both first ask for `y`. Any other key
    /// cancels a pending save.
    pub fn key(&mut self, c: char) -> PreviewAction {
        if let Some(overwrite) = self.pending.take() {
            return if c == 'y' {
                PreviewAction::Save { overwrite }
            } else {
                PreviewAction::Cancelled
            };
        }
        match c {
            's' | 'o' => {
                let overwrite = c == 'o';
                if self.errors() == 0 {
                    return PreviewAction::Save { overwrite };
                }
                self.pending = Some(overwrite);
                PreviewAction::Confirm(format!(
                    "{} lint errors (see above): press y to save anyway, any other key cancels",
                    self.errors()
                ))
            }
            _ => PreviewAction::None,
        }
    }
}

/// `ERROR|WARN code: message`, as printed by the preview and `skillgen lint`.
pub fn finding_line(f: &LintFinding) -> String {
    let sev = if f.severity == Severity::Error {
        "ERROR"
    } else {
        "WARN"
    };
    format!("{sev} {}: {}", f.code, f.message)
}

/// Write the preview text to `<root>/<name>/SKILL.md` (same rules as `skillgen_export::export`).
pub fn save_created(
    p: &CreatePreview,
    root: &Path,
    overwrite: bool,
) -> Result<PathBuf, ExportError> {
    let path = root.join(&p.skill.name).join("SKILL.md");
    if path.exists() && !overwrite {
        return Err(ExportError::AlreadyExists(path));
    }
    std::fs::create_dir_all(path.parent().expect("path has a parent")).map_err(ExportError::Io)?;
    save_text(&path, &p.text)?;
    Ok(path)
}

/// Length in estimated tokens above which the reply is sent back once for shortening.
pub const PROMPT_HARD_TOKENS: usize = 600;

/// Ask for a skill, and if the reply is over `PROMPT_HARD_TOKENS`, ask once more to shorten it.
/// The second reply wins only when it parses and is actually shorter; otherwise the first is kept.
pub fn generate_skill(
    prefs: &Prefs,
    mut ask: impl FnMut(&str, &str) -> Result<String, String>,
) -> Result<(Skill, Option<String>), String> {
    let (system, user) = build_prompt(prefs);
    let first = ask(&system, &user)?;
    let skill = parse_reply(&prefs.name, &first)?;
    let len = |x: &Skill| skillgen_core::lint::estimate_tokens(&x.render());
    if len(&skill) <= PROMPT_HARD_TOKENS {
        return Ok((skill, None));
    }
    let shorten = format!(
        "That reply is about {} tokens; the hard limit is {PROMPT_HARD_TOKENS}. Rewrite it shorter: \
keep all six sections and every hard rule, drop repetition, examples and long explanations. \
Reply with the same format (DESCRIPTION line, blank line, body).",
        len(&skill)
    );
    match ask(&system, &format!("{user}\n\n{shorten}")) {
        Ok(second) => match parse_reply(&prefs.name, &second) {
            Ok(shorter) if len(&shorter) < len(&skill) => Ok((shorter, Some(shorten))),
            _ => Ok((skill, Some(shorten))),
        },
        Err(_) => Ok((skill, Some(shorten))),
    }
}

pub fn parse_reply(name: &str, content: &str) -> Result<Skill, String> {
    let mut text = content.trim();
    if text.starts_with("```") {
        text = text.split_once('\n').map_or("", |(_, rest)| rest);
        text = text.trim_end().strip_suffix("```").unwrap_or(text);
    }
    let text = text.trim();
    let rest = text
        .strip_prefix("DESCRIPTION:")
        .ok_or("reply must start with `DESCRIPTION:`")?;
    let (desc, body) = rest.split_once('\n').unwrap_or((rest, ""));
    if body.trim().is_empty() {
        return Err("reply has no body after the description".into());
    }
    Skill::new(name, desc.trim(), body.trim()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled() -> Form {
        let mut f = Form::with_out_dir("/o/skills");
        for c in "rust-cli".chars() {
            f.type_char(c);
        }
        f.next();
        for c in " Build CLIs ".chars() {
            f.type_char(c);
        }
        f
    }

    #[test]
    fn typing_and_backspace_edit_only_the_focused_field() {
        let mut f = Form::new();
        f.type_char('a');
        f.type_char('b');
        f.backspace();
        assert_eq!(f.fields[NAME].value, "a");
        f.next();
        f.type_char('x');
        assert_eq!(
            (
                f.fields[NAME].value.as_str(),
                f.fields[PURPOSE].value.as_str()
            ),
            ("a", "x")
        );
        f.backspace();
        f.backspace(); // extra backspace on empty must not panic
        assert_eq!(f.fields[PURPOSE].value, "");
    }

    #[test]
    fn file_config_parses_known_keys() {
        let c =
            FileConfig::parse("out_dir = \"/p/skills\"\nmodel = \"m\"\nbase_url = \"http://x\"\n")
                .unwrap();
        assert_eq!(
            c,
            FileConfig {
                out_dir: Some("/p/skills".into()),
                model: Some("m".into()),
                base_url: Some("http://x".into()),
                ..Default::default()
            }
        );
        assert_eq!(FileConfig::parse("").unwrap(), FileConfig::default());
    }

    #[test]
    fn file_config_license_and_author_feed_meta_with_defaults() {
        let c = FileConfig::parse("license = \"MIT\"\nauthor = \"jane\"\n").unwrap();
        assert_eq!(
            (c.license.as_deref(), c.author.as_deref()),
            (Some("MIT"), Some("jane"))
        );
        assert_eq!(
            c.meta(),
            Meta {
                license: "MIT".into(),
                author: "jane".into(),
                version: "1.0".into()
            }
        );
        assert_eq!(FileConfig::default().meta(), Meta::default());
        let blank = FileConfig {
            author: Some("  ".into()),
            ..Default::default()
        };
        assert_eq!(blank.meta(), Meta::default());
        assert!(FileConfig::parse("version = \"2\"")
            .unwrap_err()
            .contains("unknown field"));
        assert!(FileConfig::parse("license = \"MIT\"\napi_key = \"k\"")
            .unwrap_err()
            .contains("LLM_API_KEY"));
    }

    const SIX: &str = "## Activation Contract\n\na\n\n## Hard Rules\n\nb\n\n## Decision Gates\n\nc\n\n## Execution Steps\n\nd\n\n## Output Contract\n\ne\n\n## References\n\nf";

    fn preview(desc: &str, body: &str) -> CreatePreview {
        CreatePreview::new(Skill::new("demo", desc, body).unwrap(), &Meta::default())
    }

    #[test]
    fn preview_renders_with_meta_and_lints() {
        let meta = Meta {
            license: "MIT".into(),
            author: "jane".into(),
            version: "1.0".into(),
        };
        let p = CreatePreview::new(
            Skill::new("demo", "Trigger: demo. Does it.", SIX).unwrap(),
            &meta,
        );
        assert_eq!(p.text, p.skill.render_with(&meta));
        assert_eq!(
            (p.errors(), p.warnings(), p.summary()),
            (0, 0, "Lint: ok".to_string())
        );
        assert!(p.finding_lines(3).is_empty());
    }

    #[test]
    fn preview_summarizes_findings() {
        let p = preview("No trigger.", "# Title");
        assert_eq!(
            p.summary(),
            format!("Lint: 0 errors, {} warnings", p.findings.len())
        );
        assert_eq!(p.finding_lines(3).len(), 3);
        assert_eq!(
            p.finding_lines(3)[0],
            "WARN description-not-trigger: description should start with `Trigger: {phrases}.`"
        );
        let big = preview("Trigger: t. d.", &format!("{SIX}\n{}", "x".repeat(5000)));
        assert_eq!(big.summary(), "Lint: 1 errors, 0 warnings");
        assert!(big.finding_lines(3)[0].starts_with("ERROR budget-hard: "));
    }

    #[test]
    fn saving_with_warnings_only_is_immediate() {
        let mut p = preview("No trigger.", SIX);
        assert_eq!(p.key('s'), PreviewAction::Save { overwrite: false });
        assert_eq!(p.key('o'), PreviewAction::Save { overwrite: true });
        assert_eq!(p.key('y'), PreviewAction::None);
    }

    #[test]
    fn saving_with_lint_errors_needs_a_second_key() {
        let mut p = preview("Trigger: t. d.", &format!("{SIX}\n{}", "x".repeat(5000)));
        match p.key('s') {
            PreviewAction::Confirm(m) => {
                assert!(m.contains("1 lint errors") && m.contains("press y"), "{m}")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(p.key('y'), PreviewAction::Save { overwrite: false });
        assert_eq!(p.pending, None);
        assert_eq!(p.key('y'), PreviewAction::None, "y alone does not save");
        assert!(matches!(p.key('o'), PreviewAction::Confirm(_)));
        assert_eq!(p.key('x'), PreviewAction::Cancelled);
        assert_eq!(p.key('y'), PreviewAction::None);
        assert!(matches!(p.key('o'), PreviewAction::Confirm(_)));
        assert_eq!(p.key('y'), PreviewAction::Save { overwrite: true });
    }

    #[test]
    fn save_created_writes_the_preview_text_and_respects_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let p = preview("Trigger: t. d.", SIX);
        let path = save_created(&p, d.path(), false).unwrap();
        assert_eq!(path, d.path().join("demo").join("SKILL.md"));
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written, p.text);
        assert!(written
            .contains("license: Apache-2.0\nmetadata:\n  author: skillgen\n  version: \"1.0\""));
        assert!(matches!(
            save_created(&p, d.path(), false),
            Err(ExportError::AlreadyExists(_))
        ));
        let p2 = preview("Trigger: t. other.", SIX);
        save_created(&p2, d.path(), true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), p2.text);
        assert!(!d.path().join("demo").join("SKILL.md.tmp").exists());
    }

    #[test]
    fn file_config_rejects_bad_toml_and_refuses_an_api_key() {
        assert!(FileConfig::parse("out_dir = [").is_err());
        let e = FileConfig::parse("api_key = \"sk-1\"").unwrap_err();
        assert!(e.contains("LLM_API_KEY") && !e.contains("sk-1"), "{e}");
    }

    #[test]
    fn file_config_load_missing_file_is_default() {
        let p = std::env::temp_dir().join("skillgen-no-such-config.toml");
        assert_eq!(FileConfig::load(&p).unwrap(), FileConfig::default());
    }

    #[test]
    fn env_overrides_file_in_lookup() {
        let c = FileConfig {
            model: Some("file-m".into()),
            base_url: Some("http://file".into()),
            ..Default::default()
        };
        let env = |k: &str| (k == "LLM_API_MODEL").then(|| "env-m".to_string());
        assert_eq!(c.lookup("LLM_API_MODEL", env).as_deref(), Some("env-m"));
        assert_eq!(
            c.lookup("LLM_API_BASE_URL", env).as_deref(),
            Some("http://file")
        );
        assert_eq!(c.lookup("LLM_API_KEY", env), None);
    }

    #[test]
    fn out_dir_resolution_env_then_file_then_home_default() {
        let file = FileConfig {
            out_dir: Some("/file".into()),
            ..Default::default()
        };
        let env = |k: &str| match k {
            "SKILLGEN_OUT_DIR" => Some("/env".to_string()),
            "HOME" => Some("/h".to_string()),
            _ => None,
        };
        assert_eq!(file.out_dir(env), "/env");
        let home = |k: &str| (k == "HOME").then(|| "/h".to_string());
        assert_eq!(file.out_dir(home), "/file");
        assert_eq!(
            FileConfig::default().out_dir(home),
            Path::new("/h").join(".agents/skills").display().to_string()
        );
        assert_eq!(FileConfig::default().out_dir(|_| None), FALLBACK_OUT_DIR);
    }

    #[test]
    fn default_out_dir_uses_home_then_userprofile_then_fallback() {
        let both = |k: &str| match k {
            "HOME" => Some("/h".to_string()),
            "USERPROFILE" => Some("/u".to_string()),
            _ => None,
        };
        let joined = |base: &str| Path::new(base).join(".agents/skills").display().to_string();
        assert_eq!(default_out_dir(both), (joined("/h"), DefaultFrom::Home));
        let profile = |k: &str| match k {
            "HOME" => Some("  ".to_string()),
            "USERPROFILE" => Some("/u".to_string()),
            _ => None,
        };
        assert_eq!(
            default_out_dir(profile),
            (joined("/u"), DefaultFrom::UserProfile)
        );
        assert_eq!(
            default_out_dir(|_| None),
            (FALLBACK_OUT_DIR.to_string(), DefaultFrom::Fallback)
        );
        let blank = |_: &str| Some(String::new());
        assert_eq!(default_out_dir(blank).1, DefaultFrom::Fallback);
    }

    #[test]
    fn out_dir_default_can_be_overridden() {
        assert_eq!(
            Form::with_out_dir("/x/skills").fields[OUT_DIR].value,
            "/x/skills"
        );
        assert_eq!(
            Form::new().fields[OUT_DIR].value,
            default_out_dir(|k| std::env::var(k).ok()).0
        );
    }

    #[test]
    fn saved_status_carries_the_reload_hint() {
        assert_eq!(
            saved_status(Path::new("/o/demo/SKILL.md")),
            format!("Saved /o/demo/SKILL.md. {RELOAD_HINT}")
        );
        assert!(RELOAD_HINT.contains("/reload") && !RELOAD_HINT.contains("skill-registry.md"));
    }

    #[test]
    fn env_file_sets_vars_but_never_overrides_existing_ones() {
        let dir = std::env::temp_dir().join(format!("skillgen-envtest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("vars.txt");
        std::fs::write(&f, "SKILLGEN_T_NEW=from-file\nSKILLGEN_T_KEEP=from-file\n").unwrap();
        std::env::set_var("SKILLGEN_T_KEEP", "from-shell");
        load_env_file(&f).unwrap();
        assert_eq!(std::env::var("SKILLGEN_T_NEW").unwrap(), "from-file");
        assert_eq!(std::env::var("SKILLGEN_T_KEEP").unwrap(), "from-shell");
        std::fs::write(&f, "this is not valid\n").unwrap();
        assert!(load_env_file(&f).is_err());
        assert!(load_env_file(&dir.join("missing.txt")).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn focus_wraps_both_ways() {
        let mut f = Form::new();
        f.prev();
        assert_eq!(f.focus, OUT_DIR);
        f.next();
        assert_eq!(f.focus, NAME);
    }

    fn long_reply() -> String {
        format!(
            "DESCRIPTION: Trigger: x. Does a thing.\n\n## Activation Contract\n\n{}",
            "rule\n\n".repeat(400)
        )
    }

    #[test]
    fn short_reply_is_accepted_without_a_second_call() {
        let calls = std::cell::Cell::new(0);
        let ask = |_: &str, _: &str| {
            calls.set(calls.get() + 1);
            Ok::<_, String>(
                "DESCRIPTION: Trigger: x. Does a thing.\n\n## Hard Rules\n\n- Be brief.".into(),
            )
        };
        let (skill, note) = generate_skill(&filled().prefs().unwrap(), ask).unwrap();
        assert_eq!(calls.get(), 1);
        assert!(note.is_none());
        assert_eq!(skill.description, "Trigger: x. Does a thing.");
    }

    #[test]
    fn long_reply_is_shortened_once_and_the_shorter_skill_wins() {
        let calls = std::cell::Cell::new(0);
        let ask = |_: &str, user: &str| {
            calls.set(calls.get() + 1);
            if user.contains("the hard limit is 600.") {
                Ok("DESCRIPTION: Trigger: x. Terse.\n\n## Hard Rules\n\n- Short.".into())
            } else {
                Ok(long_reply())
            }
        };
        let (skill, note) = generate_skill(&filled().prefs().unwrap(), ask).unwrap();
        assert_eq!(calls.get(), 2);
        assert!(note.is_some());
        assert_eq!(skill.description, "Trigger: x. Terse.");
    }

    #[test]
    fn a_failed_or_longer_second_reply_keeps_the_first_and_never_fails() {
        for second in [Err("boom".to_string()), Ok(long_reply() + "more\n")] {
            let calls = std::cell::Cell::new(0);
            let ask = |_: &str, _: &str| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    Ok(long_reply())
                } else {
                    second.clone()
                }
            };
            let (skill, note) = generate_skill(&filled().prefs().unwrap(), ask).unwrap();
            assert_eq!(calls.get(), 2);
            assert!(note.is_some() && skill.body.len() > 1000);
        }
    }

    #[test]
    fn prompt_states_a_hard_length_budget_not_just_a_target() {
        let p = filled().prefs().unwrap();
        let (system, _) = build_prompt(&p);
        assert!(system.contains("hard limit"), "{system}");
        assert!(
            system.contains("600"),
            "a concrete hard number is needed: {system}"
        );
        assert!(system.contains("450"), "the target stays: {system}");
    }

    #[test]
    fn prefs_validates_name_and_purpose() {
        let mut f = Form::new();
        assert!(f.prefs().unwrap_err().contains("invalid skill name"));
        for c in "Bad Name".chars() {
            f.type_char(c);
        }
        assert!(f.prefs().unwrap_err().contains("invalid skill name"));
        let f = {
            let mut g = Form::new();
            for c in "ok".chars() {
                g.type_char(c);
            }
            g
        };
        assert!(f.prefs().unwrap_err().contains("purpose"));
    }

    #[test]
    fn prefs_trims_and_carries_defaults() {
        let p = filled().prefs().unwrap();
        assert_eq!(p.name, "rust-cli");
        assert_eq!(p.purpose, "Build CLIs");
        assert_eq!(
            (p.level.as_str(), p.language.as_str(), p.out_dir.as_str()),
            ("intermediate", "English", "/o/skills")
        );
    }

    #[test]
    fn prompt_includes_preferences_and_reply_contract() {
        let mut p = filled().prefs().unwrap();
        p.stack = "clap, tokio".into();
        let (system, user) = build_prompt(&p);
        assert!(system.contains("DESCRIPTION:"));
        let mut at = 0;
        for s in skillgen_core::lint::SECTIONS {
            let i = system
                .find(&format!("## {s}"))
                .unwrap_or_else(|| panic!("missing ## {s}"));
            assert!(i > at, "{s} out of order");
            at = i;
        }
        for needle in [
            "exactly these six sections",
            "450 tokens",
            "DESCRIPTION: Trigger: ",
            "ONE line",
            "Keywords",
        ] {
            assert!(system.contains(needle), "system prompt missing {needle:?}");
        }
        for needle in [
            "rust-cli",
            "Build CLIs",
            "clap, tokio",
            "intermediate",
            "English",
        ] {
            assert!(user.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn parses_description_and_body() {
        let s = parse_reply("a", "DESCRIPTION: Does a thing\n\n# Title\n\nText").unwrap();
        assert_eq!(
            (s.name.as_str(), s.description.as_str(), s.body.as_str()),
            ("a", "Does a thing", "# Title\n\nText")
        );
    }

    #[test]
    fn parse_tolerates_code_fences() {
        let s = parse_reply("a", "```markdown\nDESCRIPTION: D\n\n# T\n```").unwrap();
        assert_eq!((s.description.as_str(), s.body.as_str()), ("D", "# T"));
    }

    #[test]
    fn parse_rejects_reply_without_description_or_body() {
        assert!(parse_reply("a", "# Just a body").is_err());
        assert!(parse_reply("a", "DESCRIPTION: only").is_err());
    }
}
