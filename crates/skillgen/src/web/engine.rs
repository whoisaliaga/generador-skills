//! The AI, registry and web-search seams. Production wires the real engines; tests inject fakes,
//! so no test touches the network or a real `claude`/`codex` binary.
use skillgen_llm::{chat, Config, LlmError, Provider};
use skillgen_research::{
    CratesIo, EndOfLife, GitHubReleases, Npm, PyPi, Source, Tavily, WebSearch,
};
use std::sync::{Arc, Mutex};

use crate::web::http::ApiError;
use crate::FileConfig;

/// Why an engine call failed, already classified for the API contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// Missing key or provider configuration: `503 not_configured`.
    NotConfigured(String),
    /// The provider answered badly, refused the key or could not be reached: `502 provider_error`.
    Provider(String),
    /// A local failure that is not the provider's fault: `500 internal`.
    Other(String),
}

impl EngineError {
    pub fn message(&self) -> &str {
        match self {
            EngineError::NotConfigured(m) | EngineError::Provider(m) | EngineError::Other(m) => m,
        }
    }

    pub fn into_api(self) -> ApiError {
        match self {
            EngineError::NotConfigured(m) => ApiError::not_configured(m),
            EngineError::Provider(m) => ApiError::provider_error(m),
            EngineError::Other(m) => ApiError::internal(m),
        }
    }
}

pub type AskFn = Box<dyn Fn(&str, &str) -> Result<String, EngineError> + Send + Sync>;
pub type SourcesFn = Box<dyn Fn() -> Vec<Box<dyn Source>> + Send + Sync>;
pub type SearchFn = Box<dyn Fn() -> Option<Box<dyn WebSearch>> + Send + Sync>;

/// The three seams every job goes through.
pub struct Engines {
    pub ask: AskFn,
    pub sources: SourcesFn,
    pub search: SearchFn,
}

impl std::fmt::Debug for Engines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engines")
    }
}

/// The real LLM asker: the settings snapshot is re-read on every call so a `PUT /api/settings`
/// takes effect without a restart. The key still comes from the environment only.
pub fn real_ask(file: Arc<Mutex<FileConfig>>) -> AskFn {
    Box::new(move |system, user| {
        let file = file.lock().map(|f| f.clone()).unwrap_or_default();
        let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok())).map_err(
            |e| match e {
                LlmError::MissingKey
                | LlmError::MissingKeyVar(_)
                | LlmError::MissingBaseUrl
                | LlmError::UnknownProvider(_)
                | LlmError::MissingProgram { .. } => EngineError::NotConfigured(e.to_string()),
                LlmError::Io(m) => EngineError::Other(m),
                other => EngineError::Provider(other.to_string()),
            },
        )?;
        chat(&cfg, system, user)
            .map(|r| r.content)
            .map_err(|e| match e {
                LlmError::Io(m) => EngineError::Other(m),
                other => EngineError::Provider(other.to_string()),
            })
    })
}

/// The real registry sources, built per call so a token set from the web app is picked up.
pub fn real_sources() -> SourcesFn {
    Box::new(|| {
        let token = std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|t| !t.trim().is_empty());
        vec![
            Box::new(CratesIo::new()),
            Box::new(Npm::new()),
            Box::new(PyPi::new()),
            Box::new(EndOfLife::new()),
            Box::new(GitHubReleases::new(token)),
        ]
    })
}

/// Tavily web search when `TAVILY_API_KEY` is set; the key is read at call time.
pub fn real_search() -> SearchFn {
    Box::new(|| {
        std::env::var("TAVILY_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .map(|k| Box::new(Tavily::new(k)) as Box<dyn WebSearch>)
    })
}

/// The production seam bundle.
pub fn real_engines(file: Arc<Mutex<FileConfig>>) -> Engines {
    Engines {
        ask: real_ask(file),
        sources: real_sources(),
        search: real_search(),
    }
}

/// The provider named in the settings snapshot, defaulting to `llmapi`; `None` when unknown.
pub fn active_provider(file: &FileConfig) -> Option<Provider> {
    match file.provider.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => Provider::parse(name).ok(),
        _ => Some(Provider::LlmApi),
    }
}

/// Whether the active provider needs a key before any job can run.
pub fn needs_key(file: &FileConfig) -> bool {
    active_provider(file)
        .map(Provider::requires_key)
        .unwrap_or(false)
}
