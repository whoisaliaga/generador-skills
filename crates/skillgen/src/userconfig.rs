//! User-level configuration for an installed `skillgen` (S14), so the program works from any
//! directory. One file wins as a whole: `./skillgen.toml` (project override) else
//! `<config dir>/config.toml`; secrets live in `<config dir>/credentials` (packages already
//! exported in the shell win, then `./.env`, then `credentials`).
//!
//! The config directory is injectable through `SKILLGEN_CONFIG_DIR` and through the `env` closure
//! of every function here, so tests never touch the real home or config directory.
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Explicit override of the config directory: used by tests and power users.
pub const CONFIG_DIR_ENV: &str = "SKILLGEN_CONFIG_DIR";
/// Settings file inside the config directory (same keys as `skillgen.toml`).
pub const CONFIG_FILE: &str = "config.toml";
/// `KEY=VALUE` secrets file inside the config directory. Deliberately not named like a dotenv
/// file; it must stay private to the user.
pub const CREDENTIALS_FILE: &str = "credentials";

/// Created by `skillgen init` as `config.toml`: every documented key, commented out, so the
/// built-in defaults apply until the user edits it.
pub const CONFIG_TEMPLATE: &str = "\
# skillgen settings for this machine (read from any directory).
# Every key is commented out, so the built-in defaults apply; remove the leading `#` to change one.

# Folder where created and updated skills are written (default: ~/.agents/skills).
# out_dir = \"/path/to/your/pi/skills\"

# Model used with the LLM API gateway (default: gpt-4o).
# model = \"gpt-4o\"

# OpenAI-compatible gateway base URL (default: https://api.llmapi.ai).
# base_url = \"https://api.llmapi.ai\"

# Which AI answers (default: llmapi). One of:
#   llmapi | openai-compatible | opencode-go | claude-cli | codex-cli
# The CLI providers run your own installed `claude` or `codex` with your own login and need no key.
# provider = \"llmapi\"

# Frontmatter license of created skills (default: Apache-2.0).
# license = \"Apache-2.0\"

# Frontmatter metadata.author of created skills (default: skillgen).
# author = \"skillgen\"
";

/// Created by `skillgen init` as `credentials`: no active key except the empty `LLM_API_KEY=`.
pub const CREDENTIALS_TEMPLATE: &str = "\
# skillgen secrets for this machine. This file must stay private: keep it at mode 600
# (chmod 600) because anyone who can read it can use your keys. `skillgen check` warns when it
# is readable by other users.
#
# shell variables and ./.env still win over the values in this file.
#
# LLM_API_KEY    (required)  API key from your LLM API gateway account (not needed by the CLI providers).
# OPENCODE_API_KEY (required for opencode-go)  key from your OpenCode Go account; it starts with oc_sk_.
# TAVILY_API_KEY (optional)  from your Tavily account; enables the web search fallback.
# GITHUB_TOKEN   (optional)  personal access token; only raises the GitHub API rate limit.

LLM_API_KEY=
# OPENCODE_API_KEY=
# TAVILY_API_KEY=
# GITHUB_TOKEN=
";

/// The user config directory, in lookup order: `SKILLGEN_CONFIG_DIR`, then
/// `$XDG_CONFIG_HOME/skillgen`, then `$HOME/.config/skillgen`, then `%APPDATA%\skillgen`, then
/// `%USERPROFILE%\AppData\Roaming\skillgen`. The branch is chosen by which variable is set (so it
/// is testable on Linux), not by the build target. Blank values count as unset.
pub fn user_config_dir(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let non_blank = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    let join = |base: String, rest: &[&str]| {
        let mut p = PathBuf::from(base);
        for part in rest {
            p.push(part);
        }
        p
    };
    // The branch follows the variables that exist, not the build target, so tests on Linux can
    // exercise the Windows layout. macOS also honours XDG_CONFIG_HOME when it is set.
    if let Some(d) = non_blank(CONFIG_DIR_ENV) {
        return Some(PathBuf::from(d));
    }
    if let Some(d) = non_blank("XDG_CONFIG_HOME") {
        return Some(join(d, &["skillgen"]));
    }
    if let Some(h) = non_blank("HOME") {
        return Some(join(h, &[".config", "skillgen"]));
    }
    if let Some(a) = non_blank("APPDATA") {
        return Some(join(a, &["skillgen"]));
    }
    if let Some(u) = non_blank("USERPROFILE") {
        return Some(join(u, &["AppData", "Roaming", "skillgen"]));
    }
    None
}

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join(CONFIG_FILE)
}

pub fn credentials_path(dir: &Path) -> PathBuf {
    dir.join(CREDENTIALS_FILE)
}

/// Which file supplied the settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TomlSource {
    /// `./skillgen.toml` (project-level override).
    Cwd,
    /// `<config dir>/config.toml`.
    User,
    /// Neither exists: built-in defaults.
    #[default]
    None,
}

impl TomlSource {
    /// Text label used by `skillgen check`.
    pub fn label(self) -> &'static str {
        match self {
            TomlSource::Cwd => "skillgen.toml",
            TomlSource::User => "user config.toml",
            TomlSource::None => "none",
        }
    }

    /// `--json` value of `settings.toml_source`.
    pub fn json(self) -> &'static str {
        match self {
            TomlSource::Cwd => "cwd",
            TomlSource::User => "user",
            TomlSource::None => "none",
        }
    }
}

/// The first existing settings file and where it came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TomlChoice {
    pub source: TomlSource,
    pub path: Option<PathBuf>,
}

/// `cwd_toml` if it exists, else `<config dir>/config.toml` if it exists, else defaults. The
/// first existing file wins entirely: values are never merged across the two files.
/// The user config directory, resolved ONCE per process from the real environment and then fixed.
/// Every later caller gets the same answer even if a dotenv file loaded in between sets
/// `SKILLGEN_CONFIG_DIR`, so credentials and `config.toml` always come from the same directory and
/// a project-level file cannot redirect where the user's credentials are read from.
pub fn config_dir_once() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| user_config_dir(|k| std::env::var(k).ok()))
        .clone()
}

/// Writes `path` atomically with `text`, creating it 0600 and never truncating a file that is
/// already there when the write fails. Used for `config.toml` edits made by the web app.
pub fn write_config_atomic(path: &Path, text: &str) -> Result<(), String> {
    write_private(path, text)
}

/// Set (`Some`) or remove (`None`) one `KEY=VALUE` line in the credentials file, preserving every
/// other line and comment. The file stays atomic and mode 0600, and the value is never logged.
pub fn set_credential(path: &Path, name: &str, value: Option<&str>) -> Result<(), String> {
    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => CREDENTIALS_TEMPLATE.to_string(),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    let is_key = |line: &str| {
        line.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
            .is_some()
    };
    match value {
        Some(value) => {
            let new_line = format!("{name}={value}");
            match lines.iter().position(|l| is_key(l)) {
                Some(i) => lines[i] = new_line,
                None => lines.push(new_line),
            }
        }
        None => lines.retain(|l| !is_key(l)),
    }
    let mut text = lines.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    write_private(path, &text)
}

pub fn choose_toml(cwd_toml: &Path, config_dir: Option<&Path>) -> TomlChoice {
    if cwd_toml.is_file() {
        return TomlChoice {
            source: TomlSource::Cwd,
            path: Some(cwd_toml.to_path_buf()),
        };
    }
    if let Some(dir) = config_dir {
        let p = config_path(dir);
        if p.is_file() {
            return TomlChoice {
                source: TomlSource::User,
                path: Some(p),
            };
        }
    }
    TomlChoice::default()
}

/// Loads the `KEY=VALUE` pairs of the user credentials file. A missing file is fine; a malformed
/// or unreadable one is an error that names the path but never quotes the offending line (it may
/// hold a secret), and never includes a value.
pub fn load_credentials(path: &Path) -> Result<(), String> {
    match dotenvy::from_path(path) {
        Ok(()) => Ok(()),
        Err(e) if e.not_found() => Ok(()),
        // dotenvy's message quotes the offending line, which may hold a secret: only the path and
        // a generic reason are reported.
        Err(_) => Err(format!(
            "cannot load {}: malformed or unreadable file (the line is not shown because it may contain a secret)",
            path.display()
        )),
    }
}

/// Loads the current-directory dotenv file and then the user credentials file. Neither overrides
/// a variable that is already set, so the process environment wins, then the dotenv file.
pub fn load_env_chain(cwd_dotenv: &Path, config_dir: Option<&Path>) -> Result<(), String> {
    crate::load_env_file(cwd_dotenv)?;
    if let Some(dir) = config_dir {
        load_credentials(&credentials_path(dir))?;
    }
    Ok(())
}

/// A config directory is unsafe only when group or others can WRITE it (`mode & 0o022 != 0`):
/// whoever can write there can replace `credentials` or `config.toml`. Being readable alone is
/// not a problem for the directory.
pub fn dir_permissions_too_open(mode: u32) -> bool {
    mode & 0o022 != 0
}

/// True when group or others have any permission bit. A credentials file (`mode & 0o077 != 0`)
/// is readable by other users and `skillgen check` reports it.
pub fn permissions_too_open(mode: u32) -> bool {
    mode & 0o077 != 0
}

/// The problem sentence `skillgen check` prints (after `PROBLEM: `) when the config directory is
/// writable by group or others, including the exact fix command. `GET /api/status` reports the
/// same text, so the terminal and the web never disagree.
pub fn config_dir_writable_problem(dir: &Path) -> String {
    format!(
        "writable by group or others, so another local user could replace your credentials or config.toml; fix: chmod 700 {}",
        dir.display()
    )
}

/// The problem sentence `skillgen check` prints (after `PROBLEM: `) when the credentials file is
/// readable by group or others, including the exact fix command. Shared with `GET /api/status`.
pub fn credentials_readable_problem(dir: &Path) -> String {
    format!(
        "readable by group or others; fix: chmod 600 {}",
        credentials_path(dir).display()
    )
}

/// Permission bits of `path`, `None` when it cannot be read or on non-Unix targets.
#[cfg(unix)]
pub fn file_mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o7777)
}

/// Permission bits of `path`, `None` when it cannot be read or on non-Unix targets.
#[cfg(not(unix))]
pub fn file_mode(_path: &Path) -> Option<u32> {
    None
}

/// What `init` did: files it wrote and files it left alone because they already existed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitOutcome {
    pub config_dir: PathBuf,
    pub created: Vec<PathBuf>,
    pub kept: Vec<PathBuf>,
    /// Things the user must fix by hand; `init` never changes what it did not create.
    pub warnings: Vec<String>,
}

/// Creates `dir` (mode 0700 on Unix) and writes `config.toml` and `credentials` (mode 0600),
/// skipping an existing file unless `force`. The templates hold no secret.
pub fn init(dir: &Path, force: bool) -> Result<InitOutcome, String> {
    let existed = dir.exists();
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut warnings = Vec::new();
    if !existed {
        restrict_dir(dir)?;
    } else if file_mode(dir).is_some_and(dir_permissions_too_open) {
        // Never change the mode of a directory we did not create: report it instead. A user who
        // can write there could swap `credentials` or point `base_url` at their own server.
        warnings.push(format!(
            "the config directory {} is writable by group or others, so another local user could replace your credentials or config.toml; fix: chmod 700 {}",
            dir.display(),
            dir.display()
        ));
    }
    let mut created = Vec::new();
    let mut kept = Vec::new();
    for (path, text) in [
        (config_path(dir), CONFIG_TEMPLATE),
        (credentials_path(dir), CREDENTIALS_TEMPLATE),
    ] {
        if path.exists() && !force {
            kept.push(path);
            continue;
        }
        write_private(&path, text)?;
        created.push(path);
    }
    Ok(InitOutcome {
        config_dir: dir.to_path_buf(),
        created,
        kept,
        warnings,
    })
}

#[cfg(unix)]
fn restrict_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("cannot set the permissions of {}: {e}", dir.display()))
}

#[cfg(not(unix))]
fn restrict_dir(_dir: &Path) -> Result<(), String> {
    Ok(())
}

/// Writes `bytes` to `path` through a private temp file in the same directory that is renamed
/// over the target, so a failed or interrupted write never truncates the file that is already
/// there. `write` is the seam tests use to simulate a failing write.
fn write_atomic(
    path: &Path,
    bytes: &[u8],
    write: impl Fn(&mut fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<(), String> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| CREDENTIALS_FILE.to_string());
    // Same directory (so `rename` stays atomic), unique per process, never the target itself.
    let tmp = dir.join(format!("{name}.tmp-{}", std::process::id()));
    let fail = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let result = create_private(&tmp)
        .and_then(|mut f| {
            write(&mut f, bytes)?;
            f.sync_all()?;
            Ok(())
        })
        .and_then(|()| fs::rename(&tmp, path));
    match result {
        Ok(()) => Ok(()),
        Err(e) => {
            // Only the temp file we were about to create or created is removed; the target is
            // never touched.
            let _ = fs::remove_file(&tmp);
            Err(fail(e))
        }
    }
}

/// Creates a brand-new file that only the user can read and write, from the moment it exists.
#[cfg(unix)]
fn create_private(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn create_private(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    write_atomic(path, text.as_bytes(), |f, bytes| f.write_all(bytes))
}

#[derive(Debug, serde::Serialize)]
struct InitJson {
    ok: bool,
    config_dir: Option<String>,
    created: Vec<String>,
    kept: Vec<String>,
    /// Always present: empty when nothing needs a manual fix.
    warnings: Vec<String>,
    error: Option<String>,
}

/// `skillgen init [--force]`: exit 0 ok, 1 I/O failure or no resolvable config directory, 2 is
/// handled by the argument parser. Prints the next steps (edit the credentials file, then
/// `skillgen check --live`).
pub fn run_init(
    force: bool,
    json: bool,
    env: impl Fn(&str) -> Option<String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut rec = InitJson {
        ok: false,
        config_dir: None,
        created: Vec::new(),
        kept: Vec::new(),
        warnings: Vec::new(),
        error: None,
    };
    let mut human = String::new();
    let code = match user_config_dir(&env) {
        None => {
            let line = format!(
                "error: cannot find a config directory: set {CONFIG_DIR_ENV} (for example {CONFIG_DIR_ENV}=~/.config/skillgen) or HOME/APPDATA"
            );
            rec.error = Some(crate::json::strip_error(&line));
            let _ = writeln!(err, "{line}");
            1
        }
        Some(dir) => {
            rec.config_dir = Some(dir.display().to_string());
            match init(&dir, force) {
                Ok(o) => {
                    rec.ok = true;
                    rec.created = o.created.iter().map(|p| p.display().to_string()).collect();
                    rec.kept = o.kept.iter().map(|p| p.display().to_string()).collect();
                    rec.warnings = o.warnings.clone();
                    // Always on stderr: it is advice the user must act on, not command output.
                    for w in &o.warnings {
                        let _ = writeln!(err, "warning: {w}");
                    }
                    for p in &o.created {
                        let _ = writeln!(human, "Created {}", p.display());
                    }
                    for p in &o.kept {
                        let _ = writeln!(human, "Kept {}", p.display());
                    }
                    if !o.kept.is_empty() {
                        let _ = writeln!(
                            human,
                            "Existing files were kept; pass --force to rewrite them."
                        );
                    }
                    let creds = credentials_path(&dir);
                    let _ = writeln!(
                        human,
                        "\nNext steps:\n  1. Edit {} and set LLM_API_KEY (keep it private: chmod 600 {})\n  2. Run `skillgen check --live` to verify it works",
                        creds.display(),
                        creds.display()
                    );
                    0
                }
                Err(e) => {
                    let line = format!("error: {e}");
                    rec.error = Some(crate::json::strip_error(&line));
                    let _ = writeln!(err, "{line}");
                    1
                }
            }
        }
    };
    if json {
        // Everything a human would read goes to stderr in JSON mode.
        let _ = write!(err, "{human}");
        crate::json::emit(out, "init", &rec);
    } else {
        let _ = write!(out, "{human}");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::test_support::one_object;
    use crate::FileConfig;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn paths(v: Option<PathBuf>) -> Option<String> {
        v.map(|p| p.display().to_string())
    }

    // ---- config directory ----

    #[test]
    fn config_dir_prefers_the_explicit_override() {
        let e = env(&[
            (CONFIG_DIR_ENV, "/override"),
            ("XDG_CONFIG_HOME", "/xdg"),
            ("HOME", "/home/u"),
            ("APPDATA", "/appdata"),
            ("USERPROFILE", "/profile"),
        ]);
        assert_eq!(paths(user_config_dir(&e)), Some("/override".into()));
        // A blank override counts as unset.
        let e = env(&[(CONFIG_DIR_ENV, "  "), ("HOME", "/home/u")]);
        assert_eq!(
            paths(user_config_dir(&e)),
            Some(
                Path::new("/home/u")
                    .join(".config/skillgen")
                    .display()
                    .to_string()
            )
        );
    }

    #[test]
    fn config_dir_falls_back_from_xdg_to_home() {
        let e = env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/u")]);
        assert_eq!(
            paths(user_config_dir(&e)),
            Some(Path::new("/xdg").join("skillgen").display().to_string())
        );
        let e = env(&[("XDG_CONFIG_HOME", " "), ("HOME", "/home/u")]);
        assert_eq!(
            paths(user_config_dir(&e)),
            Some(
                Path::new("/home/u")
                    .join(".config")
                    .join("skillgen")
                    .display()
                    .to_string()
            )
        );
    }

    #[test]
    fn config_dir_uses_the_windows_variables_when_home_is_absent() {
        let e = env(&[("APPDATA", "/appdata")]);
        assert_eq!(
            paths(user_config_dir(&e)),
            Some(Path::new("/appdata").join("skillgen").display().to_string())
        );
        let e = env(&[("USERPROFILE", "/profile")]);
        assert_eq!(
            paths(user_config_dir(&e)),
            Some(
                Path::new("/profile")
                    .join("AppData")
                    .join("Roaming")
                    .join("skillgen")
                    .display()
                    .to_string()
            )
        );
    }

    #[test]
    fn config_dir_is_none_when_nothing_usable_is_set() {
        assert_eq!(user_config_dir(env(&[])), None);
        assert_eq!(
            user_config_dir(env(&[
                ("HOME", ""),
                ("XDG_CONFIG_HOME", ""),
                ("APPDATA", " "),
                ("USERPROFILE", ""),
                (CONFIG_DIR_ENV, ""),
            ])),
            None
        );
    }

    fn write_toml(dir: &Path, name: &str, text: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn cwd_toml_wins_whole_file_over_the_user_config() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        let cwd = write_toml(d.path(), "skillgen.toml", "out_dir = \"/cwd/out\"\n");
        write_toml(&cfg, CONFIG_FILE, "model = \"user-model\"\n");
        let c = choose_toml(&cwd, Some(&cfg));
        assert_eq!(c.source, TomlSource::Cwd);
        assert_eq!(c.path.as_deref(), Some(cwd.as_path()));
        let f = FileConfig::load(c.path.as_ref().unwrap()).unwrap();
        assert_eq!(f.out_dir.as_deref(), Some("/cwd/out"));
        assert_eq!(f.model, None, "settings are never merged across files");
        assert_eq!(TomlSource::Cwd.label(), "skillgen.toml");
        assert_eq!(TomlSource::Cwd.json(), "cwd");
    }

    #[test]
    fn user_config_toml_is_used_when_the_cwd_has_none() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        let user = write_toml(&cfg, CONFIG_FILE, "model = \"user-model\"\n");
        let c = choose_toml(&d.path().join("skillgen.toml"), Some(&cfg));
        assert_eq!(c.source, TomlSource::User);
        assert_eq!(c.path.as_deref(), Some(user.as_path()));
        let f = FileConfig::load(c.path.as_ref().unwrap()).unwrap();
        assert_eq!(f.model.as_deref(), Some("user-model"));
        assert_eq!(TomlSource::User.label(), "user config.toml");
        assert_eq!(TomlSource::User.json(), "user");
    }

    #[test]
    fn no_toml_anywhere_means_defaults() {
        let d = tempfile::tempdir().unwrap();
        let c = choose_toml(&d.path().join("skillgen.toml"), Some(&d.path().join("cfg")));
        assert_eq!(
            c,
            TomlChoice {
                source: TomlSource::None,
                path: None
            }
        );
        assert_eq!(c.path, None);
        assert_eq!(TomlSource::None.json(), "none");
        assert_eq!(
            choose_toml(&d.path().join("skillgen.toml"), None).source,
            TomlSource::None
        );
    }

    // ---- lookup order ----

    /// Unique variable names per test: the loaders write real process environment variables.
    struct TempEnv(&'static [&'static str]);

    impl TempEnv {
        fn new(names: &'static [&'static str]) -> Self {
            for n in names {
                std::env::remove_var(n);
            }
            TempEnv(names)
        }
    }

    impl Drop for TempEnv {
        fn drop(&mut self) {
            for n in self.0 {
                std::env::remove_var(n);
            }
        }
    }

    #[test]
    fn shell_wins_then_dotenv_then_credentials() {
        const NAMES: &[&str] = &[
            "SKILLGEN_T11_SHELL_ONLY",
            "SKILLGEN_T11_SHARED",
            "SKILLGEN_T11_CRED_ONLY",
        ];
        let _guard = TempEnv::new(NAMES);
        std::env::set_var("SKILLGEN_T11_SHELL_ONLY", "from-shell");
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        fs::create_dir_all(&cfg).unwrap();
        let dotenv = d.path().join("dotenv-file");
        fs::write(
            &dotenv,
            "SKILLGEN_T11_SHELL_ONLY=from-dotenv\nSKILLGEN_T11_SHARED=from-dotenv\n",
        )
        .unwrap();
        fs::write(
            credentials_path(&cfg),
            "SKILLGEN_T11_SHELL_ONLY=from-credentials\n\
             SKILLGEN_T11_SHARED=from-credentials\n\
             SKILLGEN_T11_CRED_ONLY=from-credentials\n",
        )
        .unwrap();
        load_env_chain(&dotenv, Some(&cfg)).unwrap();
        let get = |k: &str| std::env::var(k).ok();
        assert_eq!(
            get("SKILLGEN_T11_SHELL_ONLY").as_deref(),
            Some("from-shell")
        );
        assert_eq!(get("SKILLGEN_T11_SHARED").as_deref(), Some("from-dotenv"));
        assert_eq!(
            get("SKILLGEN_T11_CRED_ONLY").as_deref(),
            Some("from-credentials")
        );
        assert_eq!(get("SKILLGEN_T11_ABSENT"), None);
        // A missing dotenv file and a missing config dir are not errors.
        let d2 = tempfile::tempdir().unwrap();
        assert_eq!(
            load_env_chain(&d2.path().join("absent"), None),
            Ok(()),
            "no config dir means no credentials file"
        );
    }

    #[test]
    fn malformed_credentials_error_hides_the_line_and_its_value() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(CREDENTIALS_FILE);
        fs::write(&p, "not-a-pair SECRET-LINE-VALUE-123\n").unwrap();
        let e = load_credentials(&p).unwrap_err();
        assert!(e.contains(&p.display().to_string()), "{e}");
        assert!(!e.contains("SECRET-LINE-VALUE-123"), "leaked a value: {e}");
        assert!(!e.contains("not-a-pair"), "quoted the line: {e}");
        assert!(!e.contains("Error parsing"), "leaked the parser text: {e}");

        let absent = d.path().join("no-such-file");
        assert_eq!(load_credentials(&absent), Ok(()));
        fs::write(&p, "LLM_API_KEY=not-a-real-key\n").unwrap();
        assert_eq!(load_credentials(&p), Ok(()));
    }

    // ---- permissions ----

    #[test]
    fn permissions_too_open_flags_group_or_other_bits() {
        for (mode, open) in [
            (0o600, false),
            (0o400, false),
            (0o700, false),
            (0o000, false),
            (0o640, true),
            (0o604, true),
            (0o660, true),
            (0o644, true),
            (0o777, true),
        ] {
            assert_eq!(permissions_too_open(mode), open, "{mode:o}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn file_mode_reads_a_real_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(CREDENTIALS_FILE);
        fs::write(&p, "LLM_API_KEY=not-a-real-key\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        let mode = file_mode(&p).unwrap();
        assert!(permissions_too_open(mode), "{mode:o}");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!permissions_too_open(file_mode(&p).unwrap()));
        assert_eq!(file_mode(&d.path().join("absent")), None);
    }

    // ---- init ----

    #[cfg(unix)]
    #[test]
    fn init_creates_private_files_with_templates_that_hold_no_secrets() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        let o = init(&dir, false).unwrap();
        assert_eq!(o.config_dir, dir);
        assert_eq!(o.created, vec![config_path(&dir), credentials_path(&dir)]);
        assert!(o.kept.is_empty());
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        let mode = fs::metadata(credentials_path(&dir))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            fs::read_to_string(credentials_path(&dir)).unwrap(),
            CREDENTIALS_TEMPLATE
        );
        assert_eq!(
            fs::read_to_string(config_path(&dir)).unwrap(),
            CONFIG_TEMPLATE
        );

        // credentials: only the blank LLM_API_KEY is active; the header says where keys come from
        // and that the file must stay private.
        assert!(CREDENTIALS_TEMPLATE.contains("\nLLM_API_KEY=\n"));
        assert!(CREDENTIALS_TEMPLATE.contains("# TAVILY_API_KEY="));
        assert!(CREDENTIALS_TEMPLATE.contains("# GITHUB_TOKEN="));
        assert!(CREDENTIALS_TEMPLATE.contains("private"));
        for line in CREDENTIALS_TEMPLATE.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            assert!(line.starts_with("LLM_API_KEY="), "active line: {line}");
            assert!(line["LLM_API_KEY=".len()..].trim().is_empty(), "{line}");
        }
        // config.toml: documented keys, all commented out.
        for key in ["out_dir", "model", "base_url", "license", "author"] {
            assert!(CONFIG_TEMPLATE.contains(key), "template lacks {key}");
            assert!(
                CONFIG_TEMPLATE
                    .lines()
                    .any(|l| l.trim_start().starts_with('#') && l.contains(key)),
                "{key} should be documented as a comment"
            );
        }
        for line in CONFIG_TEMPLATE.lines() {
            if line.is_empty() {
                continue;
            }
            assert!(line.starts_with('#'), "active config line: {line}");
        }
        // The provider is documented with every name it accepts.
        assert!(
            CONFIG_TEMPLATE
                .lines()
                .any(|l| l.trim_start().starts_with('#') && l.contains("provider")),
            "provider should be documented as a comment"
        );
        for name in skillgen_llm::PROVIDER_NAMES {
            assert!(
                CONFIG_TEMPLATE.contains(name),
                "template lacks provider {name}"
            );
        }
        assert!(CREDENTIALS_TEMPLATE.contains("# OPENCODE_API_KEY="));
        // No real-looking secrets anywhere.
        for t in [CONFIG_TEMPLATE, CREDENTIALS_TEMPLATE] {
            for needle in ["sk-", "tvly-", "ghp_"] {
                assert!(
                    !t.contains(needle),
                    "template looks like a secret: {needle}"
                );
            }
        }
    }

    #[test]
    fn init_is_idempotent_and_force_rewrites() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        init(&dir, false).unwrap();
        fs::write(credentials_path(&dir), "LLM_API_KEY=user-value\n").unwrap();
        let o = init(&dir, false).unwrap();
        assert!(o.created.is_empty());
        assert_eq!(o.kept, vec![config_path(&dir), credentials_path(&dir)]);
        assert_eq!(
            fs::read_to_string(credentials_path(&dir)).unwrap(),
            "LLM_API_KEY=user-value\n"
        );
        let o = init(&dir, true).unwrap();
        assert_eq!(o.created, vec![config_path(&dir), credentials_path(&dir)]);
        assert!(o.kept.is_empty());
        assert_eq!(
            fs::read_to_string(credentials_path(&dir)).unwrap(),
            CREDENTIALS_TEMPLATE
        );
        assert_eq!(
            fs::read_to_string(config_path(&dir)).unwrap(),
            CONFIG_TEMPLATE
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(credentials_path(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "an overwrite keeps the file private");
        }
    }

    #[test]
    fn run_init_without_a_config_dir_explains_the_override() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_init(false, false, env(&[]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(String::from_utf8(out).unwrap().is_empty());
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains(CONFIG_DIR_ENV), "{err}");
    }

    #[test]
    fn run_init_prints_created_kept_and_the_next_steps() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        let dir_s = dir.display().to_string();
        let e = env(&[(CONFIG_DIR_ENV, &dir_s)]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_init(false, false, &e, &mut out, &mut err);
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains(&format!("Created {}", config_path(&dir).display())),
            "{out}"
        );
        assert!(
            out.contains(&format!("Created {}", credentials_path(&dir).display())),
            "{out}"
        );
        assert!(out.contains("skillgen check --live"), "{out}");
        assert!(out.contains("chmod 600"), "{out}");
        assert_eq!(String::from_utf8(err).unwrap(), "");

        let mut out = Vec::new();
        let code = run_init(false, false, &e, &mut out, &mut Vec::new());
        assert_eq!(code, 0);
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains(&format!("Kept {}", credentials_path(&dir).display())),
            "{out}"
        );
        assert!(!out.contains("Created"), "{out}");
    }

    #[test]
    fn run_init_json_is_one_object_with_the_documented_fields() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        let dir_s = dir.display().to_string();
        let e = env(&[(CONFIG_DIR_ENV, &dir_s)]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_init(false, true, &e, &mut out, &mut err);
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        let out = String::from_utf8(out).unwrap();
        let v = one_object(
            &out,
            "init",
            &["ok", "config_dir", "created", "kept", "warnings", "error"],
        );
        assert_eq!(v["ok"], true);
        assert_eq!(v["config_dir"], dir_s);
        assert_eq!(v["error"], serde_json::Value::Null);
        let created: Vec<&str> = v["created"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        assert_eq!(
            created,
            vec![
                config_path(&dir).display().to_string(),
                credentials_path(&dir).display().to_string()
            ]
        );
        assert_eq!(v["kept"], serde_json::json!([]));
        let err = String::from_utf8(err).unwrap();
        assert!(
            err.contains("Created") && err.contains("skillgen check --live"),
            "human text goes to stderr: {err}"
        );

        // The second run keeps both files; --force rewrites them.
        let mut out = Vec::new();
        run_init(false, true, &e, &mut out, &mut Vec::new());
        let v = one_object(
            &String::from_utf8(out).unwrap(),
            "init",
            &["ok", "config_dir", "created", "kept", "warnings", "error"],
        );
        assert_eq!(v["created"], serde_json::json!([]));
        assert_eq!(v["kept"].as_array().unwrap().len(), 2);
        let mut out = Vec::new();
        run_init(true, true, &e, &mut out, &mut Vec::new());
        let v = one_object(
            &String::from_utf8(out).unwrap(),
            "init",
            &["ok", "config_dir", "created", "kept", "warnings", "error"],
        );
        assert_eq!(v["created"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn run_init_json_reports_a_missing_config_dir() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_init(false, true, env(&[]), &mut out, &mut err);
        assert_eq!(code, 1);
        let out = String::from_utf8(out).unwrap();
        let v = one_object(
            &out,
            "init",
            &["ok", "config_dir", "created", "kept", "warnings", "error"],
        );
        assert_eq!(v["ok"], false);
        assert_eq!(v["config_dir"], serde_json::Value::Null);
        assert!(v["error"].as_str().unwrap().contains(CONFIG_DIR_ENV));
        assert!(String::from_utf8(err).unwrap().contains(CONFIG_DIR_ENV));
    }

    // ---- config directory permissions (A1) ----

    #[test]
    fn dir_permissions_too_open_flags_only_group_or_other_write_bits() {
        // Readable-by-others alone is not a problem for the directory, only writable.
        for (mode, too_open) in [
            (0o700, false),
            (0o750, false),
            (0o755, false),
            (0o500, false),
            (0o600, false),
            (0o770, true),
            (0o777, true),
            (0o702, true),
            (0o757, true),
        ] {
            assert_eq!(dir_permissions_too_open(mode), too_open, "{mode:o}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn init_warns_about_an_existing_unsafe_dir_and_leaves_its_mode_alone() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let o = init(&dir, false).unwrap();
        assert_eq!(o.created.len(), 2, "the missing files are still created");
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o777,
            "init never changes a directory it did not create"
        );
        assert_eq!(o.warnings.len(), 1, "{:?}", o.warnings);
        assert!(
            o.warnings[0].contains(&format!("chmod 700 {}", dir.display())),
            "{}",
            o.warnings[0]
        );

        // A directory init creates itself is 0700 and needs no warning.
        let fresh = d.path().join("fresh");
        let o = init(&fresh, false).unwrap();
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        let mode = fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn run_init_reports_an_unsafe_config_dir_as_a_warning() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let dir_s = dir.display().to_string();
        let e = env(&[(CONFIG_DIR_ENV, &dir_s)]);
        let fix = format!("chmod 700 {dir_s}");

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_init(false, false, &e, &mut out, &mut err);
        assert_eq!(code, 0, "a warning never fails init");
        let out = String::from_utf8(out).unwrap();
        let err = String::from_utf8(err).unwrap();
        assert!(out.contains("Created"), "{out}");
        assert!(err.contains(&fix), "the warning goes to stderr: {err}");
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o777);

        // JSON keeps the schema and every existing key, and adds the warning.
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_init(false, true, &e, &mut out, &mut err);
        assert_eq!(code, 0);
        let out = String::from_utf8(out).unwrap();
        let v = one_object(
            &out,
            "init",
            &["ok", "config_dir", "created", "kept", "warnings", "error"],
        );
        assert_eq!(v["ok"], true);
        let warnings: Vec<&str> = v["warnings"]
            .as_array()
            .expect("a warnings array")
            .iter()
            .map(|w| w.as_str().unwrap())
            .collect();
        assert_eq!(warnings.len(), 1, "{out}");
        assert!(warnings[0].contains(&fix), "{}", warnings[0]);
        assert!(
            String::from_utf8(err).unwrap().contains(&fix),
            "human warning goes to stderr in JSON mode"
        );

        // A safe directory produces an empty array, never a missing key.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        run_init(false, true, &e, &mut out, &mut err);
        let v = one_object(
            &String::from_utf8(out).unwrap(),
            "init",
            &["ok", "config_dir", "created", "kept", "warnings", "error"],
        );
        assert_eq!(v["warnings"], serde_json::json!([]));
    }

    // ---- atomic writes (A2) ----

    #[cfg(unix)]
    #[test]
    fn init_force_is_atomic_and_leaves_no_temp_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        init(&dir, false).unwrap();
        fs::write(credentials_path(&dir), "LLM_API_KEY=fake-value-1234\n").unwrap();

        for _ in 0..2 {
            let o = init(&dir, true).unwrap();
            assert_eq!(o.created, vec![config_path(&dir), credentials_path(&dir)]);
            assert_eq!(
                fs::read_to_string(credentials_path(&dir)).unwrap(),
                CREDENTIALS_TEMPLATE
            );
            let mode = fs::metadata(credentials_path(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            // Only the two documented files remain: the temp file was renamed, not left behind.
            let mut names: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            assert_eq!(
                names,
                vec![CONFIG_FILE.to_string(), CREDENTIALS_FILE.into()]
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_atomic_write_leaves_the_original_file_byte_identical() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("cfg");
        init(&dir, false).unwrap();
        let creds = credentials_path(&dir);
        let original = b"LLM_API_KEY=fake-value-1234\n";
        fs::write(&creds, original).unwrap();

        // An injected failing writer: the temp file is removed and the target keeps its bytes.
        let err = write_atomic(&creds, b"new template\n", |_f, _b| {
            Err(std::io::Error::other("simulated write failure"))
        })
        .unwrap_err();
        assert!(err.contains(&creds.display().to_string()), "{err}");
        assert_eq!(fs::read(&creds).unwrap(), original);
        assert_eq!(mode_of(&creds), 0o600);
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-") || *n == "new template\\n")
            .collect();
        assert!(leftovers.is_empty(), "left behind: {leftovers:?}");

        // The temp file is private from the moment it is created.
        write_atomic(&creds, b"shown to the writer\n", |f, b| {
            let mode = mode_of(
                &creds.with_file_name(format!("{CREDENTIALS_FILE}.tmp-{}", std::process::id())),
            );
            assert_eq!(mode, 0o600, "the temp file starts private");
            f.write_all(b)
        })
        .unwrap();
        assert_eq!(fs::read(&creds).unwrap(), b"shown to the writer\n");

        // A directory squatting on the temp path makes the write fail; the original survives.
        fs::write(&creds, original).unwrap();
        let squatter = dir.join(format!("{CREDENTIALS_FILE}.tmp-{}", std::process::id()));
        fs::create_dir(&squatter).unwrap();
        let err = init(&dir, true).unwrap_err();
        assert!(err.contains(&creds.display().to_string()), "{err}");
        assert_eq!(fs::read(&creds).unwrap(), original);
        assert_eq!(mode_of(&creds), 0o600);
        // Only the blocker the test created itself is still there.
        assert!(squatter.is_dir());
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| {
                n.contains(".tmp-")
                    && *n != format!("{CREDENTIALS_FILE}.tmp-{}", std::process::id())
            })
            .collect();
        assert!(leftovers.is_empty(), "left behind: {leftovers:?}");
    }

    #[cfg(unix)]
    fn mode_of(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn config_dir_is_resolved_once_and_survives_a_later_environment_change() {
        let first = std::env::temp_dir().join("skillgen-once-first");
        let second = std::env::temp_dir().join("skillgen-once-second");
        std::env::set_var("SKILLGEN_CONFIG_DIR", &first);
        assert_eq!(config_dir_once(), Some(first.clone()));
        // A dotenv file loaded afterwards can set the variable in the process environment...
        std::env::set_var("SKILLGEN_CONFIG_DIR", &second);
        // ...but the resolved directory must not move.
        assert_eq!(config_dir_once(), Some(first));
        std::env::remove_var("SKILLGEN_CONFIG_DIR");
    }
}

#[cfg(test)]
mod web_writer_tests {
    use super::*;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn set_credential_creates_a_private_file_from_the_template() {
        let d = tempfile::tempdir().unwrap();
        let path = credentials_path(d.path());
        set_credential(&path, "LLM_API_KEY", Some("fake-key-1")).unwrap();
        let text = read(&path);
        assert!(text.contains("LLM_API_KEY=fake-key-1"), "{text}");
        // The template's comments survive and the other keys stay commented out.
        assert!(text.contains("# OPENCODE_API_KEY="));
        assert!(text.contains("# skillgen secrets for this machine"));
        #[cfg(unix)]
        assert_eq!(file_mode(&path).map(|m| m & 0o777), Some(0o600));
        // The atomic writer leaves no temp file behind.
        let leftovers: Vec<_> = fs::read_dir(d.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "temp file left behind");
    }

    #[test]
    fn set_credential_replaces_one_line_and_keeps_everything_else() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("credentials");
        fs::write(
            &path,
            "# header comment\nLLM_API_KEY=old-value\nTAVILY_API_KEY=tvly-keep\n# trailing\n",
        )
        .unwrap();
        set_credential(&path, "LLM_API_KEY", Some("new-value")).unwrap();
        let text = read(&path);
        assert_eq!(
            text,
            "# header comment\nLLM_API_KEY=new-value\nTAVILY_API_KEY=tvly-keep\n# trailing\n"
        );
        assert_eq!(text.matches("LLM_API_KEY=").count(), 1);

        // A blank-line-free file still keeps its shape and gains a newline.
        fs::write(&path, "LLM_API_KEY=old-value").unwrap();
        set_credential(&path, "GITHUB_TOKEN", Some("gh-fake")).unwrap();
        assert_eq!(read(&path), "LLM_API_KEY=old-value\nGITHUB_TOKEN=gh-fake\n");
    }

    #[test]
    fn removing_a_credential_drops_only_its_active_line() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("credentials");
        fs::write(
            &path,
            "# keep\nLLM_API_KEY=fake\n# TAVILY_API_KEY=\nTAVILY_API_KEY=tvly-fake\n",
        )
        .unwrap();
        set_credential(&path, "LLM_API_KEY", None).unwrap();
        let text = read(&path);
        assert!(!text.contains("LLM_API_KEY=fake"));
        assert!(text.contains("# TAVILY_API_KEY="));
        assert!(text.contains("TAVILY_API_KEY=tvly-fake"));
        assert!(text.contains("# keep"));
        // Removing a name that is not there is a no-op.
        set_credential(&path, "GITHUB_TOKEN", None).unwrap();
        assert_eq!(read(&path), text);
    }

    #[test]
    fn write_config_atomic_replaces_the_file_and_never_echoes_a_secret() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.toml");
        write_config_atomic(&path, "model = \"m\"\n").unwrap();
        assert_eq!(read(&path), "model = \"m\"\n");
        write_config_atomic(&path, "model = \"n\"\n").unwrap();
        assert_eq!(read(&path), "model = \"n\"\n");
        assert!(!read(&path).contains("api_key"));
    }
}
