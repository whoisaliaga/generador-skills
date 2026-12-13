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
# LLM_API_KEY    (required)  API key from your LLM API gateway account.
# TAVILY_API_KEY (optional)  from your Tavily account; enables the web search fallback.
# GITHUB_TOKEN   (optional)  personal access token; only raises the GitHub API rate limit.

LLM_API_KEY=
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

/// True when group or others have any permission bit. A credentials file (`mode & 0o077 != 0`)
/// is readable by other users and `skillgen check` reports it.
pub fn permissions_too_open(mode: u32) -> bool {
    mode & 0o077 != 0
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
}

/// Creates `dir` (mode 0700 on Unix) and writes `config.toml` and `credentials` (mode 0600),
/// skipping an existing file unless `force`. The templates hold no secret.
pub fn init(dir: &Path, force: bool) -> Result<InitOutcome, String> {
    let existed = dir.exists();
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if !existed {
        restrict_dir(dir)?;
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

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    // The umask can only clear bits, but a file that already existed keeps its old mode.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("cannot set the permissions of {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[derive(Debug, serde::Serialize)]
struct InitJson {
    ok: bool,
    config_dir: Option<String>,
    created: Vec<String>,
    kept: Vec<String>,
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
            &["ok", "config_dir", "created", "kept", "error"],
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
            &["ok", "config_dir", "created", "kept", "error"],
        );
        assert_eq!(v["created"], serde_json::json!([]));
        assert_eq!(v["kept"].as_array().unwrap().len(), 2);
        let mut out = Vec::new();
        run_init(true, true, &e, &mut out, &mut Vec::new());
        let v = one_object(
            &String::from_utf8(out).unwrap(),
            "init",
            &["ok", "config_dir", "created", "kept", "error"],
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
            &["ok", "config_dir", "created", "kept", "error"],
        );
        assert_eq!(v["ok"], false);
        assert_eq!(v["config_dir"], serde_json::Value::Null);
        assert!(v["error"].as_str().unwrap().contains(CONFIG_DIR_ENV));
        assert!(String::from_utf8(err).unwrap().contains(CONFIG_DIR_ENV));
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
