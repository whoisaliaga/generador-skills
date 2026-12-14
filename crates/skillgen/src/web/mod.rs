//! `skillgen serve` (S21): a local web interface for the same engines the CLI and TUI use.
//!
//! The contract is `docs/web-api.md`; the security model there (127.0.0.1 only, per-run token,
//! Host/Origin allow-list, no CORS, strict CSP, no-store on `/api`) is implemented here. This
//! module tree is glue only: creation, linting, saving, the update pipeline, guided creation,
//! topics and staleness all come from the existing crates.
use crate::FileConfig;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub mod assets;
pub mod bridge;
pub mod create;
pub mod engine;
pub mod http;
pub mod jobs;
pub mod router;
pub mod secrets;
pub mod server;
pub mod skills;
pub mod status;
pub mod token;

pub use engine::{EngineError, Engines};
pub use http::{ApiError, HttpRequest, HttpResponse};
pub use server::serve;

/// How long a completed job is kept for polling.
pub const JOB_RETENTION_SECS: u64 = 600;
/// How long the server waits without an authenticated request before exiting.
pub const IDLE_TIMEOUT_SECS: u64 = 1800;
/// Default port; a busy port falls back to a random free one.
pub const DEFAULT_PORT: u16 = 4747;

/// A value lookup over the process environment.
pub type EnvLookup = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
/// Sets one environment variable (a secret written from the web app).
pub type EnvSetter = Box<dyn Fn(&str, &str) + Send + Sync>;
/// Removes one environment variable.
pub type EnvRemover = Box<dyn Fn(&str) + Send + Sync>;

/// Environment as the server sees it: the shell snapshot, the dotenv snapshot, the current value
/// (after the credentials file was loaded and after any secret the web app wrote), and the two
/// writers used when a secret is set or removed.
pub struct EnvView {
    pub shell: HashMap<String, String>,
    pub dotenv: HashMap<String, String>,
    pub all: EnvLookup,
    pub set: EnvSetter,
    pub remove: EnvRemover,
    /// `PATH` used to look for the CLI provider binaries; `None` when unknown.
    pub path_env: Option<String>,
}

impl std::fmt::Debug for EnvView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Only names are printed: a value could be a secret.
        f.debug_struct("EnvView")
            .field("shell_keys", &self.shell.len())
            .field("dotenv_keys", &self.dotenv.len())
            .finish()
    }
}

/// A snapshot of the process environment, values included; used only to derive origins and the
/// current values. It is never serialized.
pub fn snapshot_env() -> HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// The real environment: origins come from the two snapshots taken while the config chain loaded,
/// and values are read live from the process so a secret set from the web app is visible at once.
pub fn process_env(shell: HashMap<String, String>, dotenv: HashMap<String, String>) -> EnvView {
    EnvView {
        shell,
        dotenv,
        all: Box::new(|k| std::env::var(k).ok()),
        set: Box::new(|k, v| std::env::set_var(k, v)),
        remove: Box::new(|k| std::env::remove_var(k)),
        path_env: std::env::var("PATH").ok(),
    }
}

/// One stored update analysis, kept server-side so `POST /api/update/apply` can only apply what
/// the server itself analysed.
#[derive(Debug)]
pub struct Analysis {
    pub name: String,
    pub file_hash: String,
    pub items: Vec<(String, skillgen_update::UpdateItem)>,
    pub created_at: u64,
}

/// Everything one request needs. Injected fakes replace the AI, the sources and the web search in
/// tests; nothing here reads the network on its own.
pub struct AppState {
    pub token: String,
    pub port: u16,
    pub out_dir: PathBuf,
    pub config_dir: Option<PathBuf>,
    /// The settings file a `PUT /api/settings` writes (project file when it exists, else user).
    pub settings_path: PathBuf,
    pub cache_dir: PathBuf,
    pub file: Arc<Mutex<FileConfig>>,
    pub env: EnvView,
    pub engines: Engines,
    pub jobs: jobs::Jobs,
    pub analyses: Mutex<HashMap<String, Analysis>>,
    pub clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

impl AppState {
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    pub fn file(&self) -> FileConfig {
        self.file.lock().map(|f| f.clone()).unwrap_or_default()
    }
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("port", &self.port)
            .field("out_dir", &self.out_dir)
            .field("config_dir", &self.config_dir)
            .field("cache_dir", &self.cache_dir)
            .finish()
    }
}

/// The cache directory for staleness data: `SKILLGEN_CACHE_DIR`, then
/// `$XDG_CACHE_HOME/skillgen`, then `$HOME/.cache/skillgen`, then `%LOCALAPPDATA%\skillgen`, then
/// `%USERPROFILE%\AppData\Local\skillgen`.
pub fn cache_dir(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let non_blank = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    let join = |base: String, rest: &[&str]| {
        let mut p = PathBuf::from(base);
        for part in rest {
            p.push(part);
        }
        p
    };
    if let Some(d) = non_blank("SKILLGEN_CACHE_DIR") {
        return Some(PathBuf::from(d));
    }
    if let Some(d) = non_blank("XDG_CACHE_HOME") {
        return Some(join(d, &["skillgen"]));
    }
    if let Some(h) = non_blank("HOME") {
        return Some(join(h, &[".cache", "skillgen"]));
    }
    if let Some(d) = non_blank("LOCALAPPDATA") {
        return Some(join(d, &["skillgen"]));
    }
    if let Some(u) = non_blank("USERPROFILE") {
        return Some(join(u, &["AppData", "Local", "skillgen"]));
    }
    None
}

/// `true` when `path` is inside `root` after both are resolved: the check that stops a symlink
/// from pointing outside the configured skills folder.
pub fn inside(root: &Path, path: &Path) -> bool {
    let resolved_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    resolved != resolved_root && resolved.starts_with(&resolved_root)
}

/// Shared, thread-safe application state.
pub type SharedState = Arc<AppState>;

/// Serialize the success envelope.
pub fn ok_data(data: Value) -> Value {
    serde_json::json!({ "ok": true, "data": data })
}

#[cfg(test)]
mod tests;
