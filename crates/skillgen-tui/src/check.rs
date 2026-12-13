//! `skillgen check [--live]`: diagnose secrets and settings without ever printing a secret value.
//!
//! Nothing in this module stores a secret value in a struct, so `Debug` output is safe too.
//! Live checks read the key from the lookup only to build the `Authorization` header.
use crate::cli::{parse_create, parse_suggest, parse_update, CreateArgs};
use crate::{default_out_dir, DefaultFrom, FileConfig};
use std::path::Path;
use std::time::Duration;

pub const KEYS: [&str; 3] = ["LLM_API_KEY", "TAVILY_API_KEY", "GITHUB_TOKEN"];
pub const DEFAULT_TAVILY_URL: &str = "https://api.tavily.com";
pub const DEFAULT_GITHUB_URL: &str = "https://api.github.com";
pub const LIVE_TIMEOUT: Duration = Duration::from_secs(8);
pub const USAGE: &str = "usage:\n  skillgen                 start the interactive TUI\n  skillgen check           diagnose secrets and settings (never prints secret values)\n  skillgen check --live    also ask each service whether it accepts the key (spends 1 Tavily credit)\n  skillgen lint <path>     lint a SKILL.md or skill folder (exit 0 ok/warnings, 1 errors, 2 usage/unreadable)\n  skillgen create --name <n> --purpose <text> [--stack <s>] [--level <l>] [--language <lang>]\n                  [--out <dir>] [--overwrite] [--dry-run]\n                           generate a skill without the TUI; never writes when lint finds errors\n                           (exit 0 written/dry run ok, 1 runtime failure, 2 usage/validation)\n  skillgen update <path> [--yes]\n                           check a SKILL.md or skill folder against the registries and show the diff;\n                           writes only with --yes (exit 0 ok, 1 runtime failure, 2 usage/unreadable)\n  skillgen suggest <path>  report up to 5 topics the market covers and the skill does not, each with a\n                           search-result URL (needs TAVILY_API_KEY); never edits the skill\n                           (exit 0 ok, 1 runtime failure, 2 usage/unreadable)\n  --json                   with create, update, suggest, lint or check (before or after its arguments):\n                           print exactly one JSON object (schema skillgen/1) on stdout, human text on\n                           stderr; exit codes do not change";
pub const TAVILY_NOTICE: &str =
    "Note: the Tavily live check runs one real search and spends 1 Tavily credit.";

/// What the binary should do for the given arguments (program name excluded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Tui,
    Check { live: bool },
    Lint { path: String },
    Create(CreateArgs),
    Update { path: String, yes: bool },
    Suggest { path: String },
}

/// `Err` carries the usage text; the caller prints it and exits with 2.
pub fn parse_args(args: &[String]) -> Result<Cmd, &'static str> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => Ok(Cmd::Tui),
        ["check"] => Ok(Cmd::Check { live: false }),
        ["check", "--live"] => Ok(Cmd::Check { live: true }),
        ["lint", path] => Ok(Cmd::Lint {
            path: path.to_string(),
        }),
        ["create", rest @ ..] => parse_create(rest).map(Cmd::Create).ok_or(USAGE),
        ["update", rest @ ..] => parse_update(rest)
            .map(|(path, yes)| Cmd::Update { path, yes })
            .ok_or(USAGE),
        ["suggest", rest @ ..] => parse_suggest(rest)
            .map(|path| Cmd::Suggest { path })
            .ok_or(USAGE),
        _ => Err(USAGE),
    }
}

/// [`parse_args`] plus a `--json` flag accepted anywhere after (or right before) a
/// non-interactive subcommand. `Ok((cmd, json))`; `Err` carries the usage text.
pub fn parse_invocation(args: &[String]) -> Result<(Cmd, bool), &'static str> {
    match args.iter().filter(|a| *a == "--json").count() {
        0 => parse_args(args).map(|cmd| (cmd, false)),
        1 => {
            let rest: Vec<String> = args.iter().filter(|a| *a != "--json").cloned().collect();
            match parse_args(&rest)? {
                Cmd::Tui => Err(USAGE),
                cmd => Ok((cmd, true)),
            }
        }
        _ => Err(USAGE),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Shell,
    DotenvFile,
    Unset,
}

/// `before` is the environment snapshot taken before the dotenv file was loaded, `after` the current one.
pub fn origin(
    name: &str,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> Origin {
    match (before(name).is_some(), after(name).is_some()) {
        (_, false) => Origin::Unset,
        (true, true) => Origin::Shell,
        (false, true) => Origin::DotenvFile,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Empty,
    OuterWhitespace,
    Quoted,
    LineBreak,
    InnerSpace,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Problem::Empty => "is empty or only whitespace",
            Problem::OuterWhitespace => "has leading or trailing whitespace",
            Problem::Quoted => "is wrapped in quotes (remove the quotes around the value)",
            Problem::LineBreak => "contains a newline or carriage return",
            Problem::InnerSpace => "contains spaces inside the value",
        }
    }
}

pub fn format_problems(value: &str) -> Vec<Problem> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return vec![Problem::Empty];
    }
    let mut out = Vec::new();
    if trimmed.len() != value.len() {
        out.push(Problem::OuterWhitespace);
    }
    let quoted = trimmed.chars().count() >= 2
        && ['"', '\'']
            .iter()
            .any(|q| trimmed.starts_with(*q) && trimmed.ends_with(*q));
    if quoted {
        out.push(Problem::Quoted);
    }
    if value.contains(['\n', '\r']) {
        out.push(Problem::LineBreak);
    }
    if trimmed.contains([' ', '\t']) {
        out.push(Problem::InnerSpace);
    }
    out
}

/// Facts about one secret. Holds no part of the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStatus {
    pub name: &'static str,
    pub required: bool,
    pub origin: Origin,
    pub len: usize,
    /// `Some(ok)` only for keys with a known public prefix (Tavily: `tvly-`).
    pub prefix_ok: Option<bool>,
    pub problems: Vec<Problem>,
}

pub fn key_status(
    name: &'static str,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> KeyStatus {
    let value = after(name);
    let prefix = (name == "TAVILY_API_KEY").then_some("tvly-");
    KeyStatus {
        name,
        required: name == "LLM_API_KEY",
        origin: origin(name, before, after),
        len: value.as_deref().map_or(0, |v| v.chars().count()),
        prefix_ok: prefix
            .zip(value.as_deref())
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(p, v)| v.trim().trim_matches(['"', '\'']).starts_with(p)),
        problems: value.as_deref().map(format_problems).unwrap_or_default(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dotenv {
    NotFound,
    Loaded,
    /// Details are not kept: a parse error can quote the offending line, which may hold a secret.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigState {
    NotFound,
    Parsed,
    Invalid(String),
}

/// Read `skillgen.toml` with `FileConfig::load`; an invalid file falls back to defaults and is reported.
pub fn load_config(path: &Path) -> (FileConfig, ConfigState) {
    if !path.exists() {
        return (FileConfig::default(), ConfigState::NotFound);
    }
    match FileConfig::load(path) {
        Ok(f) => (f, ConfigState::Parsed),
        Err(e) => (FileConfig::default(), ConfigState::Invalid(e)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub name: &'static str,
    pub value: String,
    pub source: String,
}

/// Effective out_dir, model and base_url with the source that won (env > skillgen.toml > default).
pub fn settings(
    file: &FileConfig,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> Vec<Setting> {
    let source = |var: &str, in_file: bool| match origin(var, before, after) {
        Origin::Shell => format!("env {var} (shell)"),
        Origin::DotenvFile => format!("env {var} (dotenv file)"),
        Origin::Unset if in_file => "skillgen.toml".to_string(),
        Origin::Unset => "default".to_string(),
    };
    let lookup = |var: &str, default: &str| {
        file.lookup(var, after)
            .unwrap_or_else(|| default.to_string())
    };
    let out_source = match source("SKILLGEN_OUT_DIR", file.out_dir.is_some()) {
        s if s != "default" => s,
        _ => out_dir_default_label(default_out_dir(after).1).to_string(),
    };
    vec![
        Setting {
            name: "out_dir",
            value: file.out_dir(after),
            source: out_source,
        },
        Setting {
            name: "model",
            value: lookup("LLM_API_MODEL", skillgen_llm::DEFAULT_MODEL),
            source: source("LLM_API_MODEL", file.model.is_some()),
        },
        Setting {
            name: "base_url",
            value: lookup("LLM_API_BASE_URL", skillgen_llm::DEFAULT_BASE_URL),
            source: source("LLM_API_BASE_URL", file.base_url.is_some()),
        },
    ]
}

/// Source label of a default out_dir.
pub fn out_dir_default_label(from: DefaultFrom) -> &'static str {
    match from {
        DefaultFrom::Home => "default (HOME/.agents/skills)",
        DefaultFrom::UserProfile => "default (USERPROFILE/.agents/skills)",
        DefaultFrom::Fallback => "default (HOME and USERPROFILE unset)",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Live {
    Ok,
    Status(u16),
    Unreachable,
    SkippedUnset,
    SkippedMalformed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveResult {
    pub service: &'static str,
    pub outcome: Live,
}

/// Where the live checks go. `llm: None` means the effective base_url setting.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub llm: Option<String>,
    pub tavily: String,
    pub github: String,
    pub timeout: Duration,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            llm: None,
            tavily: DEFAULT_TAVILY_URL.into(),
            github: DEFAULT_GITHUB_URL.into(),
            timeout: LIVE_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub keys: Vec<KeyStatus>,
    pub dotenv: Dotenv,
    pub config: ConfigState,
    pub settings: Vec<Setting>,
    pub live: Option<Vec<LiveResult>>,
}

pub fn build_report(
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
    dotenv: Dotenv,
    config_path: &Path,
) -> Report {
    let (file, config) = load_config(config_path);
    Report {
        keys: KEYS.iter().map(|k| key_status(k, before, after)).collect(),
        dotenv,
        config,
        settings: settings(&file, before, after),
        live: None,
    }
}

/// True when `--live` would send the (credit-spending) Tavily search.
pub fn tavily_will_run(report: &Report) -> bool {
    report
        .keys
        .iter()
        .any(|k| k.name == "TAVILY_API_KEY" && k.origin != Origin::Unset && k.problems.is_empty())
}

/// Ask each service about every key that is set and well-formed. Response bodies are discarded.
pub fn run_live(
    report: &Report,
    after: &dyn Fn(&str) -> Option<String>,
    endpoints: &Endpoints,
) -> Vec<LiveResult> {
    let agent = ureq::AgentBuilder::new().timeout(endpoints.timeout).build();
    let llm_base = endpoints.llm.clone().unwrap_or_else(|| {
        report
            .settings
            .iter()
            .find(|s| s.name == "base_url")
            .map(|s| s.value.clone())
            .unwrap_or_default()
    });
    let url = |base: &str, path: &str| format!("{}{path}", base.trim_end_matches('/'));
    report
        .keys
        .iter()
        .map(|k| {
            let service = match k.name {
                "LLM_API_KEY" => "LLM API",
                "TAVILY_API_KEY" => "Tavily",
                _ => "GitHub",
            };
            let outcome = match after(k.name) {
                None => Live::SkippedUnset,
                Some(_) if !k.problems.is_empty() => Live::SkippedMalformed,
                Some(key) => {
                    let auth = format!("Bearer {key}");
                    let resp = match k.name {
                        "LLM_API_KEY" => agent
                            .get(&url(&llm_base, "/v1/models"))
                            .set("Authorization", &auth)
                            .call(),
                        "TAVILY_API_KEY" => agent
                            .post(&url(&endpoints.tavily, "/search"))
                            .set("Authorization", &auth)
                            .set("Content-Type", "application/json")
                            .send_string(r#"{"query":"skillgen key check","max_results":1}"#),
                        _ => agent
                            .get(&url(&endpoints.github, "/rate_limit"))
                            .set("Authorization", &auth)
                            .set("User-Agent", "skillgen")
                            .call(),
                    };
                    // Bodies are dropped unread: they may echo the key.
                    match resp {
                        Ok(_) => Live::Ok,
                        Err(ureq::Error::Status(code, _)) => Live::Status(code),
                        Err(ureq::Error::Transport(_)) => Live::Unreachable,
                    }
                }
            };
            LiveResult { service, outcome }
        })
        .collect()
}

pub fn problem_count(report: &Report) -> usize {
    let keys: usize = report
        .keys
        .iter()
        .map(|k| k.problems.len() + usize::from(k.required && k.origin == Origin::Unset))
        .sum();
    let live = report
        .live
        .iter()
        .flatten()
        .filter(|l| matches!(l.outcome, Live::Status(_) | Live::Unreachable))
        .count();
    keys + usize::from(report.dotenv == Dotenv::Failed)
        + usize::from(matches!(report.config, ConfigState::Invalid(_)))
        + live
}

pub fn exit_code(report: &Report) -> i32 {
    i32::from(problem_count(report) > 0)
}

pub fn render(report: &Report) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let _ = writeln!(
        o,
        "skillgen check (secret values are never printed)\n\nSecrets"
    );
    for k in &report.keys {
        let role = match k.name {
            "LLM_API_KEY" => "required",
            "TAVILY_API_KEY" => "optional; web search fallback in update mode for claims the registries cannot verify",
            _ => "optional; only raises the GitHub API rate limit",
        };
        let _ = writeln!(o, "{} ({role})", k.name);
        match k.origin {
            Origin::Unset if k.required => {
                let _ = writeln!(o, "  status: unset\n  PROBLEM: {REQUIRED_UNSET}");
            }
            Origin::Unset => {
                let _ = writeln!(o, "  status: unset\n  info: not set (optional)");
            }
            origin => {
                let from = if origin == Origin::Shell {
                    "shell"
                } else {
                    "dotenv file"
                };
                let unit = if k.len == 1 {
                    "character"
                } else {
                    "characters"
                };
                let _ = writeln!(o, "  status: set, from {from}\n  length: {} {unit}", k.len);
                if let Some(ok) = k.prefix_ok {
                    let _ = writeln!(
                        o,
                        "  expected prefix: {}",
                        if ok {
                            "ok"
                        } else {
                            "mismatch (Tavily keys start with tvly-)"
                        }
                    );
                }
                if k.problems.is_empty() {
                    let _ = writeln!(o, "  format: ok");
                }
                for p in &k.problems {
                    let _ = writeln!(o, "  PROBLEM: {}", p.message());
                }
            }
        }
    }
    let _ = writeln!(o, "\nSettings");
    let _ = writeln!(o, "dotenv file: {}", match report.dotenv {
        Dotenv::NotFound => "not found in the current directory",
        Dotenv::Loaded => "loaded from the current directory",
        Dotenv::Failed => "PROBLEM: dotenv file could not be loaded (malformed line or unreadable; details hidden because they may contain secrets)",
    });
    let _ = match &report.config {
        ConfigState::NotFound => writeln!(o, "skillgen.toml: not found (using env and defaults)"),
        ConfigState::Parsed => writeln!(o, "skillgen.toml: found and parsed"),
        ConfigState::Invalid(e) => writeln!(o, "skillgen.toml: PROBLEM: {e} (ignored below)"),
    };
    for s in &report.settings {
        let _ = writeln!(o, "{}: {} (source: {})", s.name, s.value, s.source);
    }
    match &report.live {
        None => {
            let _ = writeln!(o, "\nLive checks: not run (use `skillgen check --live` to ask each service whether it accepts the key)");
        }
        Some(live) => {
            let _ = writeln!(o, "\nLive checks");
            for l in live {
                let _ = writeln!(o, "  {}: {}", l.service, live_detail(l.outcome));
            }
        }
    }
    let n = problem_count(report);
    let _ = if n == 0 {
        write!(o, "\nSummary: no problems found; exit code 0 (0 = everything checked is fine, 1 = at least one problem).")
    } else {
        write!(o, "\nSummary: {n} problem(s) found; exit code 1 (0 = everything checked is fine, 1 = at least one problem).")
    };
    o
}

/// Whole command: build, optionally run live checks (notice first), print, return the exit code.
pub fn run(
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
    dotenv: Dotenv,
    config_path: &Path,
    live: Option<&Endpoints>,
    out: &mut dyn std::io::Write,
) -> i32 {
    let report = build_with_live(before, after, dotenv, config_path, live, out);
    let _ = writeln!(out, "{}", render(&report));
    exit_code(&report)
}

/// The report, with live results when `live` is given (the Tavily credit notice first, on `notice`).
fn build_with_live(
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
    dotenv: Dotenv,
    config_path: &Path,
    live: Option<&Endpoints>,
    notice: &mut dyn std::io::Write,
) -> Report {
    let mut report = build_report(before, after, dotenv, config_path);
    if let Some(endpoints) = live {
        if tavily_will_run(&report) {
            let _ = writeln!(notice, "{TAVILY_NOTICE}\n");
            let _ = notice.flush();
        }
        report.live = Some(run_live(&report, after, endpoints));
    }
    report
}

pub const REQUIRED_UNSET: &str = "required but not set";

/// Text of one live result, shared by the text report and `--json`.
pub fn live_detail(outcome: Live) -> String {
    match outcome {
        Live::Ok => "OK (key accepted)".to_string(),
        Live::Status(c @ (401 | 403)) => format!("HTTP {c} - key rejected"),
        Live::Status(404) => "HTTP 404 - wrong base URL (endpoint not found)".to_string(),
        Live::Status(429) => "HTTP 429 - rate limited or out of credits".to_string(),
        Live::Status(c) => format!("HTTP {c} - unexpected response from the service"),
        Live::Unreachable => "cannot reach the service (timeout or connection error)".to_string(),
        Live::SkippedUnset => "skipped (not set)".to_string(),
        Live::SkippedMalformed => "skipped (fix the format problems first)".to_string(),
    }
}

/// `--json` body of `skillgen check`. Built only from [`Report`], which holds no secret value.
#[derive(Debug, serde::Serialize)]
pub struct CheckJson {
    pub ok: bool,
    pub secrets: Vec<SecretJson>,
    pub settings: SettingsJson,
    pub live: Option<Vec<LiveJson>>,
    pub problems: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct SecretJson {
    pub name: &'static str,
    pub status: &'static str,
    pub origin: &'static str,
    pub length: usize,
    pub format_ok: bool,
    pub problems: Vec<&'static str>,
}

#[derive(Debug, serde::Serialize)]
pub struct SettingJson {
    pub value: String,
    pub source: String,
}

#[derive(Debug, serde::Serialize)]
pub struct SettingsJson {
    pub dotenv_loaded: bool,
    pub toml_status: String,
    pub out_dir: SettingJson,
    pub model: SettingJson,
    pub base_url: SettingJson,
}

#[derive(Debug, serde::Serialize)]
pub struct LiveJson {
    pub service: &'static str,
    pub ok: bool,
    pub detail: String,
}

pub fn to_json(report: &Report) -> CheckJson {
    let secrets = report
        .keys
        .iter()
        .map(|k| {
            let mut problems: Vec<&'static str> = k.problems.iter().map(|p| p.message()).collect();
            if k.required && k.origin == Origin::Unset {
                problems.push(REQUIRED_UNSET);
            }
            SecretJson {
                name: k.name,
                status: if k.origin == Origin::Unset {
                    "unset"
                } else {
                    "set"
                },
                origin: match k.origin {
                    Origin::Shell => "shell",
                    Origin::DotenvFile => "dotenv",
                    Origin::Unset => "none",
                },
                length: k.len,
                format_ok: k.problems.is_empty() && k.prefix_ok != Some(false),
                problems,
            }
        })
        .collect();
    let setting = |name: &str| {
        let s = report.settings.iter().find(|s| s.name == name);
        SettingJson {
            value: s.map(|s| s.value.clone()).unwrap_or_default(),
            source: s.map(|s| s.source.clone()).unwrap_or_default(),
        }
    };
    let settings = SettingsJson {
        dotenv_loaded: report.dotenv == Dotenv::Loaded,
        toml_status: match &report.config {
            ConfigState::NotFound => "not_found".into(),
            ConfigState::Parsed => "parsed".into(),
            ConfigState::Invalid(e) => format!("invalid: {e}"),
        },
        out_dir: setting("out_dir"),
        model: setting("model"),
        base_url: setting("base_url"),
    };
    let live = report.live.as_ref().map(|v| {
        v.iter()
            .map(|l| LiveJson {
                service: l.service,
                ok: l.outcome == Live::Ok,
                detail: live_detail(l.outcome),
            })
            .collect()
    });
    let problems = problem_count(report);
    CheckJson {
        ok: problems == 0,
        secrets,
        settings,
        live,
        problems,
    }
}

/// `skillgen check [--live] --json`: same report and exit code as [`run`]; one JSON object on
/// `out`, the Tavily credit notice on `err`. Never contains a secret value.
pub fn run_json(
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
    dotenv: Dotenv,
    config_path: &Path,
    live: Option<&Endpoints>,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let report = build_with_live(before, after, dotenv, config_path, live, err);
    crate::json::emit(out, "check", &to_json(&report));
    exit_code(&report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const SECRET: &str = "sk-super-secret-123";
    const TAVILY: &str = "tvly-super-secret-123";

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn look(m: &HashMap<String, String>) -> impl Fn(&str) -> Option<String> + '_ {
        move |k| m.get(k).cloned()
    }

    fn no_config() -> std::path::PathBuf {
        std::env::temp_dir()
            .join("skillgen-check-no-such-dir")
            .join("skillgen.toml")
    }

    fn report_for(before: &[(&str, &str)], after: &[(&str, &str)]) -> Report {
        let (b, a) = (env(before), env(after));
        let r = build_report(&look(&b), &look(&a), Dotenv::Loaded, &no_config());
        r
    }

    fn assert_masked(text: &str, secrets: &[&str]) {
        for s in secrets {
            assert!(!text.contains(s), "secret leaked in:\n{text}");
            // no fragment past the public prefix either
            assert!(
                !text.contains("super-secret"),
                "secret fragment leaked in:\n{text}"
            );
        }
    }

    /// Mock that answers `n` connections with `status`, returning the raw requests.
    fn mock(status: &'static str, n: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut reqs = Vec::new();
            for _ in 0..n {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                loop {
                    let k = s.read(&mut chunk).unwrap();
                    buf.extend_from_slice(&chunk[..k]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(i) = text.find("\r\n\r\n") {
                        let len = text[..i]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if buf.len() >= i + 4 + len {
                            break;
                        }
                    }
                    if k == 0 {
                        break;
                    }
                }
                // The body echoes the key to prove it is never printed.
                let body = format!("{{\"error\":\"bad key {SECRET} {TAVILY}\"}}");
                let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                s.write_all(resp.as_bytes()).unwrap();
                reqs.push(String::from_utf8_lossy(&buf).to_string());
            }
            reqs
        });
        (url, h)
    }

    fn closed_port() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        drop(l);
        url
    }

    fn eps(llm: &str, tavily: &str, github: &str) -> Endpoints {
        Endpoints {
            llm: Some(llm.into()),
            tavily: tavily.into(),
            github: github.into(),
            timeout: Duration::from_secs(3),
        }
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    // ---- args ----

    #[test]
    fn args_select_tui_check_or_usage() {
        assert_eq!(parse_args(&args(&[])), Ok(Cmd::Tui));
        assert_eq!(
            parse_args(&args(&["check"])),
            Ok(Cmd::Check { live: false })
        );
        assert_eq!(
            parse_args(&args(&["check", "--live"])),
            Ok(Cmd::Check { live: true })
        );
        for bad in [
            &["--live"][..],
            &["chek"],
            &["check", "--lve"],
            &["check", "--live", "x"],
            &["check", "check"],
        ] {
            let e = parse_args(&args(bad)).unwrap_err();
            assert_eq!(e, USAGE);
        }
        assert!(USAGE.contains("skillgen check --live"));
    }

    #[test]
    fn args_select_lint_with_exactly_one_path() {
        assert_eq!(
            parse_args(&args(&["lint", "skills/a"])),
            Ok(Cmd::Lint {
                path: "skills/a".into()
            })
        );
        for bad in [&["lint"][..], &["lint", "a", "b"]] {
            assert_eq!(parse_args(&args(bad)), Err(USAGE));
        }
        assert!(USAGE.contains("skillgen lint <path>"));
    }

    #[test]
    fn args_select_create_and_update_or_usage() {
        assert_eq!(
            parse_args(&args(&[
                "create",
                "--name",
                "a",
                "--purpose",
                "p",
                "--dry-run"
            ])),
            Ok(Cmd::Create(CreateArgs {
                name: Some("a".into()),
                purpose: Some("p".into()),
                dry_run: true,
                ..Default::default()
            }))
        );
        assert_eq!(
            parse_args(&args(&["update", "s/a"])),
            Ok(Cmd::Update {
                path: "s/a".into(),
                yes: false
            })
        );
        assert_eq!(
            parse_args(&args(&["update", "s/a", "--yes"])),
            Ok(Cmd::Update {
                path: "s/a".into(),
                yes: true
            })
        );
        for bad in [
            &["create", "--bogus"][..],
            &["create", "--name"],
            &["update"],
            &["update", "a", "--force"],
            &["delete"],
            &["--yes"],
        ] {
            assert_eq!(parse_args(&args(bad)), Err(USAGE), "{bad:?}");
        }
        for needle in [
            "skillgen create --name <n> --purpose <text>",
            "--stack",
            "--level",
            "--language",
            "--out",
            "--overwrite",
            "--dry-run",
            "skillgen update <path> [--yes]",
        ] {
            assert!(USAGE.contains(needle), "usage lacks {needle}");
        }
    }

    #[test]
    fn args_select_suggest_with_exactly_one_path() {
        assert_eq!(
            parse_args(&args(&["suggest", "s/a"])),
            Ok(Cmd::Suggest { path: "s/a".into() })
        );
        for bad in [
            &["suggest"][..],
            &["suggest", "a", "b"],
            &["suggest", "a", "--yes"],
            &["suggest", "--yes"],
        ] {
            assert_eq!(parse_args(&args(bad)), Err(USAGE), "{bad:?}");
        }
        for needle in [
            "skillgen suggest <path>",
            "TAVILY_API_KEY",
            "never edits the skill",
        ] {
            assert!(USAGE.contains(needle), "usage lacks {needle}");
        }
        // The other subcommands keep parsing as before.
        assert_eq!(
            parse_args(&args(&["update", "s/a", "--yes"])),
            Ok(Cmd::Update {
                path: "s/a".into(),
                yes: true
            })
        );
        assert_eq!(
            parse_args(&args(&["lint", "s/a"])),
            Ok(Cmd::Lint { path: "s/a".into() })
        );
    }

    // ---- origin ----

    #[test]
    fn origin_distinguishes_shell_dotenv_and_unset() {
        let before = env(&[("LLM_API_KEY", SECRET)]);
        let after = env(&[("LLM_API_KEY", SECRET), ("GITHUB_TOKEN", "ghp_x")]);
        assert_eq!(
            origin("LLM_API_KEY", &look(&before), &look(&after)),
            Origin::Shell
        );
        assert_eq!(
            origin("GITHUB_TOKEN", &look(&before), &look(&after)),
            Origin::DotenvFile
        );
        assert_eq!(
            origin("TAVILY_API_KEY", &look(&before), &look(&after)),
            Origin::Unset
        );
    }

    #[test]
    fn key_status_reports_length_in_chars_and_tavily_prefix() {
        let r = report_for(
            &[],
            &[
                ("LLM_API_KEY", "ñandú-12"),
                ("TAVILY_API_KEY", TAVILY),
                ("GITHUB_TOKEN", "ghp_abc"),
            ],
        );
        assert_eq!(
            r.keys[0],
            KeyStatus {
                name: "LLM_API_KEY",
                required: true,
                origin: Origin::DotenvFile,
                len: 8,
                prefix_ok: None,
                problems: vec![]
            }
        );
        assert_eq!(
            (r.keys[1].prefix_ok, r.keys[1].len),
            (Some(true), TAVILY.chars().count())
        );
        assert_eq!(r.keys[2].prefix_ok, None);
        let r = report_for(
            &[],
            &[("LLM_API_KEY", SECRET), ("TAVILY_API_KEY", "abc-123")],
        );
        assert_eq!(r.keys[1].prefix_ok, Some(false));
        let text = render(&r);
        assert!(text.contains("expected prefix: mismatch"), "{text}");
        let text = render(&report_for(
            &[],
            &[("LLM_API_KEY", SECRET), ("TAVILY_API_KEY", TAVILY)],
        ));
        assert!(text.contains("expected prefix: ok"), "{text}");
        assert!(
            text.contains("from dotenv file") && text.contains("length: 19 characters"),
            "{text}"
        );
    }

    // ---- format problems ----

    #[test]
    fn each_format_problem_is_flagged() {
        assert_eq!(format_problems("sk-abc123"), vec![]);
        assert_eq!(format_problems(""), vec![Problem::Empty]);
        assert_eq!(format_problems("  \t "), vec![Problem::Empty]);
        assert_eq!(format_problems(" sk-abc"), vec![Problem::OuterWhitespace]);
        assert_eq!(format_problems("sk-abc "), vec![Problem::OuterWhitespace]);
        assert_eq!(format_problems("\"sk-abc\""), vec![Problem::Quoted]);
        assert_eq!(format_problems("'sk-abc'"), vec![Problem::Quoted]);
        assert_eq!(format_problems("sk-a\nbc"), vec![Problem::LineBreak]);
        assert_eq!(format_problems("sk-a\rbc"), vec![Problem::LineBreak]);
        assert_eq!(
            format_problems("sk-abc\n"),
            vec![Problem::OuterWhitespace, Problem::LineBreak]
        );
        assert_eq!(format_problems("sk abc"), vec![Problem::InnerSpace]);
        for p in [
            Problem::Empty,
            Problem::OuterWhitespace,
            Problem::Quoted,
            Problem::LineBreak,
            Problem::InnerSpace,
        ] {
            assert!(!p.message().is_empty());
        }
    }

    #[test]
    fn format_problems_are_printed_as_messages_and_fail_the_check() {
        for (value, problem) in [
            ("", Problem::Empty),
            ("  sk-super-secret-123", Problem::OuterWhitespace),
            ("\"sk-super-secret-123\"", Problem::Quoted),
            ("sk-super\nsecret-123", Problem::LineBreak),
            ("sk-super secret-123", Problem::InnerSpace),
        ] {
            let r = report_for(&[("LLM_API_KEY", value)], &[("LLM_API_KEY", value)]);
            assert_eq!(r.keys[0].problems, vec![problem]);
            let text = render(&r);
            assert!(
                text.contains(&format!("PROBLEM: {}", problem.message())),
                "{text}"
            );
            assert_eq!(exit_code(&r), 1);
            assert_masked(&text, &[SECRET]);
            assert_masked(&format!("{r:?}"), &[SECRET]);
        }
    }

    // ---- required vs optional ----

    #[test]
    fn missing_required_key_fails_but_missing_optional_keys_do_not() {
        let r = report_for(&[], &[]);
        assert_eq!(exit_code(&r), 1);
        assert_eq!(problem_count(&r), 1);
        let text = render(&r);
        assert!(
            text.contains("LLM_API_KEY (required)")
                && text.contains("PROBLEM: required but not set"),
            "{text}"
        );
        assert!(
            text.contains("TAVILY_API_KEY (optional; web search fallback in update mode"),
            "{text}"
        );
        assert!(!text.contains("not implemented"), "{text}");
        assert!(text.contains("exit code 1"), "{text}");

        let r = report_for(&[("LLM_API_KEY", SECRET)], &[("LLM_API_KEY", SECRET)]);
        assert_eq!(exit_code(&r), 0);
        let text = render(&r);
        assert!(
            text.contains("from shell") && text.contains("info: not set (optional)"),
            "{text}"
        );
        assert!(
            text.lines().last().unwrap().contains("no problems found")
                && text.contains("exit code 0"),
            "{text}"
        );
        assert_masked(&text, &[SECRET]);
        assert_masked(&format!("{r:?}"), &[SECRET]);
    }

    #[test]
    fn dotenv_failure_is_a_problem_without_details() {
        let (b, a) = (
            env(&[("LLM_API_KEY", SECRET)]),
            env(&[("LLM_API_KEY", SECRET)]),
        );
        let r = build_report(&look(&b), &look(&a), Dotenv::Failed, &no_config());
        assert_eq!(exit_code(&r), 1);
        assert!(
            render(&r).contains("PROBLEM: dotenv file could not be loaded"),
            "{}",
            render(&r)
        );
        let r = build_report(&look(&b), &look(&a), Dotenv::NotFound, &no_config());
        assert!(render(&r).contains("dotenv file: not found"));
    }

    // ---- settings ----

    #[test]
    fn effective_settings_follow_env_then_toml_then_default() {
        let file = FileConfig {
            out_dir: Some("/toml/out".into()),
            model: Some("toml-model".into()),
            base_url: None,
            ..Default::default()
        };
        let before = env(&[("LLM_API_MODEL", "shell-model")]);
        let after = env(&[
            ("LLM_API_MODEL", "shell-model"),
            ("SKILLGEN_OUT_DIR", "/dotenv/out"),
        ]);
        let s = settings(&file, &look(&before), &look(&after));
        assert_eq!(
            s[0],
            Setting {
                name: "out_dir",
                value: "/dotenv/out".into(),
                source: "env SKILLGEN_OUT_DIR (dotenv file)".into()
            }
        );
        assert_eq!(
            s[1],
            Setting {
                name: "model",
                value: "shell-model".into(),
                source: "env LLM_API_MODEL (shell)".into()
            }
        );
        assert_eq!(
            s[2],
            Setting {
                name: "base_url",
                value: "https://api.llmapi.ai".into(),
                source: "default".into()
            }
        );

        let none = env(&[]);
        let s = settings(&file, &look(&none), &look(&none));
        assert_eq!(
            (s[0].value.as_str(), s[0].source.as_str()),
            ("/toml/out", "skillgen.toml")
        );
        assert_eq!(
            (s[1].value.as_str(), s[1].source.as_str()),
            ("toml-model", "skillgen.toml")
        );
        let s = settings(&FileConfig::default(), &look(&none), &look(&none));
        assert_eq!(
            (s[0].value.as_str(), s[1].value.as_str()),
            ("./skills", "gpt-4o")
        );
        assert_eq!(s[0].source, "default (HOME and USERPROFILE unset)");
        assert!(s[1..].iter().all(|x| x.source == "default"));
        let home = env(&[("HOME", "/h")]);
        let s = settings(&FileConfig::default(), &look(&home), &look(&home));
        assert_eq!(
            s[0].value,
            Path::new("/h").join(".agents/skills").display().to_string()
        );
        assert_eq!(s[0].source, "default (HOME/.agents/skills)");
        let profile = env(&[("USERPROFILE", "/u")]);
        let s = settings(&FileConfig::default(), &look(&profile), &look(&profile));
        assert_eq!(s[0].source, "default (USERPROFILE/.agents/skills)");
        // An existing skillgen.toml out_dir keeps winning over the new default.
        let s = settings(&file, &look(&home), &look(&home));
        assert_eq!(
            (s[0].value.as_str(), s[0].source.as_str()),
            ("/toml/out", "skillgen.toml")
        );
    }

    #[test]
    fn config_file_is_reported_found_missing_or_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("skillgen.toml");
        assert_eq!(
            load_config(&p),
            (FileConfig::default(), ConfigState::NotFound)
        );
        std::fs::write(&p, "model = \"m\"\n").unwrap();
        assert_eq!(
            load_config(&p),
            (
                FileConfig {
                    model: Some("m".into()),
                    ..Default::default()
                },
                ConfigState::Parsed
            )
        );
        std::fs::write(&p, "out_dir = [").unwrap();
        let (f, st) = load_config(&p);
        assert_eq!(f, FileConfig::default());
        assert!(
            matches!(&st, ConfigState::Invalid(e) if e.contains("invalid skillgen.toml")),
            "{st:?}"
        );

        let a = env(&[("LLM_API_KEY", SECRET)]);
        let r = build_report(&look(&a), &look(&a), Dotenv::NotFound, &p);
        assert_eq!(exit_code(&r), 1);
        let text = render(&r);
        assert!(
            text.contains("skillgen.toml: PROBLEM: invalid skillgen.toml"),
            "{text}"
        );
        std::fs::write(&p, "base_url = \"http://toml\"\n").unwrap();
        let text = render(&build_report(&look(&a), &look(&a), Dotenv::NotFound, &p));
        assert!(text.contains("skillgen.toml: found and parsed"), "{text}");
        assert!(
            text.contains("base_url: http://toml (source: skillgen.toml)"),
            "{text}"
        );
    }

    // ---- live ----

    #[test]
    fn live_ok_sends_bearer_headers_to_each_service() {
        let (llm, hl) = mock("200 OK", 1);
        let (tav, ht) = mock("200 OK", 1);
        let (gh, hg) = mock("200 OK", 1);
        let a = env(&[
            ("LLM_API_KEY", SECRET),
            ("TAVILY_API_KEY", TAVILY),
            ("GITHUB_TOKEN", "ghp_super-secret-123"),
        ]);
        let mut out = Vec::new();
        let code = run(
            &look(&a),
            &look(&a),
            Dotenv::Loaded,
            &no_config(),
            Some(&eps(&llm, &tav, &gh)),
            &mut out,
        );
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, 0, "{text}");
        let (l, t, g) = (
            hl.join().unwrap().remove(0),
            ht.join().unwrap().remove(0),
            hg.join().unwrap().remove(0),
        );
        assert!(l.starts_with("GET /v1/models HTTP/1.1"), "{l}");
        assert!(l.to_ascii_lowercase().contains(&format!(
            "authorization: bearer {}",
            SECRET.to_ascii_lowercase()
        )));
        assert!(t.starts_with("POST /search HTTP/1.1"), "{t}");
        assert!(t
            .to_ascii_lowercase()
            .contains(&format!("authorization: bearer {TAVILY}")));
        assert!(
            t.ends_with(r#"{"query":"skillgen key check","max_results":1}"#),
            "{t}"
        );
        assert!(g.starts_with("GET /rate_limit HTTP/1.1"), "{g}");
        assert!(g
            .to_ascii_lowercase()
            .contains("authorization: bearer ghp_super-secret-123"));
        assert!(g.to_ascii_lowercase().contains("user-agent: skillgen"));
        assert!(
            text.find(TAVILY_NOTICE).unwrap() < text.find("Live checks").unwrap(),
            "{text}"
        );
        assert!(
            text.contains("LLM API: OK")
                && text.contains("Tavily: OK")
                && text.contains("GitHub: OK"),
            "{text}"
        );
        assert_masked(&text, &[SECRET, TAVILY, "ghp_super-secret-123"]);
    }

    #[test]
    fn live_failures_explain_status_and_never_print_key_or_body() {
        for (status, code, hint) in [
            ("401 Unauthorized", 401, "key rejected"),
            ("403 Forbidden", 403, "key rejected"),
            ("404 Not Found", 404, "wrong base URL"),
        ] {
            let (llm, hl) = mock(status, 1);
            let (tav, ht) = mock(status, 1);
            let a = env(&[("LLM_API_KEY", SECRET), ("TAVILY_API_KEY", TAVILY)]);
            let r = build_report(&look(&a), &look(&a), Dotenv::Loaded, &no_config());
            let live = run_live(&r, &look(&a), &eps(&llm, &tav, &closed_port()));
            hl.join().unwrap();
            ht.join().unwrap();
            assert_eq!(
                live[0],
                LiveResult {
                    service: "LLM API",
                    outcome: Live::Status(code)
                }
            );
            assert_eq!(
                live[1],
                LiveResult {
                    service: "Tavily",
                    outcome: Live::Status(code)
                }
            );
            assert_eq!(
                live[2],
                LiveResult {
                    service: "GitHub",
                    outcome: Live::SkippedUnset
                }
            );
            let r = Report {
                live: Some(live),
                ..r
            };
            let text = render(&r);
            assert!(
                text.contains(&format!("LLM API: HTTP {code} - {hint}")),
                "{text}"
            );
            assert!(!text.contains("bad key"), "response body printed:\n{text}");
            assert_eq!(exit_code(&r), 1);
            assert_masked(&text, &[SECRET, TAVILY]);
            assert_masked(&format!("{r:?}"), &[SECRET, TAVILY]);
        }
    }

    #[test]
    fn live_unreachable_and_skipped_keys() {
        let a = env(&[
            ("LLM_API_KEY", SECRET),
            ("TAVILY_API_KEY", " tvly-super-secret-123"),
            ("GITHUB_TOKEN", "ghp_super-secret-123"),
        ]);
        let mut out = Vec::new();
        let code = run(
            &look(&a),
            &look(&a),
            Dotenv::Loaded,
            &no_config(),
            Some(&eps(&closed_port(), &closed_port(), &closed_port())),
            &mut out,
        );
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, 1);
        assert!(
            text.contains("LLM API: cannot reach") && text.contains("GitHub: cannot reach"),
            "{text}"
        );
        assert!(
            text.contains("Tavily: skipped (fix the format problems first)"),
            "{text}"
        );
        // The Tavily search would not run, so no credit notice.
        assert!(!text.contains(TAVILY_NOTICE), "{text}");
        assert_masked(&text, &[SECRET, TAVILY, "ghp_super-secret-123"]);
    }

    // ---- --json ----

    use crate::json::test_support::{keys_of, one_object, sorted};
    use serde_json::Value;

    const CHECK_KEYS: &[&str] = &["ok", "secrets", "settings", "live", "problems"];

    fn sargs(a: &[&str]) -> Result<(Cmd, bool), &'static str> {
        parse_invocation(&args(a))
    }

    #[test]
    fn json_flag_is_accepted_before_or_after_subcommand_arguments() {
        let lint = Cmd::Lint { path: "s/a".into() };
        for a in [
            &["lint", "s/a", "--json"][..],
            &["lint", "--json", "s/a"],
            &["--json", "lint", "s/a"],
        ] {
            assert_eq!(sargs(a), Ok((lint.clone(), true)), "{a:?}");
        }
        assert_eq!(sargs(&["lint", "s/a"]), Ok((lint, false)));
        let up = Cmd::Update {
            path: "s/a".into(),
            yes: true,
        };
        assert_eq!(
            sargs(&["update", "--json", "s/a", "--yes"]),
            Ok((up.clone(), true))
        );
        assert_eq!(sargs(&["update", "s/a", "--yes", "--json"]), Ok((up, true)));
        assert_eq!(
            sargs(&["suggest", "s/a", "--json"]),
            Ok((Cmd::Suggest { path: "s/a".into() }, true))
        );
        assert_eq!(
            sargs(&["check", "--json", "--live"]),
            Ok((Cmd::Check { live: true }, true))
        );
        assert_eq!(
            sargs(&["check", "--live", "--json"]),
            Ok((Cmd::Check { live: true }, true))
        );
        assert_eq!(
            sargs(&["check", "--json"]),
            Ok((Cmd::Check { live: false }, true))
        );
        let create = Cmd::Create(CreateArgs {
            name: Some("a".into()),
            purpose: Some("p".into()),
            dry_run: true,
            ..Default::default()
        });
        for a in [
            &[
                "create",
                "--json",
                "--name",
                "a",
                "--purpose",
                "p",
                "--dry-run",
            ][..],
            &[
                "create",
                "--name",
                "a",
                "--purpose",
                "p",
                "--dry-run",
                "--json",
            ],
            &[
                "create",
                "--name",
                "a",
                "--json",
                "--purpose",
                "p",
                "--dry-run",
            ],
        ] {
            assert_eq!(sargs(a), Ok((create.clone(), true)), "{a:?}");
        }
        assert_eq!(sargs(&[]), Ok((Cmd::Tui, false)));
        // Usage errors stay usage errors (exit 2, no JSON object) with --json.
        for bad in [
            &["--json"][..],
            &["bogus", "--json"],
            &["check", "--lve", "--json"],
            &["check", "--json", "--json"],
            &["lint", "--json"],
            &["create", "--name", "--json"],
            &["update", "a", "--force", "--json"],
            &["suggest", "--json"],
        ] {
            assert_eq!(sargs(bad), Err(USAGE), "{bad:?}");
        }
        assert!(USAGE.contains("--json"));
    }

    fn run_json_with(
        before: &[(&str, &str)],
        after: &[(&str, &str)],
        live: Option<&Endpoints>,
    ) -> (i32, String, String) {
        let (b, a) = (env(before), env(after));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_json(
            &look(&b),
            &look(&a),
            Dotenv::Loaded,
            &no_config(),
            live,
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
    fn check_json_reports_secrets_without_values() {
        let after = [("LLM_API_KEY", SECRET), ("TAVILY_API_KEY", TAVILY)];
        let (code, out, err) = run_json_with(&[("LLM_API_KEY", SECRET)], &after, None);
        assert_eq!((code, err.as_str()), (0, ""));
        let v = one_object(&out, "check", CHECK_KEYS);
        assert_masked(&out, &[SECRET, TAVILY]);
        assert_eq!(
            (v["ok"].as_bool(), v["problems"].as_u64(), v["live"].clone()),
            (Some(true), Some(0), Value::Null)
        );
        let s = v["secrets"].as_array().unwrap();
        assert_eq!(s.len(), 3);
        for x in s {
            assert_eq!(
                keys_of(x),
                sorted(&[
                    "name",
                    "status",
                    "origin",
                    "length",
                    "format_ok",
                    "problems"
                ])
            );
        }
        assert_eq!(
            (
                s[0]["name"].as_str(),
                s[0]["status"].as_str(),
                s[0]["origin"].as_str()
            ),
            (Some("LLM_API_KEY"), Some("set"), Some("shell"))
        );
        assert_eq!(
            (s[0]["length"].as_u64(), s[0]["format_ok"].as_bool()),
            (Some(SECRET.len() as u64), Some(true))
        );
        assert_eq!(
            (s[1]["origin"].as_str(), s[1]["length"].as_u64()),
            (Some("dotenv"), Some(TAVILY.len() as u64))
        );
        assert_eq!(
            (
                s[2]["name"].as_str(),
                s[2]["status"].as_str(),
                s[2]["origin"].as_str(),
                s[2]["length"].as_u64()
            ),
            (Some("GITHUB_TOKEN"), Some("unset"), Some("none"), Some(0))
        );
        assert_eq!(s[2]["problems"], Value::Array(vec![]));
        let st = &v["settings"];
        assert_eq!(
            keys_of(st),
            sorted(&[
                "dotenv_loaded",
                "toml_status",
                "out_dir",
                "model",
                "base_url"
            ])
        );
        assert_eq!(
            (st["dotenv_loaded"].as_bool(), st["toml_status"].as_str()),
            (Some(true), Some("not_found"))
        );
        assert_eq!(keys_of(&st["model"]), sorted(&["value", "source"]));
        assert_eq!(
            (
                st["model"]["value"].as_str(),
                st["model"]["source"].as_str()
            ),
            (Some("gpt-4o"), Some("default"))
        );
        assert_eq!(st["base_url"]["value"], "https://api.llmapi.ai");
        assert_eq!(st["out_dir"]["value"], "./skills");
    }

    #[test]
    fn check_json_counts_problems_and_masks_malformed_values() {
        let quoted = "\"sk-super-secret-123\"";
        let (code, out, _) = run_json_with(
            &[],
            &[
                ("LLM_API_KEY", quoted),
                ("TAVILY_API_KEY", "abc-super-secret-123"),
            ],
            None,
        );
        assert_eq!(code, 1);
        let v = one_object(&out, "check", CHECK_KEYS);
        assert_masked(&out, &[SECRET, quoted, "abc-super-secret-123"]);
        assert_eq!(
            (v["ok"].as_bool(), v["problems"].as_u64()),
            (Some(false), Some(1))
        );
        assert_eq!(v["secrets"][0]["format_ok"], false);
        assert_eq!(v["secrets"][0]["problems"][0], Problem::Quoted.message());
        assert_eq!(
            v["secrets"][1]["format_ok"], false,
            "Tavily prefix mismatch"
        );
        // Missing required key.
        let (code, out, _) = run_json_with(&[], &[], None);
        assert_eq!(code, 1);
        let v = one_object(&out, "check", CHECK_KEYS);
        assert_eq!(v["secrets"][0]["problems"][0], "required but not set");
        assert_eq!(v["problems"], 1);
    }

    #[test]
    fn check_json_live_error_path_never_leaks_key_or_body() {
        let (llm, hl) = mock("401 Unauthorized", 1);
        let (tav, ht) = mock("401 Unauthorized", 1);
        let a = [
            ("LLM_API_KEY", SECRET),
            ("TAVILY_API_KEY", TAVILY),
            ("GITHUB_TOKEN", "ghp_super-secret-123"),
        ];
        let (code, out, err) = run_json_with(&a, &a, Some(&eps(&llm, &tav, &closed_port())));
        hl.join().unwrap();
        ht.join().unwrap();
        assert_eq!(code, 1);
        let v = one_object(&out, "check", CHECK_KEYS);
        assert_masked(&out, &[SECRET, TAVILY, "ghp_super-secret-123"]);
        assert_masked(&err, &[SECRET, TAVILY, "ghp_super-secret-123"]);
        assert!(!out.contains("bad key"), "response body leaked: {out}");
        assert!(
            err.contains(TAVILY_NOTICE) && !out.contains(TAVILY_NOTICE),
            "{err}"
        );
        let live = v["live"].as_array().unwrap();
        assert_eq!(live.len(), 3);
        assert_eq!(keys_of(&live[0]), sorted(&["service", "ok", "detail"]));
        assert_eq!(
            (
                live[0]["service"].as_str(),
                live[0]["ok"].as_bool(),
                live[0]["detail"].as_str()
            ),
            (
                Some("LLM API"),
                Some(false),
                Some("HTTP 401 - key rejected")
            )
        );
        assert_eq!(
            (live[2]["service"].as_str(), live[2]["detail"].as_str()),
            (
                Some("GitHub"),
                Some("cannot reach the service (timeout or connection error)")
            )
        );
        assert_eq!(v["problems"], 3);
        // Text mode for the same inputs is unchanged.
        let text = render(&build_report(
            &look(&env(&a)),
            &look(&env(&a)),
            Dotenv::Loaded,
            &no_config(),
        ));
        assert!(
            text.starts_with("skillgen check (secret values are never printed)")
                && !text.contains('{'),
            "{text}"
        );
    }

    #[test]
    fn without_live_no_connection_is_attempted() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let a = env(&[
            ("LLM_API_KEY", SECRET),
            ("TAVILY_API_KEY", TAVILY),
            ("GITHUB_TOKEN", "ghp_x"),
            ("LLM_API_BASE_URL", &url),
        ]);
        let mut out = Vec::new();
        let code = run(
            &look(&a),
            &look(&a),
            Dotenv::Loaded,
            &no_config(),
            None,
            &mut out,
        );
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, 0, "{text}");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(
            !text.contains("LLM API:") && !text.contains(TAVILY_NOTICE),
            "{text}"
        );
        assert!(
            text.contains("--live"),
            "should hint how to run live checks:\n{text}"
        );
        assert_masked(&text, &[SECRET, TAVILY]);
    }
}
