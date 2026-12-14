//! Client for the AI provider: an OpenAI-compatible HTTP gateway (LLM API, any compatible
//! endpoint, OpenCode Go) or the user's own installed vendor CLI (`claude`, `codex`).
//!
//! The public entry points stay [`chat`] and [`Config::from_lookup`]. The CLI providers spawn the
//! user's unmodified binary with their own login: skillgen never reads, stores or forwards a
//! subscription credential.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_BASE_URL: &str = "https://api.llmapi.ai";
pub const DEFAULT_MODEL: &str = "gpt-4o";
/// Base of the OpenCode Go endpoint; requests go to `{base}/v1/chat/completions`.
pub const DEFAULT_OPENCODE_BASE_URL: &str = "https://opencode.ai/inference/go/openai";
/// Every provider name accepted by `SKILLGEN_PROVIDER`, in the order the messages list them.
pub const PROVIDER_NAMES: [&str; 5] = [
    "llmapi",
    "openai-compatible",
    "opencode-go",
    "claude-cli",
    "codex-cli",
];
/// Default limit for a vendor CLI call; the child is killed when it is reached.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);
/// Shorter limit for the login/availability probes.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);
/// Captured stdout/stderr are capped at this many bytes each (the rest is drained and dropped).
pub const OUTPUT_CAP: usize = 4 * 1024 * 1024;
/// Vendor text carried by an error is trimmed to this many characters.
pub const ERROR_TEXT_CAP: usize = 300;

/// Which AI answers. `LlmApi` is the default and behaves exactly like the first release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    LlmApi,
    OpenAiCompatible,
    OpenCodeGo,
    ClaudeCli,
    CodexCli,
}

impl Provider {
    pub fn parse(name: &str) -> Result<Self, LlmError> {
        match name.trim() {
            "llmapi" => Ok(Provider::LlmApi),
            "openai-compatible" => Ok(Provider::OpenAiCompatible),
            "opencode-go" => Ok(Provider::OpenCodeGo),
            "claude-cli" => Ok(Provider::ClaudeCli),
            "codex-cli" => Ok(Provider::CodexCli),
            other => Err(LlmError::UnknownProvider(other.to_string())),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::LlmApi => "llmapi",
            Provider::OpenAiCompatible => "openai-compatible",
            Provider::OpenCodeGo => "opencode-go",
            Provider::ClaudeCli => "claude-cli",
            Provider::CodexCli => "codex-cli",
        }
    }

    /// HTTP providers read a key; the CLI providers use the user's own vendor login.
    pub fn is_http(self) -> bool {
        !self.is_cli()
    }

    pub fn is_cli(self) -> bool {
        matches!(self, Provider::ClaudeCli | Provider::CodexCli)
    }

    /// Environment variable holding the key this provider needs, when it needs one.
    pub fn key_var(self) -> Option<&'static str> {
        match self {
            Provider::OpenCodeGo => Some("OPENCODE_API_KEY"),
            Provider::ClaudeCli | Provider::CodexCli => None,
            _ => Some("LLM_API_KEY"),
        }
    }

    pub fn requires_key(self) -> bool {
        self.key_var().is_some()
    }

    /// The vendor binary a CLI provider runs.
    pub fn program(self) -> Option<&'static str> {
        match self {
            Provider::ClaudeCli => Some("claude"),
            Provider::CodexCli => Some("codex"),
            _ => None,
        }
    }

    /// Where to get the vendor binary, shown when it is missing.
    pub fn install_hint(self) -> Option<&'static str> {
        match self {
            Provider::ClaudeCli => Some("install Claude Code from https://code.claude.com"),
            Provider::CodexCli => Some("install the OpenAI Codex CLI"),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub provider: Provider,
    /// Gateway base URL; `None` when the provider is a CLI or `LLM_API_BASE_URL` is unset.
    pub base_url: Option<String>,
    /// Gateway key; `None` for the CLI providers (they use their own login).
    pub api_key: Option<String>,
    /// Explicit model; the HTTP providers fall back to [`DEFAULT_MODEL`], the CLI providers pass
    /// no `--model`/`-m` flag at all.
    pub model: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("model", &self.model)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub content: String,
    pub usage: Option<Usage>,
}

#[derive(Debug)]
pub enum LlmError {
    /// `LLM_API_KEY` is unset (the `llmapi` and `openai-compatible` providers).
    MissingKey,
    /// Another required key is unset (the variable is named).
    MissingKeyVar(&'static str),
    /// `openai-compatible` needs an explicit base URL.
    MissingBaseUrl,
    /// Unknown `SKILLGEN_PROVIDER` name; the message lists the valid ones.
    UnknownProvider(String),
    Http {
        status: u16,
        body: String,
    },
    Transport(String),
    BadResponse(String),
    /// The vendor binary is not on PATH; `hint` says where to get it.
    MissingProgram {
        program: String,
        hint: String,
    },
    /// The vendor CLI exited non-zero or reported an error; `message` is trimmed vendor text.
    CommandFailed {
        program: String,
        message: String,
    },
    /// The vendor CLI did not finish in time and was killed.
    Timeout {
        program: String,
        secs: u64,
    },
    Io(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::MissingKey => write!(f, "LLM_API_KEY is not set"),
            LlmError::MissingKeyVar(v) => write!(f, "{v} is not set"),
            LlmError::MissingBaseUrl => write!(
                f,
                "LLM_API_BASE_URL is not set; the openai-compatible provider needs a base URL (set LLM_API_BASE_URL or base_url in skillgen.toml)"
            ),
            LlmError::UnknownProvider(name) => write!(
                f,
                "unknown provider \"{name}\"; valid providers: {}",
                PROVIDER_NAMES.join(", ")
            ),
            LlmError::Http { status, body } => {
                write!(f, "gateway returned HTTP {status}: {body}")
            }
            LlmError::Transport(e) => write!(f, "could not reach the gateway: {e}"),
            LlmError::BadResponse(e) => write!(f, "unexpected gateway response: {e}"),
            LlmError::MissingProgram { program, hint } => {
                write!(f, "`{program}` was not found on PATH; {hint}")
            }
            LlmError::CommandFailed { program, message } => {
                write!(f, "`{program}` failed: {message}")
            }
            LlmError::Timeout { program, secs } => {
                write!(f, "`{program}` did not finish within {secs} s and was stopped")
            }
            LlmError::Io(e) => write!(f, "cannot run the provider: {e}"),
        }
    }
}

impl std::error::Error for LlmError {}

impl Config {
    /// Build from a variable lookup (testable without touching the process env).
    ///
    /// `SKILLGEN_PROVIDER` selects the provider (env > config file > `llmapi`, the caller's
    /// lookup already applies that order). Only HTTP providers need a key, and only the HTTP
    /// providers get the `gpt-4o` default model.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, LlmError> {
        let lookup = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let provider = match lookup("SKILLGEN_PROVIDER") {
            Some(name) => Provider::parse(&name)?,
            None => Provider::LlmApi,
        };
        let base_url = match provider {
            Provider::LlmApi => {
                Some(lookup("LLM_API_BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.to_string()))
            }
            Provider::OpenAiCompatible => {
                Some(lookup("LLM_API_BASE_URL").ok_or(LlmError::MissingBaseUrl)?)
            }
            Provider::OpenCodeGo => Some(
                lookup("LLM_API_BASE_URL").unwrap_or_else(|| DEFAULT_OPENCODE_BASE_URL.to_string()),
            ),
            Provider::ClaudeCli | Provider::CodexCli => lookup("LLM_API_BASE_URL"),
        };
        let api_key = match provider.key_var() {
            Some(var) => Some(lookup(var).ok_or(if var == "LLM_API_KEY" {
                LlmError::MissingKey
            } else {
                LlmError::MissingKeyVar(var)
            })?),
            None => None,
        };
        let model = match provider {
            Provider::ClaudeCli | Provider::CodexCli => lookup("LLM_API_MODEL"),
            _ => Some(lookup("LLM_API_MODEL").unwrap_or_else(|| DEFAULT_MODEL.to_string())),
        };
        Ok(Self {
            provider,
            base_url,
            api_key,
            model,
        })
    }

    pub fn from_env() -> Result<Self, LlmError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Model sent to an HTTP gateway: the explicit one, else [`DEFAULT_MODEL`].
    fn http_model(&self) -> &str {
        self.model.as_deref().unwrap_or(DEFAULT_MODEL)
    }
}

/// The opaque `x-opencode-session` id: one per process, from pid + nanosecond clock in hex.
pub fn opencode_session_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{:x}{:x}", std::process::id(), nanos)
    })
}

/// One vendor process invocation. Arguments are always passed as separate argv entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
    pub cwd: PathBuf,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Exit code, `None` when the child was killed by a signal.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Seam for the vendor processes, so tests inject a fake runner and never spawn a real CLI.
pub trait CommandRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, LlmError>;
}

/// Spawns the real process with `std::process::Command` (never through a shell).
pub struct RealRunner;

impl CommandRunner for RealRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, LlmError> {
        use std::io::Write;
        use std::process::{Command, Stdio};

        // No shell: the program and every argument are separate entries of the argv array.
        let mut child = Command::new(&spec.program)
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => LlmError::MissingProgram {
                    program: spec.program.clone(),
                    hint: program_hint(&spec.program).to_string(),
                },
                _ => LlmError::Io(format!("{}: {e}", spec.program)),
            })?;
        // Write stdin on its own thread so a large prompt cannot deadlock the pipes.
        let stdin = spec.stdin.clone();
        let writer = child.stdin.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let _ = pipe.write_all(&stdin);
            })
        });
        let stdout = child
            .stdout
            .take()
            .map(|p| std::thread::spawn(move || drain(p, OUTPUT_CAP)));
        let stderr = child
            .stderr
            .take()
            .map(|p| std::thread::spawn(move || drain(p, OUTPUT_CAP)));
        let deadline = std::time::Instant::now() + spec.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(t) = writer {
                        let _ = t.join();
                    }
                    if let Some(t) = stdout {
                        let _ = t.join();
                    }
                    if let Some(t) = stderr {
                        let _ = t.join();
                    }
                    return Err(LlmError::Timeout {
                        program: spec.program.clone(),
                        secs: spec.timeout.as_secs().max(1),
                    });
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(LlmError::Io(format!("{}: {e}", spec.program))),
            }
        };
        if let Some(t) = writer {
            let _ = t.join();
        }
        let stdout = stdout.and_then(|t| t.join().ok()).unwrap_or_default();
        let stderr = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
        Ok(CommandOutput {
            code: status.code(),
            stdout,
            stderr,
        })
    }
}

/// Where to get a missing vendor binary.
fn program_hint(program: &str) -> &'static str {
    match program {
        "claude" => "install Claude Code from https://code.claude.com",
        "codex" => "install the OpenAI Codex CLI",
        _ => "install it and make sure it is on PATH",
    }
}

/// Reads at most `cap` bytes, then keeps draining so the child never blocks on a full pipe.
fn drain(mut pipe: impl std::io::Read, cap: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = cap.saturating_sub(out.len());
                if room > 0 {
                    out.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
    }
    out
}

/// True when `program` is an executable file in one of the `PATH` entries.
pub fn find_on_path(program: &str, path: Option<&str>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// `claude auth status` / `codex login status`: `Ok(true)` when the CLI reports a login.
/// Only the exit code is used; no credential file is ever read.
pub fn login_check(provider: Provider, runner: &dyn CommandRunner) -> Result<bool, LlmError> {
    let (program, args) = match provider {
        Provider::ClaudeCli => ("claude", &["auth", "status"][..]),
        Provider::CodexCli => ("codex", &["login", "status"][..]),
        _ => return Ok(false),
    };
    let out = runner.run(&CommandSpec {
        program: program.to_string(),
        args: args.iter().map(|s| s.to_string()).collect(),
        stdin: Vec::new(),
        cwd: std::env::temp_dir(),
        timeout: LOGIN_TIMEOUT,
    })?;
    Ok(out.code == Some(0))
}

/// Trims vendor text to [`ERROR_TEXT_CAP`] characters, never splitting a character.
fn clip(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= ERROR_TEXT_CAP {
        return text.to_string();
    }
    text.chars().take(ERROR_TEXT_CAP).collect()
}

pub fn chat(cfg: &Config, system: &str, user: &str) -> Result<Reply, LlmError> {
    chat_with_runner(cfg, system, user, &RealRunner)
}

/// [`chat`] with an injectable runner for the CLI providers (HTTP ignores it).
pub fn chat_with_runner(
    cfg: &Config,
    system: &str,
    user: &str,
    runner: &dyn CommandRunner,
) -> Result<Reply, LlmError> {
    match cfg.provider {
        Provider::LlmApi | Provider::OpenAiCompatible | Provider::OpenCodeGo => {
            chat_http(cfg, system, user)
        }
        Provider::ClaudeCli => chat_claude(cfg, system, user, runner),
        Provider::CodexCli => chat_codex(cfg, system, user, runner),
    }
}

fn chat_http(cfg: &Config, system: &str, user: &str) -> Result<Reply, LlmError> {
    let base = cfg.base_url.as_deref().ok_or(LlmError::MissingBaseUrl)?;
    let key = cfg.api_key.as_deref().ok_or(LlmError::MissingKey)?;
    let url = format!("{}/v1/chat/completions", base.trim_end_matches('/'));
    let payload = serde_json::json!({
        "model": cfg.http_model(),
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
    });
    let mut request = ureq::post(&url).set("Authorization", &format!("Bearer {key}"));
    if cfg.provider == Provider::OpenCodeGo {
        request = request.set("x-opencode-session", opencode_session_id());
    }
    let resp = match request.send_json(payload) {
        Ok(r) => r,
        Err(ureq::Error::Status(status, r)) => {
            let body = r.into_string().unwrap_or_default();
            return Err(LlmError::Http { status, body });
        }
        Err(e) => return Err(LlmError::Transport(e.to_string())),
    };
    let v: serde_json::Value = resp
        .into_json()
        .map_err(|e| LlmError::BadResponse(e.to_string()))?;
    let content = v["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| LlmError::BadResponse("missing choices[0].message.content".into()))?
        .to_string();
    let usage = v.get("usage").and_then(|u| {
        Some(Usage {
            prompt_tokens: u.get("prompt_tokens")?.as_u64()?,
            completion_tokens: u.get("completion_tokens")?.as_u64()?,
            total_tokens: u.get("total_tokens")?.as_u64()?,
        })
    });
    Ok(Reply { content, usage })
}

/// A fresh temporary directory plus an optional private file, both removed on drop.
struct TempArea {
    dir: PathBuf,
    file: Option<PathBuf>,
}

impl TempArea {
    fn new(file_name: Option<&str>, contents: Option<&str>) -> Result<Self, LlmError> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "skillgen-cli-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::create_dir(&dir).map_err(|e| LlmError::Io(format!("{}: {e}", dir.display())))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let mut area = TempArea { dir, file: None };
        if let (Some(name), Some(text)) = (file_name, contents) {
            let path = area.dir.join(name);
            write_private(&path, text)?;
            area.file = Some(path);
        }
        Ok(area)
    }
}

impl Drop for TempArea {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Writes a file only the current user can read (0600 on Unix).
fn write_private(path: &Path, text: &str) -> Result<(), LlmError> {
    let mut file = std::fs::File::create(path)
        .map_err(|e| LlmError::Io(format!("{}: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| LlmError::Io(format!("{}: {e}", path.display())))?;
    }
    file.write_all(text.as_bytes())
        .map_err(|e| LlmError::Io(format!("{}: {e}", path.display())))
}

fn cli_spec(program: &str, args: Vec<String>, cwd: PathBuf, stdin: Vec<u8>) -> CommandSpec {
    CommandSpec {
        program: program.to_string(),
        args,
        stdin,
        cwd,
        timeout: DEFAULT_TIMEOUT,
    }
}

fn chat_claude(
    cfg: &Config,
    system: &str,
    user: &str,
    runner: &dyn CommandRunner,
) -> Result<Reply, LlmError> {
    // The system prompt travels through a private file and the user prompt on stdin: neither is
    // ever part of argv, where any local process could read it.
    let area = TempArea::new(Some("system-prompt.md"), Some(system))?;
    let prompt_file = area
        .file
        .as_ref()
        .ok_or_else(|| LlmError::Io("system prompt file was not created".into()))?;
    let mut args: Vec<String> = [
        "-p",
        "--tools",
        "",
        "--output-format",
        "json",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--system-prompt-file",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(prompt_file.display().to_string());
    if let Some(model) = cfg.model.as_deref() {
        args.push("--model".into());
        args.push(model.to_string());
    }
    let spec = cli_spec("claude", args, area.dir.clone(), user.as_bytes().to_vec());
    let out = runner.run(&spec)?;
    let parsed: Result<serde_json::Value, _> = serde_json::from_slice(&out.stdout);
    let v = match parsed {
        Ok(v) => v,
        // A failing CLI may print no JSON at all: report its stderr instead.
        Err(_) if out.code != Some(0) => {
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            let message = if stderr.trim().is_empty() {
                format!("exit code {}", out.code.unwrap_or(-1))
            } else {
                clip(&stderr)
            };
            return Err(LlmError::CommandFailed {
                program: "claude".into(),
                message,
            });
        }
        Err(e) => {
            return Err(LlmError::BadResponse(format!(
                "claude printed invalid JSON: {e}"
            )))
        }
    };
    let result = v.get("result").and_then(|r| r.as_str()).unwrap_or("");
    let is_error = v.get("is_error").and_then(|b| b.as_bool()).unwrap_or(false);
    if out.code != Some(0) || is_error {
        let text = if !result.trim().is_empty() {
            result.to_string()
        } else {
            String::from_utf8_lossy(&out.stderr).to_string()
        };
        let message = if text.trim().is_empty() {
            format!("exit code {}", out.code.unwrap_or(-1))
        } else {
            clip(&text)
        };
        return Err(LlmError::CommandFailed {
            program: "claude".into(),
            message,
        });
    }
    if result.trim().is_empty() {
        return Err(LlmError::BadResponse(
            "claude returned an empty result".into(),
        ));
    }
    let usage = v.get("usage").and_then(|u| {
        let prompt_tokens = u.get("input_tokens")?.as_u64()?;
        let completion_tokens = u.get("output_tokens")?.as_u64()?;
        Some(Usage {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
        })
    });
    Ok(Reply {
        content: result.to_string(),
        usage,
    })
}

fn chat_codex(
    cfg: &Config,
    system: &str,
    user: &str,
    runner: &dyn CommandRunner,
) -> Result<Reply, LlmError> {
    let area = TempArea::new(None, None)?;
    let mut args: Vec<String> = [
        "exec",
        "--sandbox",
        "read-only",
        "--ignore-user-config",
        "--skip-git-repo-check",
        "--ephemeral",
        "-C",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(area.dir.display().to_string());
    if let Some(model) = cfg.model.as_deref() {
        args.push("-m".into());
        args.push(model.to_string());
    }
    args.push("-".into());
    // codex exec reads the prompt from stdin; progress lines go to stderr and are ignored.
    let stdin = format!(
        "Answer with text only; do not run commands or edit files.\n\n{system}\n\n---\n\n{user}"
    );
    let spec = cli_spec("codex", args, area.dir.clone(), stdin.into_bytes());
    let out = runner.run(&spec)?;
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if out.code != Some(0) {
        let message = if stderr.trim().is_empty() {
            format!("exit code {}", out.code.unwrap_or(-1))
        } else {
            clip(&stderr)
        };
        return Err(LlmError::CommandFailed {
            program: "codex".into(),
            message,
        });
    }
    let content = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    if content.trim().is_empty() {
        return Err(LlmError::BadResponse(
            "codex returned an empty answer".into(),
        ));
    }
    Ok(Reply {
        content,
        usage: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// One-shot mock: returns (base_url, join handle yielding the raw request).
    fn mock(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let h = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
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
                if n == 0 {
                    break;
                }
            }
            s.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (url, h)
    }

    fn cfg(base: &str) -> Config {
        Config {
            provider: Provider::LlmApi,
            base_url: Some(base.to_string()),
            api_key: Some("sk-secret".into()),
            model: Some("gpt-4o".into()),
        }
    }

    fn cli(provider: Provider, model: Option<&str>) -> Config {
        Config {
            provider,
            base_url: None,
            api_key: None,
            model: model.map(str::to_string),
        }
    }

    const OK: &str = r#"{"choices":[{"message":{"role":"assistant","content":"hello"}}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}"#;

    #[test]
    fn sends_openai_compatible_request_and_parses_reply() {
        let (url, h) = mock("200 OK", OK);
        let reply = chat(&cfg(&url), "be brief", "hi").unwrap();
        assert_eq!(reply.content, "hello");
        assert_eq!(
            reply.usage,
            Some(Usage {
                prompt_tokens: 3,
                completion_tokens: 2,
                total_tokens: 5
            })
        );
        let req = h.join().unwrap();
        assert!(
            req.starts_with("POST /v1/chat/completions HTTP/1.1"),
            "{req}"
        );
        assert!(req
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-secret"));
        assert!(
            !req.to_ascii_lowercase().contains("x-opencode-session"),
            "{req}"
        );
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "gpt-4o");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "be brief");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "hi");
    }

    #[test]
    fn trailing_slash_in_base_url_is_tolerated() {
        let (url, h) = mock("200 OK", OK);
        chat(&cfg(&format!("{url}/")), "s", "u").unwrap();
        assert!(h.join().unwrap().starts_with("POST /v1/chat/completions "));
    }

    #[test]
    fn usage_is_optional() {
        let (url, _h) = mock("200 OK", r#"{"choices":[{"message":{"content":"x"}}]}"#);
        assert_eq!(chat(&cfg(&url), "s", "u").unwrap().usage, None);
    }

    #[test]
    fn http_error_carries_status_and_body() {
        let (url, _h) = mock("401 Unauthorized", r#"{"error":"bad key"}"#);
        match chat(&cfg(&url), "s", "u").unwrap_err() {
            LlmError::Http { status, body } => {
                assert_eq!(status, 401);
                assert!(body.contains("bad key"));
            }
            e => panic!("unexpected {e:?}"),
        }
    }

    #[test]
    fn malformed_body_is_bad_response() {
        let (url, _h) = mock("200 OK", r#"{"nope":1}"#);
        assert!(matches!(
            chat(&cfg(&url), "s", "u").unwrap_err(),
            LlmError::BadResponse(_)
        ));
    }

    #[test]
    fn config_requires_key_and_applies_defaults() {
        assert!(matches!(
            Config::from_lookup(|_| None),
            Err(LlmError::MissingKey)
        ));
        assert!(matches!(
            Config::from_lookup(|k| (k == "LLM_API_KEY").then(|| "  ".into())),
            Err(LlmError::MissingKey)
        ));
        let c = Config::from_lookup(|k| (k == "LLM_API_KEY").then(|| "k".into())).unwrap();
        assert_eq!(c.provider, Provider::LlmApi);
        assert_eq!(
            (c.base_url.as_deref(), c.model.as_deref()),
            (Some(DEFAULT_BASE_URL), Some(DEFAULT_MODEL))
        );
        let c = Config::from_lookup(|k| match k {
            "LLM_API_KEY" => Some("k".into()),
            "LLM_API_BASE_URL" => Some("http://x".into()),
            "LLM_API_MODEL" => Some("m".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            (c.base_url.as_deref(), c.model.as_deref()),
            (Some("http://x"), Some("m"))
        );
    }

    #[test]
    fn every_provider_name_parses_and_unknown_lists_the_valid_names() {
        for name in PROVIDER_NAMES {
            assert_eq!(Provider::parse(name).unwrap().name(), name);
        }
        assert_eq!(
            (Provider::parse(" claude-cli ").unwrap(), Provider::LlmApi),
            (Provider::ClaudeCli, Provider::LlmApi)
        );
        let e = Provider::parse("nope").unwrap_err().to_string();
        for name in PROVIDER_NAMES {
            assert!(e.contains(name), "{e}");
        }
        assert!(matches!(
            Config::from_lookup(|k| (k == "SKILLGEN_PROVIDER").then(|| "nope".into())).map(|_| ()),
            Err(LlmError::UnknownProvider(_))
        ));
    }

    #[test]
    fn provider_selects_key_model_and_base() {
        // CLI providers need no key and pass no default model.
        for p in [Provider::ClaudeCli, Provider::CodexCli] {
            let c = Config::from_lookup(|k| (k == "SKILLGEN_PROVIDER").then(|| p.name().into()))
                .unwrap();
            assert_eq!((c.api_key, c.model), (None, None));
            let c = Config::from_lookup(|k| match k {
                "SKILLGEN_PROVIDER" => Some(p.name().into()),
                "LLM_API_MODEL" => Some("explicit".into()),
                _ => None,
            })
            .unwrap();
            assert_eq!(c.model.as_deref(), Some("explicit"));
        }
        // OpenCode Go needs its own key variable.
        assert!(matches!(
            Config::from_lookup(|k| (k == "SKILLGEN_PROVIDER").then(|| "opencode-go".into())),
            Err(LlmError::MissingKeyVar("OPENCODE_API_KEY"))
        ));
        let c = Config::from_lookup(|k| match k {
            "SKILLGEN_PROVIDER" => Some("opencode-go".into()),
            "OPENCODE_API_KEY" => Some("oc_sk_sentinel".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(c.base_url.as_deref(), Some(DEFAULT_OPENCODE_BASE_URL));
        assert_eq!(c.model.as_deref(), Some(DEFAULT_MODEL));
        // openai-compatible requires an explicit base URL.
        assert!(matches!(
            Config::from_lookup(|k| match k {
                "SKILLGEN_PROVIDER" => Some("openai-compatible".into()),
                "LLM_API_KEY" => Some("k".into()),
                _ => None,
            }),
            Err(LlmError::MissingBaseUrl)
        ));
    }

    #[test]
    fn opencode_go_sends_the_session_header_and_bearer_key() {
        let c = Config {
            provider: Provider::OpenCodeGo,
            base_url: None,
            api_key: Some("oc_sk_sentinel".into()),
            model: Some(DEFAULT_MODEL.into()),
        };
        let (url, h) = mock("200 OK", OK);
        let c = Config {
            base_url: Some(url),
            ..c
        };
        chat(&c, "s", "u").unwrap();
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /v1/chat/completions "), "{req}");
        let lower = req.to_ascii_lowercase();
        assert!(
            lower.contains("authorization: bearer oc_sk_sentinel"),
            "{req}"
        );
        let id = opencode_session_id();
        assert!(!id.is_empty());
        assert_eq!(
            id,
            opencode_session_id(),
            "the id must be stable per process"
        );
        assert!(
            lower.contains(&format!("x-opencode-session: {id}")),
            "{req}"
        );
    }

    // ---- fake runner ----

    #[derive(Debug, Clone)]
    struct Captured {
        spec: CommandSpec,
        cwd_existed: bool,
        prompt_file_text: Option<String>,
        prompt_file_mode: Option<u32>,
    }

    struct FakeRunner {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        error: Option<LlmError>,
        calls: Mutex<Vec<Captured>>,
    }

    impl FakeRunner {
        fn ok(stdout: &str) -> Self {
            Self {
                code: Some(0),
                stdout: stdout.as_bytes().to_vec(),
                stderr: Vec::new(),
                error: None,
                calls: Mutex::new(Vec::new()),
            }
        }
        fn failing(code: i32, stderr: &str) -> Self {
            Self {
                code: Some(code),
                stdout: Vec::new(),
                stderr: stderr.as_bytes().to_vec(),
                error: None,
                calls: Mutex::new(Vec::new()),
            }
        }
        fn with_error(error: LlmError) -> Self {
            Self {
                code: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                error: Some(error),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn take(&self) -> std::sync::MutexGuard<'_, Vec<Captured>> {
            self.calls.lock().unwrap()
        }
    }

    fn clone_error(e: &LlmError) -> LlmError {
        match e {
            LlmError::MissingProgram { program, hint } => LlmError::MissingProgram {
                program: program.clone(),
                hint: hint.clone(),
            },
            LlmError::Timeout { program, secs } => LlmError::Timeout {
                program: program.clone(),
                secs: *secs,
            },
            LlmError::Io(m) => LlmError::Io(m.clone()),
            other => LlmError::Io(format!("{other}")),
        }
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> Option<u32> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o7777)
    }

    #[cfg(not(unix))]
    fn mode(_path: &Path) -> Option<u32> {
        None
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, LlmError> {
            let prompt_path = spec
                .args
                .iter()
                .position(|a| a == "--system-prompt-file")
                .map(|i| PathBuf::from(&spec.args[i + 1]));
            self.calls.lock().unwrap().push(Captured {
                spec: spec.clone(),
                cwd_existed: spec.cwd.is_dir(),
                prompt_file_text: prompt_path
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p).ok()),
                prompt_file_mode: prompt_path.as_deref().and_then(mode),
            });
            match &self.error {
                Some(e) => Err(clone_error(e)),
                None => Ok(CommandOutput {
                    code: self.code,
                    stdout: self.stdout.clone(),
                    stderr: self.stderr.clone(),
                }),
            }
        }
    }

    const USER: &str = "USER-PROMPT-SENTINEL: explain closures";
    const SYSTEM: &str = "SYSTEM-PROMPT-SENTINEL: you write skills";

    #[test]
    fn claude_cli_argv_stdin_prompt_file_and_cleanup() {
        let runner = FakeRunner::ok(r#"{"result":"the answer","is_error":false}"#);
        let reply =
            chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner).unwrap();
        assert_eq!(reply.content, "the answer");
        let calls = runner.take();
        let c = &calls[0];
        assert_eq!(c.spec.program, "claude");
        assert_eq!(
            c.spec.args[..8],
            [
                "-p",
                "--tools",
                "",
                "--output-format",
                "json",
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--system-prompt-file"
            ]
        );
        assert_eq!(c.spec.args.len(), 9, "{:?}", c.spec.args);
        let file = PathBuf::from(&c.spec.args[8]);
        assert_eq!(std::str::from_utf8(&c.spec.stdin).unwrap(), USER);
        assert_eq!(c.prompt_file_text.as_deref(), Some(SYSTEM));
        assert_eq!(c.prompt_file_mode, Some(0o600));
        assert!(c.cwd_existed, "the fresh cwd must exist while running");
        assert_ne!(c.spec.cwd, Path::new("."));
        // Never leak the prompt into argv, never pass a model unless asked.
        for arg in &c.spec.args {
            assert!(!arg.contains("SENTINEL"), "{arg}");
        }
        assert!(!c.spec.args.iter().any(|a| a == "--model"));
        // Temp cwd and prompt file are gone afterwards.
        assert!(!c.spec.cwd.exists(), "{:?}", c.spec.cwd);
        assert!(!file.exists(), "{file:?}");
    }

    #[test]
    fn claude_cli_model_flag_only_when_explicit() {
        let runner = FakeRunner::ok(r#"{"result":"x"}"#);
        chat_with_runner(
            &cli(Provider::ClaudeCli, Some("claude-sonnet-4")),
            SYSTEM,
            USER,
            &runner,
        )
        .unwrap();
        let calls = runner.take();
        let args = &calls[0].spec.args;
        let i = args.iter().position(|a| a == "--model").expect("--model");
        assert_eq!(args[i + 1], "claude-sonnet-4");
        assert_eq!(args.len(), 11, "{args:?}");
    }

    #[test]
    fn claude_cli_parses_usage_and_reports_errors() {
        let runner = FakeRunner::ok(
            r#"{"result":"done","is_error":false,"usage":{"input_tokens":7,"output_tokens":3}}"#,
        );
        let reply = chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner);
        assert_eq!(
            reply.unwrap().usage,
            Some(Usage {
                prompt_tokens: 7,
                completion_tokens: 3,
                total_tokens: 10
            })
        );

        // is_error => CommandFailed carrying the vendor text (trimmed to 300 chars).
        let long = "x".repeat(1000);
        let runner = FakeRunner::ok(
            &serde_json::json!({
                "result": long, "is_error": true
            })
            .to_string(),
        );
        match chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner).unwrap_err()
        {
            LlmError::CommandFailed { program, message } => {
                assert_eq!(program, "claude");
                assert_eq!(message.chars().count(), ERROR_TEXT_CAP);
            }
            e => panic!("unexpected {e:?}"),
        }

        // Non-zero exit without a JSON body carries stderr.
        let runner = FakeRunner::failing(2, "not logged in");
        let e = chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not logged in") && e.contains("claude"), "{e}");

        // Malformed JSON and an empty result are BadResponse.
        let runner = FakeRunner::ok("not json");
        assert!(matches!(
            chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner).unwrap_err(),
            LlmError::BadResponse(_)
        ));
        let runner = FakeRunner::ok(r#"{"result":"","is_error":false}"#);
        assert!(matches!(
            chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner).unwrap_err(),
            LlmError::BadResponse(_)
        ));
        // Usage absent => None.
        let runner = FakeRunner::ok(r#"{"result":"ok"}"#);
        assert_eq!(
            chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner)
                .unwrap()
                .usage,
            None
        );
    }

    #[test]
    fn codex_cli_argv_stdin_and_stdout() {
        let runner = FakeRunner::ok("the codex answer\n");
        let reply =
            chat_with_runner(&cli(Provider::CodexCli, None), SYSTEM, USER, &runner).unwrap();
        assert_eq!(reply.content, "the codex answer");
        assert_eq!(reply.usage, None);
        let calls = runner.take();
        let c = &calls[0];
        assert_eq!(c.spec.program, "codex");
        assert_eq!(
            c.spec.args,
            [
                "exec",
                "--sandbox",
                "read-only",
                "--ignore-user-config",
                "--skip-git-repo-check",
                "--ephemeral",
                "-C",
                c.spec.cwd.to_str().unwrap(),
                "-"
            ]
        );
        assert!(!c.spec.cwd.exists());
        let stdin = std::str::from_utf8(&c.spec.stdin).unwrap();
        assert!(
            stdin.starts_with("Answer with text only; do not run commands or edit files."),
            "{stdin}"
        );
        assert!(stdin.contains(SYSTEM) && stdin.contains(USER) && stdin.contains("---"));
        for arg in &c.spec.args {
            assert!(!arg.contains("SENTINEL"), "{arg}");
        }
    }

    #[test]
    fn codex_cli_model_flag_only_when_explicit_and_errors_use_stderr() {
        let runner = FakeRunner::ok("x");
        chat_with_runner(
            &cli(Provider::CodexCli, Some("gpt-5-codex")),
            SYSTEM,
            USER,
            &runner,
        )
        .unwrap();
        let calls = runner.take();
        let args = &calls[0].spec.args;
        let i = args.iter().position(|a| a == "-m").expect("-m");
        assert_eq!(args[i + 1], "gpt-5-codex");
        assert_eq!(args.last().map(String::as_str), Some("-"));

        let runner = FakeRunner::failing(1, "codex: quota reached");
        let e = chat_with_runner(&cli(Provider::CodexCli, None), SYSTEM, USER, &runner)
            .unwrap_err()
            .to_string();
        assert!(e.contains("quota reached") && e.contains("codex"), "{e}");
    }

    #[test]
    fn cli_runner_errors_are_reported_without_the_prompt_or_key() {
        let runner = FakeRunner::with_error(LlmError::MissingProgram {
            program: "claude".into(),
            hint: "install Claude Code from https://code.claude.com".into(),
        });
        let e = chat_with_runner(&cli(Provider::ClaudeCli, None), SYSTEM, USER, &runner)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("claude") && e.contains("https://code.claude.com"),
            "{e}"
        );
        assert!(!e.contains("SENTINEL"), "{e}");
        let runner = FakeRunner::with_error(LlmError::Timeout {
            program: "codex".into(),
            secs: 180,
        });
        let e = chat_with_runner(&cli(Provider::CodexCli, None), SYSTEM, USER, &runner)
            .unwrap_err()
            .to_string();
        assert!(e.contains("180") && e.contains("codex"), "{e}");
    }

    #[test]
    fn login_check_runs_the_vendor_status_command() {
        let runner = FakeRunner::ok("");
        assert!(login_check(Provider::ClaudeCli, &runner).unwrap());
        {
            let calls = runner.take();
            assert_eq!(calls[0].spec.program, "claude");
            assert_eq!(calls[0].spec.args, ["auth", "status"]);
        }
        let runner = FakeRunner::failing(1, "not logged in");
        assert!(!login_check(Provider::ClaudeCli, &runner).unwrap());
        assert!(!login_check(Provider::CodexCli, &runner).unwrap());
        {
            let calls = runner.take();
            assert_eq!(calls[1].spec.program, "codex");
            assert_eq!(calls[1].spec.args, ["login", "status"]);
        }
    }

    #[test]
    fn debug_never_prints_the_key() {
        let c = Config {
            api_key: Some("sk-secret".into()),
            ..cfg("http://x")
        };
        let d = format!("{c:?}");
        assert!(!d.contains("sk-secret"), "{d}");
        assert!(d.contains("redacted"), "{d}");
    }

    // ---- real runner ----

    #[cfg(unix)]
    mod real {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        struct Scratch(PathBuf);

        impl Scratch {
            fn new() -> Self {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                let dir = std::env::temp_dir().join(format!(
                    "skillgen-llm-test-{}-{nanos}-{}",
                    std::process::id(),
                    N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                ));
                std::fs::create_dir_all(&dir).unwrap();
                Self(dir)
            }
            fn script(&self, name: &str, body: &str) -> PathBuf {
                let p = self.0.join(name);
                std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                p
            }
            fn path(&self, name: &str) -> PathBuf {
                self.0.join(name)
            }
        }

        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn spec(program: &Path, args: &[&str], stdin: &[u8], timeout: Duration) -> CommandSpec {
            CommandSpec {
                program: program.display().to_string(),
                args: args.iter().map(|s| s.to_string()).collect(),
                stdin: stdin.to_vec(),
                cwd: std::env::temp_dir(),
                timeout,
            }
        }

        #[test]
        fn real_runner_passes_argv_without_a_shell_and_captures_streams() {
            let s = Scratch::new();
            let script = s.script(
                "fake",
                "out=\"$1\"; shift\nprintf '%s\\n' \"$@\" > \"$out/args\"\nprintf 'out-body'\nprintf 'err-body' >&2\ncat > \"$out/stdin\"",
            );
            let out = s.path("args");
            let spec = spec(
                &script,
                &[s.0.to_str().unwrap(), "a b", "$(touch pwned)", "; rm -rf /"],
                b"stdin-body",
                Duration::from_secs(20),
            );
            let got = RealRunner.run(&spec).unwrap();
            assert_eq!(got.code, Some(0));
            assert_eq!(got.stdout, b"out-body");
            assert_eq!(got.stderr, b"err-body");
            let args = std::fs::read_to_string(&out).unwrap();
            assert_eq!(args, "a b\n$(touch pwned)\n; rm -rf /\n");
            assert!(!s.path("pwned").exists(), "a shell interpreted the argv");
            assert_eq!(std::fs::read(s.path("stdin")).unwrap(), b"stdin-body");
        }

        #[test]
        fn real_runner_reports_a_missing_program() {
            let e = RealRunner
                .run(&CommandSpec {
                    program: "skillgen-no-such-binary-xyz".into(),
                    args: Vec::new(),
                    stdin: Vec::new(),
                    cwd: std::env::temp_dir(),
                    timeout: Duration::from_secs(5),
                })
                .unwrap_err();
            match e {
                LlmError::MissingProgram { program, hint } => {
                    assert_eq!(program, "skillgen-no-such-binary-xyz");
                    assert!(!hint.is_empty());
                }
                e => panic!("unexpected {e:?}"),
            }
        }

        #[test]
        fn real_runner_caps_oversized_output() {
            let s = Scratch::new();
            let script = s.script(
                "spam",
                "yes aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | head -c 6000000",
            );
            let got = RealRunner
                .run(&spec(&script, &[], b"", Duration::from_secs(60)))
                .unwrap();
            assert_eq!(got.stdout.len(), OUTPUT_CAP);
        }

        #[test]
        fn real_runner_kills_a_hung_child() {
            let s = Scratch::new();
            let script = s.script("sleepy", "exec sleep 30");
            let start = std::time::Instant::now();
            let e = RealRunner
                .run(&spec(&script, &[], b"", Duration::from_millis(300)))
                .unwrap_err();
            assert!(matches!(e, LlmError::Timeout { .. }), "{e:?}");
            assert!(start.elapsed() < Duration::from_secs(10));
        }

        #[test]
        fn find_on_path_finds_an_executable_and_ignores_a_missing_one() {
            let s = Scratch::new();
            let script = s.script("vendor", "exit 0");
            let dir = s.0.to_str().unwrap();
            assert_eq!(find_on_path("vendor", Some(dir)), Some(script.clone()));
            assert_eq!(find_on_path("vendor", Some("/nonexistent")), None);
            assert_eq!(find_on_path("vendor", None), None);
        }
    }
}
