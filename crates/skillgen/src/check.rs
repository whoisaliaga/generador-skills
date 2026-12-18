//! `skillgen check [--live]`: diagnose secrets and settings without ever printing a secret value.
//!
//! Nothing in this module stores a secret value in a struct, so `Debug` output is safe too.
//! Live checks read the key from the lookup only to build the `Authorization` header.
use crate::cli::{parse_create, parse_suggest, parse_update, CreateArgs};
use crate::stale_cmd::{parse_stale, StaleArgs};
use crate::userconfig::{choose_toml, TomlChoice};
use crate::{default_out_dir, DefaultFrom, FileConfig};
use skillgen_llm::{CommandRunner, Provider, RealRunner};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const KEYS: [&str; 3] = ["LLM_API_KEY", "TAVILY_API_KEY", "GITHUB_TOKEN"];
pub const DEFAULT_TAVILY_URL: &str = "https://api.tavily.com";
pub const DEFAULT_GITHUB_URL: &str = "https://api.github.com";
pub const LIVE_TIMEOUT: Duration = Duration::from_secs(8);
pub const USAGE: &str = "usage:\n  skillgen                 start the interactive TUI\n  skillgen check           diagnose secrets and settings (never prints secret values)\n  skillgen check --live    also ask each service whether it accepts the key (spends 1 Tavily credit)\n  skillgen lint <path>     lint a SKILL.md or skill folder (exit 0 ok/warnings, 1 errors, 2 usage/unreadable)\n  skillgen create --name <n> --purpose <text> [--stack <s>] [--level <l>] [--language <lang>]\n                  [--out <dir>] [--overwrite] [--dry-run]\n                           generate a skill without the TUI; never writes when lint finds errors\n                           (exit 0 written/dry run ok, 1 runtime failure, 2 usage/validation)\n  skillgen create --idea <text> [--guided] [--stack <s>] [--level <l>] [--language <lang>]\n                  [--out <dir>] [--overwrite] [--dry-run]\n                           the AI proposes the whole skill from a rough idea (--guided interviews\n                           you first, needs an interactive terminal; exit 130 cancelled); --idea\n                           conflicts with --name and --purpose\n                           (exit 0 ok, 1 runtime failure, 2 usage/validation/not a terminal)\n  skillgen stale [--force] [--notify] [--fail-on-outdated] [--interval-hours N]\n                 [--schedule-help]\n                           check installed skills for outdated versions using the cached claims;\n                           exit 0 ok, 1 runtime failure, 2 usage, 3 outdated with\n                           --fail-on-outdated; --schedule-help prints cron/systemd/launchd\n                           snippets and exits 0 without reading config\n  skillgen update <path> [--yes]\n                           check a SKILL.md or skill folder against the registries and show the diff;\n                           writes only with --yes (exit 0 ok, 1 runtime failure, 2 usage/unreadable)\n  skillgen suggest <path>  report up to 5 topics the market covers and the skill does not, each with a\n                           search-result URL (needs TAVILY_API_KEY); never edits the skill\n                           (exit 0 ok, 1 runtime failure, 2 usage/unreadable)\n  skillgen serve [--port N] [--no-open]\n                           start the local web interface on 127.0.0.1 only (default port 4747,\n                           random free port when busy); prints the link that carries the session\n                           token (exit 0 ok, 1 startup failure, 2 usage)\n  skillgen init [--force]\n                           create the user config directory with a commented config.toml and a\n                           private credentials file; existing files are kept unless --force\n                           (exit 0 ok, 1 I/O failure or no config dir, 2 usage)\n  skillgen setup           guided wizard: explains why each tool and key is used, asks for the\n                           values with hidden input, validates and saves them, then offers to\n                           verify them (needs an interactive terminal; exit 0 ok, 1 runtime\n                           failure, 2 no interactive terminal or usage, 130 cancelled)\n  skillgen --version | -V  print the version and exit 0 (no config file is read)
  skillgen --help | -h     print this usage on stdout and exit 0 (also: skillgen help)
  --json                   with create, stale, update, suggest, lint, check or init (before or after its\n                           arguments): print exactly one JSON object (schema skillgen/1) on\n                           stdout, human text on stderr; exit codes do not change";
pub const TAVILY_NOTICE: &str =
    "Note: the Tavily live check runs one real search and spends 1 Tavily credit.";

/// What the binary should do for the given arguments (program name excluded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Tui,
    Version,
    Help,
    Check { live: bool },
    Lint { path: String },
    Create(CreateArgs),
    Stale(StaleArgs),
    Update { path: String, yes: bool },
    Suggest { path: String },
    Init { force: bool },
    Setup,
    Serve { port: u16, no_open: bool },
}

/// `skillgen <version>`, the line `--version`/`-V` prints.
pub fn version_line() -> String {
    format!("skillgen {}", env!("CARGO_PKG_VERSION"))
}

/// The usage text `--help`/`-h`/`help` prints on stdout.
pub fn help_text() -> &'static str {
    USAGE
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
        // Handled before any config or dotenv file is loaded, so a broken file cannot stop them.
        ["--version"] | ["-V"] => Ok(Cmd::Version),
        ["--help"] | ["-h"] | ["help"] => Ok(Cmd::Help),
        ["check"] => Ok(Cmd::Check { live: false }),
        ["check", "--live"] => Ok(Cmd::Check { live: true }),
        ["lint", path] => Ok(Cmd::Lint {
            path: path.to_string(),
        }),
        ["create", rest @ ..] => parse_create(rest).map(Cmd::Create).ok_or(USAGE),
        ["stale", rest @ ..] => parse_stale(rest).map(Cmd::Stale).ok_or(USAGE),
        ["update", rest @ ..] => parse_update(rest)
            .map(|(path, yes)| Cmd::Update { path, yes })
            .ok_or(USAGE),
        ["suggest", rest @ ..] => parse_suggest(rest)
            .map(|path| Cmd::Suggest { path })
            .ok_or(USAGE),
        ["init"] => Ok(Cmd::Init { force: false }),
        ["init", "--force"] => Ok(Cmd::Init { force: true }),
        ["setup"] => Ok(Cmd::Setup),
        ["serve"] => Ok(Cmd::Serve {
            port: crate::web::DEFAULT_PORT,
            no_open: false,
        }),
        ["serve", rest @ ..] => parse_serve(rest).ok_or(USAGE),
        _ => Err(USAGE),
    }
}

/// `serve` flags: `--port N` and `--no-open`, in any order, each at most once.
pub fn parse_serve(rest: &[&str]) -> Option<Cmd> {
    let (mut port, mut no_open) = (None, false);
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        match *flag {
            "--no-open" if !no_open => no_open = true,
            "--port" => {
                if port.is_some() {
                    return None;
                }
                let value = it.next()?;
                port = Some(value.parse::<u16>().ok()?);
            }
            _ => return None,
        }
    }
    Some(Cmd::Serve {
        port: port.unwrap_or(crate::web::DEFAULT_PORT),
        no_open,
    })
}

/// [`parse_args`] plus a `--json` flag accepted anywhere after (or right before) a
/// non-interactive subcommand. `Ok((cmd, json))`; `Err` carries the usage text.
pub fn parse_invocation(args: &[String]) -> Result<(Cmd, bool), &'static str> {
    match args.iter().filter(|a| *a == "--json").count() {
        0 => parse_args(args).map(|cmd| (cmd, false)),
        1 => {
            let rest: Vec<String> = args.iter().filter(|a| *a != "--json").cloned().collect();
            match parse_args(&rest)? {
                // Neither has a JSON form: a usage error, so nothing is printed on stdout.
                Cmd::Tui | Cmd::Version | Cmd::Help | Cmd::Setup | Cmd::Serve { .. } => Err(USAGE),
                Cmd::Create(a) if a.guided => Err(USAGE),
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
    Credentials,
    Unset,
}

impl Origin {
    /// Text label used by the report (`set, from ...`).
    pub fn label(self) -> &'static str {
        match self {
            Origin::Shell => "shell",
            Origin::DotenvFile => "dotenv file",
            Origin::Credentials => "user credentials file",
            Origin::Unset => "unset",
        }
    }

    /// `--json` value of `secrets[].origin`.
    pub fn json(self) -> &'static str {
        match self {
            Origin::Shell => "shell",
            Origin::DotenvFile => "dotenv",
            Origin::Credentials => "credentials",
            Origin::Unset => "none",
        }
    }
}

/// The environment at the three lookup stages: the shell, after the current-directory dotenv file
/// was loaded, and after the user credentials file was loaded too.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub shell: &'a dyn Fn(&str) -> Option<String>,
    pub dotenv: &'a dyn Fn(&str) -> Option<String>,
    pub all: &'a dyn Fn(&str) -> Option<String>,
}

impl<'a> Env<'a> {
    /// Two-stage helper (no user credentials file): keys that only `after` has count as the
    /// current-directory dotenv file.
    pub fn two(
        before: &'a dyn Fn(&str) -> Option<String>,
        after: &'a dyn Fn(&str) -> Option<String>,
    ) -> Self {
        Self {
            shell: before,
            dotenv: after,
            all: after,
        }
    }
}

/// Which stage supplied a variable: shell > current-directory dotenv file > user credentials.
/// A blank value that only the user credentials file supplies means "not filled in yet", so it
/// counts as unset (the `init` template leaves `LLM_API_KEY=` empty).
pub fn origin_env(name: &str, env: &Env) -> Origin {
    match ((env.shell)(name), (env.all)(name)) {
        (_, None) => Origin::Unset,
        (Some(_), Some(_)) => Origin::Shell,
        (None, Some(_)) if (env.dotenv)(name).is_some() => Origin::DotenvFile,
        (None, Some(v)) if v.trim().is_empty() => Origin::Unset,
        (None, Some(_)) => Origin::Credentials,
    }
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

pub fn key_status(name: &'static str, env: &Env, required: bool) -> KeyStatus {
    let origin = origin_env(name, env);
    // An unset key has no value, whatever a blank line in a file may have left behind.
    let value = if origin == Origin::Unset {
        None
    } else {
        (env.all)(name)
    };
    let prefix = (name == "TAVILY_API_KEY").then_some("tvly-");
    KeyStatus {
        name,
        required,
        origin,
        len: value.as_deref().map_or(0, |v| v.chars().count()),
        prefix_ok: prefix
            .zip(value.as_deref())
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(p, v)| v.trim().trim_matches(['"', '\'']).starts_with(p)),
        problems: value.as_deref().map(format_problems).unwrap_or_default(),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Dotenv {
    #[default]
    NotFound,
    Loaded,
    /// Details are not kept: a parse error can quote the offending line, which may hold a secret.
    Failed,
}

/// State of `<config dir>/credentials`; details are never kept (see [`Dotenv::Failed`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CredentialsState {
    #[default]
    NotFound,
    Loaded,
    Failed,
}

/// What the caller found on disk before building the report. Every path is injectable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    pub dotenv: Dotenv,
    pub credentials: CredentialsState,
    /// Permission bits of the credentials file (Unix only; `None` when missing or not applicable).
    pub credentials_mode: Option<u32>,
    /// Permission bits of the config directory (Unix only; `None` when unknown or not applicable).
    pub config_dir_mode: Option<u32>,
    pub config_dir: Option<PathBuf>,
    /// Current-directory settings file; `None` means `skillgen.toml` in the working directory.
    pub cwd_toml: Option<PathBuf>,
    /// `PATH` used to look for the vendor binaries of the CLI providers (injectable; `None`
    /// means the lookup could not run and the binary state is unknown).
    pub path_env: Option<String>,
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

/// The active AI provider and what `check` could learn about it. Holds no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    /// Configured name, verbatim (so an unknown one can be reported).
    pub name: String,
    /// Where the name came from: `env SKILLGEN_PROVIDER (shell)` / the settings file / `default`.
    pub source: String,
    /// `None` when the name is not one of the known providers.
    pub known: Option<Provider>,
    pub requires_key: bool,
    /// `Some` only for the CLI providers; `None` when `PATH` was not available.
    pub binary_found: Option<bool>,
    /// `None` unless `--live` ran; a CLI provider that does not report a login is `Some(false)`.
    pub logged_in: Option<bool>,
    /// `openai-compatible` without an explicit base URL.
    pub base_url_missing: bool,
}

/// Which provider answers: `SKILLGEN_PROVIDER` (env) > `provider` in the settings file > `llmapi`.
pub fn provider_status(
    file: &FileConfig,
    env: &Env,
    toml_label: &str,
    path_env: Option<&str>,
) -> ProviderStatus {
    let raw = file.lookup("SKILLGEN_PROVIDER", env.all);
    let source = match origin_env("SKILLGEN_PROVIDER", env) {
        Origin::Shell => "env SKILLGEN_PROVIDER (shell)".to_string(),
        Origin::DotenvFile => "env SKILLGEN_PROVIDER (dotenv file)".to_string(),
        Origin::Credentials => "env SKILLGEN_PROVIDER (user credentials file)".to_string(),
        Origin::Unset if file.provider.is_some() => toml_label.to_string(),
        Origin::Unset => "default".to_string(),
    };
    let name = raw
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| Provider::LlmApi.name().to_string());
    let known = Provider::parse(&name).ok();
    let binary_found = match path_env {
        Some(path) => known.filter(|p| p.is_cli()).map(|p| {
            skillgen_llm::find_on_path(p.program().unwrap_or_default(), Some(path)).is_some()
        }),
        // No PATH to search (injected tests, or an OS without it): the state is unknown.
        None => None,
    };
    ProviderStatus {
        name,
        source,
        known,
        requires_key: known.map(Provider::requires_key).unwrap_or(false),
        binary_found,
        logged_in: None,
        base_url_missing: known == Some(Provider::OpenAiCompatible)
            && file.lookup("LLM_API_BASE_URL", env.all).is_none(),
    }
}

/// Effective out_dir, model and base_url with the source that won (env > toml > default).
/// `toml_label` names the file that supplied the values.
pub fn settings(file: &FileConfig, env: &Env, toml_label: &str) -> Vec<Setting> {
    settings_for(Provider::LlmApi, file, env, toml_label)
}

/// [`settings`] with provider-aware defaults: the CLI providers have no model unless one is
/// set, and `openai-compatible` has no base URL unless one is set.
pub fn settings_for(
    provider: Provider,
    file: &FileConfig,
    env: &Env,
    toml_label: &str,
) -> Vec<Setting> {
    let source = |var: &str, in_file: bool| match origin_env(var, env) {
        Origin::Shell => format!("env {var} (shell)"),
        Origin::DotenvFile => format!("env {var} (dotenv file)"),
        Origin::Credentials => format!("env {var} (user credentials file)"),
        Origin::Unset if in_file => toml_label.to_string(),
        Origin::Unset => "default".to_string(),
    };
    let lookup = |var: &str| file.lookup(var, env.all);
    let model_default = if provider.is_cli() {
        "(provider default)"
    } else {
        skillgen_llm::DEFAULT_MODEL
    };
    let base_default = match provider {
        Provider::OpenCodeGo => skillgen_llm::DEFAULT_OPENCODE_BASE_URL,
        Provider::OpenAiCompatible => "",
        _ => skillgen_llm::DEFAULT_BASE_URL,
    };
    let out_source = match source("SKILLGEN_OUT_DIR", file.out_dir.is_some()) {
        s if s != "default" => s,
        _ => out_dir_default_label(default_out_dir(env.all).1).to_string(),
    };
    vec![
        Setting {
            name: "out_dir",
            value: file.out_dir(env.all),
            source: out_source,
        },
        Setting {
            name: "model",
            value: lookup("LLM_API_MODEL").unwrap_or_else(|| model_default.to_string()),
            source: source("LLM_API_MODEL", file.model.is_some()),
        },
        Setting {
            name: "base_url",
            value: lookup("LLM_API_BASE_URL").unwrap_or_else(|| base_default.to_string()),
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
    /// OpenCode Go answered 404 on `/v1/models`: the endpoint is reachable but the key was not
    /// verified. Not a problem.
    ReachableUnverified,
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
    pub credentials: CredentialsState,
    pub credentials_mode: Option<u32>,
    pub config_dir_mode: Option<u32>,
    pub config_dir: Option<PathBuf>,
    pub config: ConfigState,
    pub toml: TomlChoice,
    pub settings: Vec<Setting>,
    pub provider: ProviderStatus,
    pub live: Option<Vec<LiveResult>>,
}

pub fn build_report(env: &Env, files: Files) -> Report {
    let cwd_toml = files
        .cwd_toml
        .clone()
        .unwrap_or_else(|| PathBuf::from("skillgen.toml"));
    let toml = choose_toml(&cwd_toml, files.config_dir.as_deref());
    let (file, config) = match &toml.path {
        Some(p) => load_config(p),
        None => (FileConfig::default(), ConfigState::NotFound),
    };
    let provider = provider_status(&file, env, toml.source.label(), files.path_env.as_deref());
    let mut keys: Vec<KeyStatus> = KEYS
        .iter()
        .map(|k| key_status(k, env, required_key(k, provider.known)))
        .collect();
    // The OpenCode Go key is listed only for that provider (the default report keeps its three).
    if provider.known == Some(Provider::OpenCodeGo) {
        keys.push(key_status("OPENCODE_API_KEY", env, true));
    }
    let settings = settings_for(
        provider.known.unwrap_or(Provider::LlmApi),
        &file,
        env,
        toml.source.label(),
    );
    Report {
        keys,
        dotenv: files.dotenv,
        credentials: files.credentials,
        credentials_mode: files.credentials_mode,
        config_dir_mode: files.config_dir_mode,
        config_dir: files.config_dir,
        config,
        settings,
        provider,
        toml,
        live: None,
    }
}

/// Which of the fixed key names each provider requires. The CLI providers need no API key.
fn required_key(name: &str, provider: Option<Provider>) -> bool {
    match provider {
        Some(Provider::OpenCodeGo) => name == "OPENCODE_API_KEY",
        Some(Provider::ClaudeCli | Provider::CodexCli) => false,
        _ => name == "LLM_API_KEY",
    }
}

/// Problems contributed by the provider itself (unknown name, missing base URL or binary, no login).
pub fn provider_problems(provider: &ProviderStatus) -> usize {
    usize::from(provider.known.is_none())
        + usize::from(provider.base_url_missing)
        + usize::from(provider.binary_found == Some(false))
        + usize::from(provider.logged_in == Some(false))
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
                "OPENCODE_API_KEY" => "OpenCode Go",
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
                        "OPENCODE_API_KEY" => agent
                            .get(&url(&llm_base, "/v1/models"))
                            .set("Authorization", &auth)
                            .set("x-opencode-session", skillgen_llm::opencode_session_id())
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
                        // The OpenCode Go models path is not guaranteed: 404 still means the
                        // endpoint answered, so the key is simply not verified.
                        Err(ureq::Error::Status(404, _)) if k.name == "OPENCODE_API_KEY" => {
                            Live::ReachableUnverified
                        }
                        Err(ureq::Error::Status(code, _)) => Live::Status(code),
                        Err(ureq::Error::Transport(_)) => Live::Unreachable,
                    }
                }
            };
            LiveResult { service, outcome }
        })
        .collect()
}

/// With `--live`, ask a CLI provider's own status command whether it is logged in. Only the
/// exit code is used; no credential file is read.
pub fn run_provider_live(report: &mut Report, runner: &dyn CommandRunner) {
    let Some(provider) = report.provider.known else {
        return;
    };
    if !provider.is_cli() {
        return;
    }
    report.provider.logged_in = if report.provider.binary_found == Some(false) {
        Some(false)
    } else {
        skillgen_llm::login_check(provider, runner).ok()
    };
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
        + usize::from(report.credentials == CredentialsState::Failed)
        + usize::from(
            report
                .credentials_mode
                .is_some_and(crate::userconfig::permissions_too_open),
        )
        + usize::from(
            report
                .config_dir_mode
                .is_some_and(crate::userconfig::dir_permissions_too_open),
        )
        + usize::from(matches!(report.config, ConfigState::Invalid(_)))
        + provider_problems(&report.provider)
        + live
}

/// One line for the user credentials file, without its contents (which may be sensitive).
fn credentials_line(report: &Report) -> String {
    match (&report.config_dir, report.credentials) {
        (None, _) => "not used (no config dir)".to_string(),
        (Some(dir), state) => {
            let path = crate::userconfig::credentials_path(dir);
            match state {
                CredentialsState::NotFound => format!(
                    "not found at {} (optional; `skillgen init` creates it)",
                    path.display()
                ),
                CredentialsState::Loaded => format!("loaded from {}", path.display()),
                CredentialsState::Failed => format!(
                    "PROBLEM: {} could not be loaded (malformed line or unreadable; details hidden because the line may be sensitive)",
                    path.display()
                ),
            }
        }
    }
}

/// Role label of one key, provider-aware (the CLI providers need no API key at all).
fn key_role(name: &str, provider: Option<Provider>) -> &'static str {
    match name {
        "LLM_API_KEY" => match provider {
            Some(Provider::ClaudeCli | Provider::CodexCli) => {
                "not needed: this provider uses your own vendor login"
            }
            Some(Provider::OpenCodeGo) => "not needed: opencode-go uses OPENCODE_API_KEY",
            _ => "required",
        },
        "OPENCODE_API_KEY" => "required for opencode-go (never printed)",
        "TAVILY_API_KEY" => {
            "optional; web search fallback in update mode for claims the registries cannot verify"
        }
        _ => "optional; only raises the GitHub API rate limit",
    }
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
        let role = key_role(k.name, report.provider.known);
        let _ = writeln!(o, "{} ({role})", k.name);
        match k.origin {
            Origin::Unset if k.required => {
                let _ = writeln!(o, "  status: unset\n  PROBLEM: {REQUIRED_UNSET}");
            }
            Origin::Unset => {
                let _ = writeln!(o, "  status: unset\n  info: not set (optional)");
            }
            origin => {
                let unit = if k.len == 1 {
                    "character"
                } else {
                    "characters"
                };
                let _ = writeln!(
                    o,
                    "  status: set, from {}\n  length: {} {unit}",
                    origin.label(),
                    k.len
                );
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
    let _ = writeln!(
        o,
        "provider: {} (source: {})",
        report.provider.name, report.provider.source
    );
    match report.provider.known {
        Some(p) if p.is_cli() => {
            let program = p.program().unwrap_or_default();
            match report.provider.binary_found {
                Some(true) => {
                    let _ = writeln!(o, "  binary: `{program}` found on PATH");
                }
                Some(false) => {
                    let _ = writeln!(
                        o,
                        "  PROBLEM: `{program}` was not found on PATH; fix: {}",
                        p.install_hint().unwrap_or("install it")
                    );
                }
                None => {
                    let _ = writeln!(o, "  binary: not checked (PATH unavailable)");
                }
            }
            let fix = match p {
                Provider::ClaudeCli => "claude auth login",
                _ => "codex login",
            };
            match report.provider.logged_in {
                Some(true) => {
                    let _ = writeln!(o, "  login: logged in (`{program}` reports a session)");
                }
                Some(false) => {
                    let _ = writeln!(o, "  login: PROBLEM: not logged in; fix: run `{fix}`");
                }
                None => {
                    let _ = writeln!(
                        o,
                        "  login: not checked (rerun with `skillgen check --live`)"
                    );
                }
            }
            // Vendor terms are shown every time the provider is active, not only with --live.
            let notice = match p {
                Provider::CodexCli => "codex-cli uses your own ChatGPT login through the codex CLI. OpenAI's terms restrict how ChatGPT plans may be used by third-party tools; you are responsible for using it within them.",
                _ => "claude-cli runs your own installed Claude Code with your own login; skillgen never reads or stores your credentials.",
            };
            let _ = writeln!(o, "  notice: {notice}");
        }
        Some(Provider::OpenAiCompatible) if report.provider.base_url_missing => {
            let _ = writeln!(
                o,
                "  PROBLEM: LLM_API_BASE_URL is not set; the openai-compatible provider needs a base URL (set LLM_API_BASE_URL or base_url in skillgen.toml)"
            );
        }
        Some(_) => {}
        None => {
            let _ = writeln!(
                o,
                "  PROBLEM: unknown provider \"{}\"; valid providers: {}; fix: set SKILLGEN_PROVIDER to one of them",
                report.provider.name,
                skillgen_llm::PROVIDER_NAMES.join(", ")
            );
        }
    }
    let _ = writeln!(
        o,
        "config dir: {}",
        match &report.config_dir {
            Some(d) => d.display().to_string(),
            None => "none (set SKILLGEN_CONFIG_DIR, or HOME/APPDATA; `skillgen init` needs one)"
                .to_string(),
        }
    );
    if let (Some(dir), Some(mode)) = (&report.config_dir, report.config_dir_mode) {
        if crate::userconfig::dir_permissions_too_open(mode) {
            let _ = writeln!(
                o,
                "  PROBLEM: {}",
                crate::userconfig::config_dir_writable_problem(dir)
            );
        }
    }
    let _ = writeln!(o, "credentials file: {}", credentials_line(report));
    if let (Some(dir), Some(mode)) = (&report.config_dir, report.credentials_mode) {
        if crate::userconfig::permissions_too_open(mode) {
            let _ = writeln!(
                o,
                "  PROBLEM: {}",
                crate::userconfig::credentials_readable_problem(dir)
            );
        }
    }
    let _ = writeln!(o, "dotenv file: {}", match report.dotenv {
        Dotenv::NotFound => "not found in the current directory",
        Dotenv::Loaded => "loaded from the current directory",
        Dotenv::Failed => "PROBLEM: dotenv file could not be loaded (malformed line or unreadable; details hidden because they may contain secrets)",
    });
    let label = report.toml.source.label();
    let _ = match &report.config {
        ConfigState::NotFound => {
            writeln!(
                o,
                "skillgen.toml: not found and user config.toml: not found (using env and defaults)"
            )
        }
        ConfigState::Parsed => match &report.toml.path {
            Some(p) => writeln!(o, "{label}: found and parsed ({})", p.display()),
            None => writeln!(o, "{label}: found and parsed"),
        },
        ConfigState::Invalid(e) => writeln!(o, "{label}: PROBLEM: {e} (ignored below)"),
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
pub fn run(env: &Env, files: Files, live: Option<&Endpoints>, out: &mut dyn std::io::Write) -> i32 {
    let report = build_with_live(env, files, live, out);
    let _ = writeln!(out, "{}", render(&report));
    exit_code(&report)
}

/// The report, with live results when `live` is given (the Tavily credit notice first, on `notice`).
fn build_with_live(
    env: &Env,
    files: Files,
    live: Option<&Endpoints>,
    notice: &mut dyn std::io::Write,
) -> Report {
    let mut report = build_report(env, files);
    if let Some(endpoints) = live {
        run_provider_live(&mut report, &RealRunner);
        if tavily_will_run(&report) {
            let _ = writeln!(notice, "{TAVILY_NOTICE}\n");
            let _ = notice.flush();
        }
        report.live = Some(run_live(&report, env.all, endpoints));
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
        Live::ReachableUnverified => "HTTP 404 - reachable; key not verified".to_string(),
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
pub struct ProviderJson {
    pub name: String,
    pub source: String,
    pub requires_key: bool,
    pub binary_found: Option<bool>,
    pub logged_in: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
pub struct SettingsJson {
    pub dotenv_loaded: bool,
    pub toml_status: String,
    /// User config directory, `null` when it cannot be resolved.
    pub config_dir: Option<String>,
    /// Permission bits of the config directory, `null` when unknown or not applicable.
    pub config_dir_mode: Option<u32>,
    /// Which settings file won: `cwd` (`./skillgen.toml`), `user` (config dir) or `none`.
    pub toml_source: String,
    pub provider: ProviderJson,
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
                origin: k.origin.json(),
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
        config_dir: report.config_dir.as_ref().map(|d| d.display().to_string()),
        config_dir_mode: report.config_dir_mode,
        toml_source: report.toml.source.json().to_string(),
        toml_status: match &report.config {
            ConfigState::NotFound => "not_found".into(),
            ConfigState::Parsed => "parsed".into(),
            ConfigState::Invalid(e) => format!("invalid: {e}"),
        },
        provider: ProviderJson {
            name: report.provider.name.clone(),
            source: report.provider.source.clone(),
            requires_key: report.provider.requires_key,
            binary_found: report.provider.binary_found,
            logged_in: report.provider.logged_in,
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
    env: &Env,
    files: Files,
    live: Option<&Endpoints>,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let report = build_with_live(env, files, live, err);
    crate::json::emit(out, "check", &to_json(&report));
    exit_code(&report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::userconfig::TomlSource;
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

    fn report_for(before: &[(&str, &str)], after: &[(&str, &str)]) -> Report {
        let (b, a) = (env(before), env(after));
        let (shell, all) = (look(&b), look(&a));
        let env = Env::two(&shell, &all);
        build_report(
            &env,
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
        )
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
    fn args_select_version_and_help() {
        for a in [&["--version"][..], &["-V"]] {
            assert_eq!(parse_args(&args(a)), Ok(Cmd::Version), "{a:?}");
        }
        for a in [&["--help"][..], &["-h"], &["help"]] {
            assert_eq!(parse_args(&args(a)), Ok(Cmd::Help), "{a:?}");
        }
        // Unknown or extra flags stay usage errors.
        for bad in [
            &["-v"][..],
            &["-H"],
            &["version"],
            &["--version", "x"],
            &["help", "x"],
            &["--help", "--json"],
        ] {
            assert_eq!(parse_args(&args(bad)), Err(USAGE), "{bad:?}");
        }
        // `--json` has no JSON form for them: usage error, nothing on stdout.
        for bad in [&["--version", "--json"][..], &["--json", "--help"]] {
            assert_eq!(sargs(bad), Err(USAGE), "{bad:?}");
        }
        // Both are documented in the usage text.
        for needle in ["--version", "--help", "-h", "-V"] {
            assert!(USAGE.contains(needle), "usage lacks {needle}");
        }
    }

    #[test]
    fn version_line_names_the_package_and_its_version() {
        let v = version_line();
        assert_eq!(v, format!("skillgen {}", env!("CARGO_PKG_VERSION")));
        assert!(!v.contains('\n'), "one line: {v}");
        assert!(help_text().starts_with("usage:"));
    }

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
        let r = build_report(
            &Env::two(&look(&b), &look(&a)),
            Files {
                dotenv: Dotenv::Failed,
                ..Default::default()
            },
        );
        assert_eq!(exit_code(&r), 1);
        assert!(
            render(&r).contains("PROBLEM: dotenv file could not be loaded"),
            "{}",
            render(&r)
        );
        let r = build_report(
            &Env::two(&look(&b), &look(&a)),
            Files {
                dotenv: Dotenv::NotFound,
                ..Default::default()
            },
        );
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
        let s = settings(
            &file,
            &Env::two(&look(&before), &look(&after)),
            "skillgen.toml",
        );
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
        let s = settings(
            &file,
            &Env::two(&look(&none), &look(&none)),
            "skillgen.toml",
        );
        assert_eq!(
            (s[0].value.as_str(), s[0].source.as_str()),
            ("/toml/out", "skillgen.toml")
        );
        assert_eq!(
            (s[1].value.as_str(), s[1].source.as_str()),
            ("toml-model", "skillgen.toml")
        );
        let s = settings(
            &FileConfig::default(),
            &Env::two(&look(&none), &look(&none)),
            "skillgen.toml",
        );
        assert_eq!(
            (s[0].value.as_str(), s[1].value.as_str()),
            ("./skills", "gpt-4o")
        );
        assert_eq!(s[0].source, "default (HOME and USERPROFILE unset)");
        assert!(s[1..].iter().all(|x| x.source == "default"));
        let home = env(&[("HOME", "/h")]);
        let s = settings(
            &FileConfig::default(),
            &Env::two(&look(&home), &look(&home)),
            "skillgen.toml",
        );
        assert_eq!(
            s[0].value,
            Path::new("/h").join(".agents/skills").display().to_string()
        );
        assert_eq!(s[0].source, "default (HOME/.agents/skills)");
        let profile = env(&[("USERPROFILE", "/u")]);
        let s = settings(
            &FileConfig::default(),
            &Env::two(&look(&profile), &look(&profile)),
            "skillgen.toml",
        );
        assert_eq!(s[0].source, "default (USERPROFILE/.agents/skills)");
        // An existing skillgen.toml out_dir keeps winning over the new default.
        let s = settings(
            &file,
            &Env::two(&look(&home), &look(&home)),
            "skillgen.toml",
        );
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
        let r = build_report(
            &Env::two(&look(&a), &look(&a)),
            Files {
                dotenv: Dotenv::NotFound,
                cwd_toml: Some(p.clone()),
                ..Default::default()
            },
        );
        assert_eq!(exit_code(&r), 1);
        let text = render(&r);
        assert!(
            text.contains("skillgen.toml: PROBLEM: invalid skillgen.toml"),
            "{text}"
        );
        std::fs::write(&p, "base_url = \"http://toml\"\n").unwrap();
        let text = render(&build_report(
            &Env::two(&look(&a), &look(&a)),
            Files {
                dotenv: Dotenv::NotFound,
                cwd_toml: Some(p.clone()),
                ..Default::default()
            },
        ));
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
            &Env::two(&look(&a), &look(&a)),
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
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
            let r = build_report(
                &Env::two(&look(&a), &look(&a)),
                Files {
                    dotenv: Dotenv::Loaded,
                    ..Default::default()
                },
            );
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
            &Env::two(&look(&a), &look(&a)),
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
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
            &Env::two(&look(&b), &look(&a)),
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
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
                "config_dir",
                "config_dir_mode",
                "toml_source",
                "provider",
                "out_dir",
                "model",
                "base_url"
            ])
        );
        assert_eq!(
            (st["dotenv_loaded"].as_bool(), st["toml_status"].as_str()),
            (Some(true), Some("not_found"))
        );
        assert_eq!(st["toml_source"], "none");
        assert_eq!(st["config_dir"], Value::Null);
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
            &Env::two(&look(&env(&a)), &look(&env(&a))),
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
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
            &Env::two(&look(&a), &look(&a)),
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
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

    // ---- user-level config (S14) ----

    #[test]
    fn args_select_init_with_optional_force() {
        assert_eq!(parse_args(&args(&["init"])), Ok(Cmd::Init { force: false }));
        assert_eq!(
            parse_args(&args(&["init", "--force"])),
            Ok(Cmd::Init { force: true })
        );
        for bad in [
            &["init", "--force", "--force"][..],
            &["init", "x"],
            &["init", "--forc"],
            &["--force"],
        ] {
            assert_eq!(parse_args(&args(bad)), Err(USAGE), "{bad:?}");
        }
        for needle in ["skillgen init", "--force"] {
            assert!(USAGE.contains(needle), "usage lacks {needle}");
        }
        assert_eq!(
            sargs(&["init", "--json"]),
            Ok((Cmd::Init { force: false }, true))
        );
        assert_eq!(
            sargs(&["--json", "init", "--force"]),
            Ok((Cmd::Init { force: true }, true))
        );
        assert_eq!(
            sargs(&["init", "--force", "--json"]),
            Ok((Cmd::Init { force: true }, true))
        );
        // The other subcommands keep parsing as before.
        assert_eq!(
            parse_args(&args(&["check"])),
            Ok(Cmd::Check { live: false })
        );
    }

    #[test]
    fn credentials_file_is_reported_as_its_own_origin() {
        let shell = env(&[("LLM_API_KEY", SECRET)]);
        let dotenv = env(&[
            ("LLM_API_KEY", SECRET),
            ("GITHUB_TOKEN", "ghp_super-secret-123"),
        ]);
        let all = env(&[
            ("LLM_API_KEY", SECRET),
            ("GITHUB_TOKEN", "ghp_super-secret-123"),
            ("TAVILY_API_KEY", TAVILY),
        ]);
        let (sh, dot, al) = (look(&shell), look(&dotenv), look(&all));
        let env = Env {
            shell: &sh,
            dotenv: &dot,
            all: &al,
        };
        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::Loaded,
                credentials: CredentialsState::Loaded,
                ..Default::default()
            },
        );
        assert_eq!(r.keys[0].origin, Origin::Shell);
        assert_eq!(r.keys[2].origin, Origin::DotenvFile);
        assert_eq!(r.keys[1].origin, Origin::Credentials);
        let text = render(&r);
        assert!(text.contains("status: set, from shell"), "{text}");
        assert!(text.contains("status: set, from dotenv file"), "{text}");
        assert!(
            text.contains("status: set, from user credentials file"),
            "{text}"
        );
        assert_masked(&text, &[SECRET, TAVILY, "ghp_super-secret-123"]);
        assert_masked(&format!("{r:?}"), &[SECRET, TAVILY]);

        let v = serde_json::to_value(to_json(&r)).unwrap();
        assert_eq!(v["secrets"][0]["origin"], "shell");
        assert_eq!(v["secrets"][2]["origin"], "dotenv");
        assert_eq!(v["secrets"][1]["origin"], "credentials");
        assert_eq!(v["secrets"][1]["status"], "set");
        assert_eq!(v["secrets"][1]["length"], TAVILY.chars().count());
        assert_eq!(v["secrets"][2]["status"], "set");
        assert_masked(&v.to_string(), &[SECRET, TAVILY]);
    }

    #[test]
    fn check_reports_the_config_dir_and_which_toml_was_used() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(
            crate::userconfig::config_path(&cfg),
            "model = \"user-model\"\n",
        )
        .unwrap();
        let a = env(&[("LLM_API_KEY", SECRET)]);
        let (sh, al) = (look(&a), look(&a));
        let env = Env::two(&sh, &al);

        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                credentials: CredentialsState::Loaded,
                config_dir: Some(cfg.clone()),
                ..Default::default()
            },
        );
        assert_eq!(r.toml.source, TomlSource::User);
        let text = render(&r);
        assert!(
            text.contains(&format!("config dir: {}", cfg.display())),
            "{text}"
        );
        assert!(
            text.contains("user config.toml: found and parsed"),
            "{text}"
        );
        assert!(
            text.contains("model: user-model (source: user config.toml)"),
            "{text}"
        );
        let v = serde_json::to_value(to_json(&r)).unwrap();
        assert_eq!(v["settings"]["config_dir"], cfg.display().to_string());
        assert_eq!(v["settings"]["toml_source"], "user");

        // A skillgen.toml in the working directory wins as a whole file.
        let cwd = d.path().join("skillgen.toml");
        std::fs::write(&cwd, "out_dir = \"/cwd/out\"\n").unwrap();
        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                config_dir: Some(cfg.clone()),
                cwd_toml: Some(cwd),
                ..Default::default()
            },
        );
        assert_eq!(r.toml.source, TomlSource::Cwd);
        assert!(
            render(&r).contains("skillgen.toml: found and parsed"),
            "{}",
            render(&r)
        );
        let v = serde_json::to_value(to_json(&r)).unwrap();
        assert_eq!(v["settings"]["toml_source"], "cwd");
        assert_eq!(v["settings"]["out_dir"]["value"], "/cwd/out");
        assert_eq!(v["settings"]["out_dir"]["source"], "skillgen.toml");
        assert_eq!(
            v["settings"]["model"]["value"], "gpt-4o",
            "the user file is not merged"
        );

        // Neither file exists: defaults.
        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                config_dir: Some(d.path().join("empty")),
                ..Default::default()
            },
        );
        assert_eq!(r.toml.source, TomlSource::None);
        assert!(
            render(&r).contains("skillgen.toml: not found and user config.toml: not found"),
            "{}",
            render(&r)
        );
        let v = serde_json::to_value(to_json(&r)).unwrap();
        assert_eq!(v["settings"]["toml_source"], "none");
        assert_eq!(
            v["settings"]["config_dir"],
            d.path().join("empty").display().to_string()
        );

        // No resolvable config directory at all.
        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                ..Default::default()
            },
        );
        assert!(render(&r).contains("config dir: none"), "{}", render(&r));
        assert_eq!(
            serde_json::to_value(to_json(&r)).unwrap()["settings"]["config_dir"],
            Value::Null
        );
    }

    #[test]
    fn open_credentials_file_is_a_problem_with_the_chmod_fix() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        let creds = crate::userconfig::credentials_path(&cfg);
        std::fs::write(&creds, "LLM_API_KEY=not-a-real-key\n").unwrap();
        let a = env(&[("LLM_API_KEY", SECRET)]);
        let (sh, al) = (look(&a), look(&a));
        let env = Env::two(&sh, &al);
        let open = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                credentials: CredentialsState::Loaded,
                credentials_mode: Some(0o644),
                config_dir: Some(cfg.clone()),
                ..Default::default()
            },
        );
        assert_eq!(exit_code(&open), 1);
        let text = render(&open);
        assert!(
            text.contains(&format!("chmod 600 {}", creds.display())),
            "{text}"
        );
        assert!(text.contains("PROBLEM"), "{text}");
        assert_masked(&text, &[SECRET]);
        assert_eq!(serde_json::to_value(to_json(&open)).unwrap()["problems"], 1);

        let private = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                credentials: CredentialsState::Loaded,
                credentials_mode: Some(0o600),
                config_dir: Some(cfg),
                ..Default::default()
            },
        );
        assert_eq!(exit_code(&private), 0);
        assert!(!render(&private).contains("chmod 600"));
    }

    #[test]
    fn a_config_dir_writable_by_group_or_others_is_a_problem() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        let a = env(&[("LLM_API_KEY", SECRET)]);
        let (sh, al) = (look(&a), look(&a));
        let env = Env::two(&sh, &al);
        let report = |mode: u32| {
            build_report(
                &env,
                Files {
                    credentials_mode: Some(0o600),
                    config_dir_mode: Some(mode),
                    config_dir: Some(cfg.clone()),
                    ..Default::default()
                },
            )
        };

        let open = report(0o777);
        assert_eq!(exit_code(&open), 1);
        let text = render(&open);
        assert!(
            text.contains(&format!("chmod 700 {}", cfg.display())),
            "{text}"
        );
        assert!(text.contains("PROBLEM"), "{text}");
        assert_masked(&text, &[SECRET]);
        let v = serde_json::to_value(to_json(&open)).unwrap();
        assert_eq!(v["problems"], 1, "{v}");
        assert_eq!(v["settings"]["config_dir_mode"], 0o777);

        // Group/other READ access alone is not a problem for the directory.
        for mode in [0o700, 0o750, 0o755] {
            let safe = report(mode);
            assert_eq!(exit_code(&safe), 0);
            assert!(!render(&safe).contains("chmod 700"), "{mode:o}");
            assert_eq!(
                serde_json::to_value(to_json(&safe)).unwrap()["settings"]["config_dir_mode"],
                mode
            );
        }

        // A directory whose mode cannot be read (non-Unix or missing) adds no problem.
        let unknown = build_report(
            &env,
            Files {
                credentials_mode: Some(0o600),
                config_dir_mode: None,
                config_dir: Some(cfg),
                ..Default::default()
            },
        );
        assert_eq!(exit_code(&unknown), 0);
        assert_eq!(
            serde_json::to_value(to_json(&unknown)).unwrap()["settings"]["config_dir_mode"],
            Value::Null
        );
    }

    #[test]
    fn blank_values_in_the_user_credentials_file_count_as_unset() {
        let empty = env(&[]);
        let creds = env(&[("LLM_API_KEY", "")]);
        let (shell, dotenv, all) = (look(&empty), look(&empty), look(&creds));
        let env = Env {
            shell: &shell,
            dotenv: &dotenv,
            all: &all,
        };
        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                credentials: CredentialsState::Loaded,
                ..Default::default()
            },
        );
        assert_eq!(r.keys[0].origin, Origin::Unset);
        assert_eq!((r.keys[0].len, r.keys[0].problems.len()), (0, 0));
        assert_eq!((exit_code(&r), problem_count(&r)), (1, 1));
        let text = render(&r);
        assert!(
            text.contains("status: unset") && text.contains("required but not set"),
            "{text}"
        );
        assert!(!text.contains("empty or only whitespace"), "{text}");

        // A blank value from the shell or the dotenv file keeps its old format problem.
        let (s, a) = (look(&creds), look(&creds));
        let r = build_report(&Env::two(&s, &a), Files::default());
        assert_eq!(r.keys[0].origin, Origin::Shell);
        assert_eq!(r.keys[0].problems, vec![Problem::Empty]);
        let (s2, a2) = (look(&empty), look(&creds));
        let r = build_report(&Env::two(&s2, &a2), Files::default());
        assert_eq!(r.keys[0].origin, Origin::DotenvFile);
        assert_eq!(r.keys[0].problems, vec![Problem::Empty]);
    }

    #[test]
    fn malformed_credentials_file_is_a_problem_without_details() {
        let a = env(&[("LLM_API_KEY", SECRET)]);
        let (sh, al) = (look(&a), look(&a));
        let env = Env::two(&sh, &al);
        let r = build_report(
            &env,
            Files {
                dotenv: Dotenv::NotFound,
                credentials: CredentialsState::Failed,
                config_dir: Some(PathBuf::from("/cfg")),
                ..Default::default()
            },
        );
        assert_eq!(exit_code(&r), 1);
        let text = render(&r);
        assert!(text.contains("credentials file: PROBLEM"), "{text}");
        assert!(text.contains("details hidden"), "{text}");
        assert_masked(&text, &[SECRET]);
    }
}

/// Provider selection (S20): names, precedence, provider-aware keys and the CLI notices.
#[cfg(test)]
mod provider_tests {
    use super::*;
    use skillgen_llm::{CommandOutput, CommandSpec, LlmError};
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const KEY: &str = "sk-super-secret-123";
    const OC_KEY: &str = "oc_sk_super-secret-123";
    const CODEX_NOTICE: &str = "codex-cli uses your own ChatGPT login through the codex CLI. OpenAI's terms restrict how ChatGPT plans may be used by third-party tools; you are responsible for using it within them.";

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn look(m: &HashMap<String, String>) -> impl Fn(&str) -> Option<String> + '_ {
        move |k| m.get(k).cloned()
    }

    fn report(before: &[(&str, &str)], after: &[(&str, &str)], files: Files) -> Report {
        let (b, a) = (env(before), env(after));
        let (shell, all) = (look(&b), look(&a));
        build_report(&Env::two(&shell, &all), files)
    }

    fn report_env(after: &[(&str, &str)]) -> Report {
        report(
            after,
            after,
            Files {
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
        )
    }

    fn provider_report(name: &str) -> Report {
        report_env(&[("SKILLGEN_PROVIDER", name)])
    }

    fn assert_masked(text: &str) {
        for s in [KEY, OC_KEY, "super-secret"] {
            assert!(!text.contains(s), "secret leaked in:\n{text}");
        }
    }

    /// A temp dir with an executable fake vendor binary.
    fn bin_dir(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            let p = dir.path().join(name);
            std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        dir
    }

    #[test]
    fn default_provider_is_llmapi_and_is_reported_with_its_source() {
        let r = report_env(&[]);
        assert_eq!(
            (r.provider.name.as_str(), r.provider.source.as_str()),
            ("llmapi", "default")
        );
        assert_eq!(r.provider.known, Some(Provider::LlmApi));
        assert!(r.provider.requires_key);
        assert_eq!(
            (r.provider.binary_found, r.provider.logged_in),
            (None, None)
        );
        let text = render(&r);
        assert!(
            text.contains("provider: llmapi (source: default)"),
            "{text}"
        );
        assert_eq!(exit_code(&r), 1); // LLM_API_KEY unset, exactly as before
        let v = to_json(&r);
        let p = &v.settings.provider;
        assert_eq!(
            (p.name.as_str(), p.source.as_str(), p.requires_key),
            ("llmapi", "default", true)
        );
        assert_eq!((p.binary_found, p.logged_in), (None, None));
    }

    #[test]
    fn provider_precedence_is_env_then_toml_then_default() {
        let env_report = report_env(&[("SKILLGEN_PROVIDER", "claude-cli")]);
        assert_eq!(env_report.provider.name, "claude-cli");
        assert!(env_report.provider.source.contains("SKILLGEN_PROVIDER"));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("skillgen.toml");
        std::fs::write(&path, "provider = \"codex-cli\"\n").unwrap();
        let r = report(
            &[],
            &[],
            Files {
                cwd_toml: Some(path.clone()),
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
        );
        assert_eq!(r.provider.name, "codex-cli");
        assert_eq!(r.provider.source, "skillgen.toml");

        // env wins over the file.
        let r = report(
            &[("SKILLGEN_PROVIDER", "opencode-go")],
            &[("SKILLGEN_PROVIDER", "opencode-go")],
            Files {
                cwd_toml: Some(path),
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
        );
        assert_eq!(r.provider.name, "opencode-go");
        assert!(r.provider.source.contains("SKILLGEN_PROVIDER"));
    }

    #[test]
    fn unknown_provider_is_a_problem_listing_the_valid_names() {
        let r = provider_report("nope");
        assert_eq!(r.provider.known, None);
        assert_eq!(exit_code(&r), 1);
        let text = render(&r);
        assert!(text.contains("unknown provider"), "{text}");
        for name in skillgen_llm::PROVIDER_NAMES {
            assert!(text.contains(name), "{text}");
        }
        assert_eq!(to_json(&r).settings.provider.name, "nope");
    }

    #[test]
    fn cli_providers_do_not_require_llm_api_key() {
        for name in ["claude-cli", "codex-cli"] {
            let r = provider_report(name);
            let llm = r.keys.iter().find(|k| k.name == "LLM_API_KEY").unwrap();
            assert!(!llm.required, "{name} must not require LLM_API_KEY");
            let text = render(&r);
            assert!(!text.contains(REQUIRED_UNSET), "{text}");
            assert!(!text.contains("LLM_API_KEY (required)"), "{text}");
            // No key is required, so nothing is missing here.
            assert_eq!(exit_code(&r), 0, "{text}");
            assert!(r.provider.binary_found.is_none());
        }
    }

    #[test]
    fn opencode_go_requires_its_own_key_and_lists_it() {
        let r = provider_report("opencode-go");
        let oc = r
            .keys
            .iter()
            .find(|k| k.name == "OPENCODE_API_KEY")
            .expect("OPENCODE_API_KEY is listed");
        assert!(oc.required);
        assert!(
            !r.keys
                .iter()
                .find(|k| k.name == "LLM_API_KEY")
                .unwrap()
                .required
        );
        assert_eq!(exit_code(&r), 1);
        assert!(render(&r).contains("OPENCODE_API_KEY (required"));

        let r = report_env(&[
            ("SKILLGEN_PROVIDER", "opencode-go"),
            ("OPENCODE_API_KEY", OC_KEY),
        ]);
        assert_eq!(exit_code(&r), 0);
        assert_masked(&render(&r));
        assert_masked(&to_json(&r).settings.provider.name);
        assert_eq!(r.keys.len(), 4);
    }

    #[test]
    fn openai_compatible_without_a_base_url_is_a_problem() {
        let r = report_env(&[("SKILLGEN_PROVIDER", "openai-compatible")]);
        assert!(r.provider.base_url_missing);
        assert_eq!(exit_code(&r), 1);
        let text = render(&r);
        assert!(text.contains("LLM_API_BASE_URL is not set"), "{text}");

        let r = report_env(&[
            ("SKILLGEN_PROVIDER", "openai-compatible"),
            ("LLM_API_BASE_URL", "https://example.test"),
            ("LLM_API_KEY", KEY),
        ]);
        assert!(!r.provider.base_url_missing);
        assert_eq!(exit_code(&r), 0);
        assert_masked(&render(&r));
    }

    #[test]
    fn a_missing_cli_binary_is_a_problem_with_the_exact_fix() {
        for (name, hint) in [
            (
                "claude-cli",
                "install Claude Code from https://code.claude.com",
            ),
            ("codex-cli", "install the OpenAI Codex CLI"),
        ] {
            let empty = tempfile::tempdir().unwrap();
            let r = report(
                &[("SKILLGEN_PROVIDER", name)],
                &[("SKILLGEN_PROVIDER", name)],
                Files {
                    path_env: Some(empty.path().to_str().unwrap().into()),
                    dotenv: Dotenv::Loaded,
                    ..Default::default()
                },
            );
            assert_eq!(r.provider.binary_found, Some(false), "{name}");
            assert_eq!(exit_code(&r), 1);
            let text = render(&r);
            assert!(text.contains("was not found on PATH"), "{text}");
            assert!(text.contains(hint), "{text}");
        }

        let dir = bin_dir(&["claude"]);
        let r = report(
            &[("SKILLGEN_PROVIDER", "claude-cli")],
            &[("SKILLGEN_PROVIDER", "claude-cli")],
            Files {
                path_env: Some(dir.path().to_str().unwrap().into()),
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
        );
        assert_eq!(r.provider.binary_found, Some(true));
        assert_eq!(exit_code(&r), 0);
        assert!(render(&r).contains("found on PATH"));
    }

    struct LoginRunner {
        code: i32,
        calls: std::sync::Mutex<Vec<(String, Vec<String>)>>,
    }

    impl skillgen_llm::CommandRunner for LoginRunner {
        fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, LlmError> {
            self.calls
                .lock()
                .unwrap()
                .push((spec.program.clone(), spec.args.clone()));
            Ok(CommandOutput {
                code: Some(self.code),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }

    #[test]
    fn live_login_state_comes_from_the_vendor_status_command() {
        let dir = bin_dir(&["claude", "codex"]);
        for (name, program, args, fix) in [
            (
                "claude-cli",
                "claude",
                ["auth", "status"],
                "claude auth login",
            ),
            ("codex-cli", "codex", ["login", "status"], "codex login"),
        ] {
            let r = report(
                &[("SKILLGEN_PROVIDER", name)],
                &[("SKILLGEN_PROVIDER", name)],
                Files {
                    path_env: Some(dir.path().to_str().unwrap().into()),
                    dotenv: Dotenv::Loaded,
                    ..Default::default()
                },
            );
            let mut not_logged = r.clone();
            let runner = LoginRunner {
                code: 1,
                calls: std::sync::Mutex::new(Vec::new()),
            };
            run_provider_live(&mut not_logged, &runner);
            let calls = runner.calls.lock().unwrap().clone();
            assert_eq!(calls[0].0, program);
            assert_eq!(calls[0].1, args);
            assert_eq!(not_logged.provider.logged_in, Some(false));
            assert_eq!(exit_code(&not_logged), 1);
            let text = render(&not_logged);
            assert!(text.contains("not logged in"), "{text}");
            assert!(text.contains(fix), "{text}");
            assert_eq!(
                to_json(&not_logged).settings.provider.logged_in,
                Some(false)
            );

            let mut logged = r.clone();
            let runner = LoginRunner {
                code: 0,
                calls: std::sync::Mutex::new(Vec::new()),
            };
            run_provider_live(&mut logged, &runner);
            assert_eq!(logged.provider.logged_in, Some(true));
            assert_eq!(exit_code(&logged), 0);
            assert!(render(&logged).contains("logged in"));
        }
    }

    #[test]
    fn live_login_is_not_checked_without_live() {
        let dir = bin_dir(&["claude"]);
        let r = report(
            &[("SKILLGEN_PROVIDER", "claude-cli")],
            &[("SKILLGEN_PROVIDER", "claude-cli")],
            Files {
                path_env: Some(dir.path().to_str().unwrap().into()),
                dotenv: Dotenv::Loaded,
                ..Default::default()
            },
        );
        assert_eq!(r.provider.logged_in, None);
        let text = render(&r);
        assert!(text.contains("not checked"), "{text}");
        assert!(text.contains("--live"), "{text}");
    }

    #[test]
    fn cli_notices_are_printed() {
        let codex = render(&provider_report("codex-cli"));
        assert!(codex.contains(CODEX_NOTICE), "{codex}");
        let claude = render(&provider_report("claude-cli"));
        assert!(
            claude.contains(
                "claude-cli runs your own installed Claude Code with your own login; skillgen never reads or stores your credentials."
            ),
            "{claude}"
        );
        assert!(!claude.contains(CODEX_NOTICE), "{claude}");
        let llmapi = render(&provider_report("llmapi"));
        assert!(!llmapi.contains(CODEX_NOTICE) && !llmapi.contains("installed Claude Code"));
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
                let body = format!("{{\"error\":\"bad key {OC_KEY}\"}}");
                let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                s.write_all(resp.as_bytes()).unwrap();
                reqs.push(String::from_utf8_lossy(&buf).to_string());
            }
            reqs
        });
        (url, h)
    }

    fn eps(llm: &str) -> Endpoints {
        Endpoints {
            llm: Some(llm.into()),
            tavily: "http://127.0.0.1:1".into(),
            github: "http://127.0.0.1:1".into(),
            timeout: Duration::from_secs(3),
        }
    }

    #[test]
    fn live_opencode_go_sends_the_session_header_and_treats_404_as_reachable() {
        let pairs = [
            ("SKILLGEN_PROVIDER", "opencode-go"),
            ("OPENCODE_API_KEY", OC_KEY),
        ];
        let a = env(&pairs);
        let r = report_env(&pairs);
        let (url, h) = mock("404 Not Found", 1);
        let live = run_live(&r, &look(&a), &eps(&url));
        let req = h.join().unwrap().remove(0);
        assert!(req.starts_with("GET /v1/models "), "{req}");
        let lower = req.to_ascii_lowercase();
        assert!(
            lower.contains("authorization: bearer oc_sk_super-secret-123"),
            "{req}"
        );
        assert!(
            lower.contains(&format!(
                "x-opencode-session: {}",
                skillgen_llm::opencode_session_id()
            )),
            "{req}"
        );
        let oc = live
            .iter()
            .find(|l| l.service == "OpenCode Go")
            .expect("OpenCode Go live entry");
        assert_eq!(oc.outcome, Live::ReachableUnverified);
        let r = Report {
            live: Some(live),
            ..r
        };
        assert_eq!(exit_code(&r), 0);
        assert!(render(&r).contains("reachable; key not verified"));
        assert_masked(&render(&r));

        // 401 is still a rejected key.
        let a = env(&pairs);
        let r = report_env(&pairs);
        let (url, h) = mock("401 Unauthorized", 1);
        let live = run_live(&r, &look(&a), &eps(&url));
        h.join().unwrap();
        let r = Report {
            live: Some(live),
            ..r
        };
        assert_eq!(exit_code(&r), 1);
        assert!(render(&r).contains("key rejected"));
    }

    #[test]
    fn json_provider_block_has_exactly_the_documented_keys() {
        let r = provider_report("codex-cli");
        let v = serde_json::to_value(to_json(&r)).unwrap();
        let p = &v["settings"]["provider"];
        let mut keys: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "binary_found",
                "logged_in",
                "name",
                "requires_key",
                "source"
            ]
        );
        assert_eq!(p["name"], "codex-cli");
        assert_eq!(p["requires_key"], false);
        assert_eq!(p["binary_found"], serde_json::Value::Null);
        assert_eq!(p["logged_in"], serde_json::Value::Null);

        // Secrets never reach the JSON, whatever the provider is.
        for (provider, key, value) in [
            ("llmapi", "LLM_API_KEY", KEY),
            ("opencode-go", "OPENCODE_API_KEY", OC_KEY),
        ] {
            let r = report_env(&[("SKILLGEN_PROVIDER", provider), (key, value)]);
            let text = serde_json::to_string(&to_json(&r)).unwrap();
            assert_masked(&text);
            assert_masked(&format!("{r:?}"));
            assert_masked(&render(&r));
        }
    }
}
