//! Secret metadata, validation and the two secret endpoints. Values are never stored in a struct
//! here, never returned and never logged; only `set`/`unset`, origin and length are reported.
use crate::web::http::ApiError;
use crate::web::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skillgen_llm::Provider;

/// Longest accepted secret value.
pub const MAX_SECRET_LEN: usize = 512;

/// One whitelisted secret name with the explanation text the terminal wizard will reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretInfo {
    pub name: &'static str,
    pub label: &'static str,
    pub purpose: &'static str,
    pub get_it: &'static str,
}

/// The only four names `PUT`/`DELETE /api/secrets/{name}` accept, always listed by
/// `GET /api/status`.
pub const SECRETS: [SecretInfo; 4] = [
    SecretInfo {
        name: "LLM_API_KEY",
        label: "AI key",
        purpose: "Lets skillgen ask an AI to write and revise skills.",
        get_it: "From your AI gateway's dashboard (llmapi.ai or your own gateway).",
    },
    SecretInfo {
        name: "OPENCODE_API_KEY",
        label: "OpenCode Go key",
        purpose: "Lets skillgen ask OpenCode Go when that provider is selected.",
        get_it: "From your OpenCode Go account; the key starts with oc_sk_.",
    },
    SecretInfo {
        name: "TAVILY_API_KEY",
        label: "Tavily key",
        purpose: "Searches the web in update mode and for the market topics a skill is missing.",
        get_it: "From your Tavily account dashboard.",
    },
    SecretInfo {
        name: "GITHUB_TOKEN",
        label: "GitHub token",
        purpose: "Only raises the GitHub API rate limit when release versions are checked.",
        get_it: "From GitHub: Settings > Developer settings > Personal access tokens.",
    },
];

/// One AI provider with the plain-language explanation shared by the web UI and the wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderInfo {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: &'static str,
    pub needs_key: Option<&'static str>,
    pub explain: &'static str,
}

pub const PROVIDERS: [ProviderInfo; 5] = [
    ProviderInfo {
        name: "llmapi",
        label: "LLM API gateway",
        kind: "http",
        needs_key: Some("LLM_API_KEY"),
        explain: "An OpenAI-compatible gateway; you pay per use with an API key.",
    },
    ProviderInfo {
        name: "openai-compatible",
        label: "Your own OpenAI-compatible endpoint",
        kind: "http",
        needs_key: Some("LLM_API_KEY"),
        explain: "Any OpenAI-compatible server you point skillgen at with base_url.",
    },
    ProviderInfo {
        name: "opencode-go",
        label: "OpenCode Go",
        kind: "http",
        needs_key: Some("OPENCODE_API_KEY"),
        explain: "OpenCode Go's own endpoint; needs an oc_sk_ key from that account.",
    },
    ProviderInfo {
        name: "claude-cli",
        label: "Claude subscription (Claude Code)",
        kind: "cli",
        needs_key: None,
        explain: "Runs your own installed Claude Code with your own login. skillgen never reads or stores your credentials.",
    },
    ProviderInfo {
        name: "codex-cli",
        label: "ChatGPT subscription (Codex CLI)",
        kind: "cli",
        needs_key: None,
        explain: "Runs your own installed Codex CLI with your own login. skillgen never reads or stores your credentials.",
    },
];

pub fn info(name: &str) -> Option<&'static SecretInfo> {
    SECRETS.iter().find(|s| s.name == name)
}

/// Required only for the provider that uses it; the CLI providers need no key.
pub fn is_required(name: &str, provider: Option<Provider>) -> bool {
    match provider {
        Some(Provider::OpenCodeGo) => name == "OPENCODE_API_KEY",
        Some(p) if p.is_cli() => false,
        _ => name == "LLM_API_KEY",
    }
}

/// Trim then validate: not empty, at most 512 characters, no whitespace inside, no quotes and no
/// line break. The returned message never repeats the value.
pub fn validate_value(raw: &str) -> Result<String, ApiError> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(ApiError::bad_request("the secret value must not be empty"));
    }
    if value.chars().count() > MAX_SECRET_LEN {
        return Err(ApiError::bad_request(format!(
            "the secret value must be at most {MAX_SECRET_LEN} characters"
        )));
    }
    if value.contains(['\n', '\r']) {
        return Err(ApiError::bad_request(
            "the secret value must not contain a line break",
        ));
    }
    if value.contains([' ', '\t']) {
        return Err(ApiError::bad_request(
            "the secret value must not contain whitespace",
        ));
    }
    if value.contains(['"', '\'']) {
        return Err(ApiError::bad_request(
            "the secret value must not contain quotes",
        ));
    }
    Ok(value.to_string())
}

/// One entry of `GET /api/status.secrets`. Holds no part of the value.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SecretStatus {
    pub name: &'static str,
    pub label: &'static str,
    pub required: bool,
    pub status: &'static str,
    pub origin: &'static str,
    pub length: usize,
    pub problems: Vec<&'static str>,
    pub purpose: &'static str,
    pub get_it: &'static str,
}

/// Build the four statuses from the same `check` logic the CLI uses (`key_status`).
pub fn statuses(env: &crate::check::Env, provider: Option<Provider>) -> Vec<SecretStatus> {
    SECRETS
        .iter()
        .map(|info| {
            let required = is_required(info.name, provider);
            let key = crate::check::key_status(info.name, env, required);
            let mut problems: Vec<&'static str> =
                key.problems.iter().map(|p| p.message()).collect();
            if key.required && key.origin == crate::check::Origin::Unset {
                problems.push(crate::check::REQUIRED_UNSET);
            }
            SecretStatus {
                name: info.name,
                label: info.label,
                required,
                status: if key.origin == crate::check::Origin::Unset {
                    "unset"
                } else {
                    "set"
                },
                origin: key.origin.json(),
                length: key.len,
                problems,
                purpose: info.purpose,
                get_it: info.get_it,
            }
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretBody {
    pub value: String,
}

fn credentials_path(app: &AppState) -> Result<std::path::PathBuf, ApiError> {
    app.config_dir
        .as_ref()
        .map(|d| crate::userconfig::credentials_path(d))
        .ok_or_else(|| {
            ApiError::internal(
                "cannot find a config directory: set SKILLGEN_CONFIG_DIR or HOME/APPDATA",
            )
        })
}

/// `PUT /api/secrets/{name}`: whitelist, validate, write atomically (0600) and update the process
/// environment so the next job sees it. The response carries only the name and the length.
pub fn put(app: &AppState, name: &str, body: SecretBody) -> Result<Value, ApiError> {
    let info = info(name).ok_or_else(|| {
        ApiError::bad_request(format!(
            "unknown secret name; use one of {}",
            SECRETS
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })?;
    let value = validate_value(&body.value)?;
    let path = credentials_path(app)?;
    let len = value.chars().count();
    crate::userconfig::set_credential(&path, info.name, Some(&value))
        .map_err(ApiError::internal)?;
    (app.env.set)(info.name, &value);
    Ok(json!({ "name": info.name, "status": "set", "length": len }))
}

/// `DELETE /api/secrets/{name}`: remove the line and the process variable.
pub fn delete(app: &AppState, name: &str) -> Result<Value, ApiError> {
    let info = info(name).ok_or_else(|| ApiError::bad_request("unknown secret name"))?;
    let path = credentials_path(app)?;
    crate::userconfig::set_credential(&path, info.name, None).map_err(ApiError::internal)?;
    (app.env.remove)(info.name);
    Ok(json!({ "name": info.name, "status": "unset" }))
}
