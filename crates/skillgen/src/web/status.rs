//! `GET /api/status`, `POST /api/check/live` and `PUT /api/settings`. All of them reuse the
//! `check` module and the user config writer; none of them ever holds a secret value.
use crate::check::{self, Dotenv, Endpoints, Files};
use crate::web::http::ApiError;
use crate::web::secrets::{self, ProviderInfo, PROVIDERS};
use crate::web::AppState;
use serde::Deserialize;
use serde_json::{json, Value};
use skillgen_llm::Provider;
use std::path::Path;

/// Normalize the descriptive source labels of `check` to the contract's `default|env|toml`.
fn source_kind(label: &str) -> &'static str {
    if label == "default" || label.starts_with("default (") {
        "default"
    } else if label.starts_with("env ") {
        "env"
    } else if label.is_empty() {
        "default"
    } else {
        "toml"
    }
}

fn provider_json(info: &ProviderInfo) -> Value {
    json!({
        "name": info.name,
        "label": info.label,
        "kind": info.kind,
        "needs_key": info.needs_key,
        "explain": info.explain,
    })
}

fn settings_json(
    app: &AppState,
    file: &crate::FileConfig,
    env: &check::Env,
    provider: Provider,
) -> Value {
    let settings = check::settings_for(provider, file, env, "config.toml");
    let pick = |name: &str| {
        settings
            .iter()
            .find(|s| s.name == name)
            .map(|s| json!({ "value": s.value, "source": source_kind(&s.source) }))
            .unwrap_or_else(|| json!({ "value": "", "source": "default" }))
    };
    json!({
        "config_dir": app
            .config_dir
            .as_ref()
            .map(|d| json!(d.display().to_string()))
            .unwrap_or(Value::Null),
        "out_dir": pick("out_dir"),
        "model": pick("model"),
        "base_url": pick("base_url"),
    })
}

/// The permission problems `skillgen check` reports for the config directory this server actually
/// uses: the same Unix predicates (`dir_permissions_too_open`, `permissions_too_open`) and the same
/// message text (shared with `check`), each with a stable `code`. `check` reports nothing on
/// Windows and neither does this. No secret value is ever read or returned.
fn permission_problems(app: &AppState) -> Vec<Value> {
    let mut problems = Vec::new();
    let Some(dir) = app.config_dir.as_deref() else {
        return problems;
    };
    if crate::userconfig::file_mode(dir).is_some_and(crate::userconfig::dir_permissions_too_open) {
        problems.push(json!({
            "code": "config-dir-writable",
            "message": crate::userconfig::config_dir_writable_problem(dir),
        }));
    }
    let credentials = crate::userconfig::credentials_path(dir);
    if crate::userconfig::file_mode(&credentials)
        .is_some_and(crate::userconfig::permissions_too_open)
    {
        problems.push(json!({
            "code": "credentials-readable",
            "message": crate::userconfig::credentials_readable_problem(dir),
        }));
    }
    problems
}

/// `GET /api/status`: version, provider, every provider with its explanation, the four secret
/// statuses (no values) and the effective settings.
pub fn status(app: &AppState) -> Result<Value, ApiError> {
    let file = app.file();
    let shell = |k: &str| app.env.shell.get(k).cloned();
    let dotenv = |k: &str| app.env.dotenv.get(k).cloned();
    let all = |k: &str| (app.env.all)(k);
    let env = check::Env {
        shell: &shell,
        dotenv: &dotenv,
        all: &all,
    };
    let provider = check::provider_status(&file, &env, "config.toml", app.env.path_env.as_deref());
    let active = provider.known.unwrap_or(Provider::LlmApi);
    let keys = secrets::statuses(&env, provider.known);
    let problem_list = permission_problems(app);
    let mut problems = keys
        .iter()
        .map(|k| k.problems.len() + usize::from(k.required && k.status == "unset"))
        .sum::<usize>()
        + check::provider_problems(&provider)
        + problem_list.len();
    if provider.known.is_none() {
        problems += 1;
    }
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "provider": {
            "name": provider.name,
            "source": source_kind(&provider.source),
            "requires_key": provider.requires_key,
            "binary_found": provider.binary_found,
            "logged_in": provider.logged_in,
            "notice": Value::Null,
        },
        "providers": PROVIDERS.iter().map(provider_json).collect::<Vec<_>>(),
        "secrets": keys,
        "settings": settings_json(app, &file, &env, active),
        "problem_list": problem_list,
        "problems": problems,
    }))
}

/// `POST /api/check/live`: the same live key checks as `skillgen check --live`. Tavily's check
/// spends one credit; the app must warn before calling.
pub fn check_live(app: &AppState) -> Result<Value, ApiError> {
    let file = app.file();
    let shell = |k: &str| app.env.shell.get(k).cloned();
    let dotenv = |k: &str| app.env.dotenv.get(k).cloned();
    let all = |k: &str| (app.env.all)(k);
    let env = check::Env {
        shell: &shell,
        dotenv: &dotenv,
        all: &all,
    };
    // The same settings file the rest of the server uses, so the live check hits the effective
    // base URL and reads the effective provider.
    let files = Files {
        dotenv: Dotenv::NotFound,
        config_dir: app.config_dir.clone(),
        cwd_toml: Some(app.settings_path.clone()),
        ..Default::default()
    };
    let report = check::build_report(&env, files);
    let _ = file;
    let results = check::run_live(&report, &all, &Endpoints::default());
    let services: Vec<Value> = results
        .iter()
        .map(|r| {
            json!({
                "service": r.service,
                "ok": r.outcome == check::Live::Ok,
                "detail": check::live_detail(r.outcome),
            })
        })
        .collect();
    Ok(json!({ "services": services }))
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SettingsBody {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub out_dir: Option<String>,
}

/// `PUT /api/settings`: validate the provider, merge the given keys into the effective settings
/// file and write it atomically. Response is the `settings` object plus `provider`.
pub fn put_settings(app: &AppState, body: SettingsBody) -> Result<Value, ApiError> {
    if let Some(provider) = &body.provider {
        Provider::parse(provider).map_err(|e| ApiError::bad_request(e.to_string()))?;
    }
    let path = &app.settings_path;
    let mut table = read_table(path)?;
    for (key, value) in [
        ("provider", &body.provider),
        ("model", &body.model),
        ("base_url", &body.base_url),
        ("out_dir", &body.out_dir),
    ] {
        match value {
            Some(v) if v.trim().is_empty() => {
                table.remove(key);
            }
            Some(v) => {
                table.insert(key.to_string(), toml::Value::String(v.trim().to_string()));
            }
            None => {}
        }
    }
    let text = toml::to_string(&table)
        .map_err(|e| ApiError::internal(format!("cannot serialize the settings: {e}")))?;
    crate::userconfig::write_config_atomic(path, &text).map_err(ApiError::internal)?;
    let file = crate::FileConfig::load(path)
        .map_err(|e| ApiError::internal(format!("cannot reload the settings: {e}")))?;
    if let Ok(mut current) = app.file.lock() {
        *current = file.clone();
    }
    let shell = |k: &str| app.env.shell.get(k).cloned();
    let dotenv = |k: &str| app.env.dotenv.get(k).cloned();
    let all = |k: &str| (app.env.all)(k);
    let env = check::Env {
        shell: &shell,
        dotenv: &dotenv,
        all: &all,
    };
    let provider = crate::web::engine::active_provider(&file).unwrap_or(Provider::LlmApi);
    let mut settings = settings_json(app, &file, &env, provider);
    settings["provider"] = json!({
        "name": provider.name(),
        "source": "toml",
        "requires_key": provider.requires_key(),
        "binary_found": Value::Null,
        "logged_in": Value::Null,
        "notice": Value::Null,
    });
    Ok(settings)
}

fn read_table(path: &Path) -> Result<toml::Table, ApiError> {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .parse::<toml::Table>()
            .map_err(|e| ApiError::internal(format!("cannot update {}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(ApiError::internal(format!(
            "cannot read {}: {e}",
            path.display()
        ))),
    }
}
