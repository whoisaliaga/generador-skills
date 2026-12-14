//! Skill endpoints: listing, reading, saving, staleness and the update pipeline. Every file
//! operation is confined to the configured skills folder and every name goes through
//! `skillgen_core::validate_name`.
use crate::json;
use crate::web::http::ApiError;
use crate::web::{inside, AppState};
use serde::Deserialize;
use serde_json::{json, Value};
use skillgen_core::{lint, validate_name, Skill, SkillError};
use skillgen_export::{list_skills, load_skill, save_text};
use skillgen_update::patch::DiffLine;
use skillgen_update::stale::{content_hash, SkillStatus, StaleCache, DEFAULT_INTERVAL_SECS};
use skillgen_update::{suggest_topics, UpdateItem, Verdict};
use std::path::{Path, PathBuf};

/// Resolve `<out_dir>/<name>` and reject anything that leaves the skills folder, including a
/// symlink that points outside it.
pub fn skill_dir(app: &AppState, name: &str) -> Result<PathBuf, ApiError> {
    validate_name(name).map_err(|e: SkillError| ApiError::bad_request(e.to_string()))?;
    let root = &app.out_dir;
    let dir = root.join(name);
    if dir.exists() && !inside(root, &dir) {
        return Err(ApiError::bad_request(
            "the skill folder resolves outside the configured skills folder",
        ));
    }
    Ok(dir)
}

pub fn skill_file(app: &AppState, name: &str) -> Result<PathBuf, ApiError> {
    Ok(skill_dir(app, name)?.join("SKILL.md"))
}

fn load(app: &AppState, name: &str) -> Result<(Skill, String, PathBuf), ApiError> {
    let path = skill_file(app, name)?;
    if !path.is_file() {
        return Err(ApiError::not_found(format!(
            "skill `{name}` does not exist"
        )));
    }
    let (skill, raw) =
        load_skill(&path).map_err(|e| ApiError::internal(format!("cannot read the skill: {e}")))?;
    Ok((skill, raw, path))
}

fn stale_state(app: &AppState, skill_path: &Path, name: &str) -> Value {
    let cache = StaleCache::new(&app.cache_dir);
    match cache.load(skill_path) {
        Ok(Some(entry)) => {
            let outdated: Vec<Value> = entry
                .last_outdated
                .iter()
                .map(|c| {
                    json!({
                        "subject": c.subject,
                        "registry": c.registry,
                        "stated": c.stated,
                        "latest": c.latest,
                        "source_url": c.source_url,
                    })
                })
                .collect();
            let state = if outdated.is_empty() {
                "current"
            } else {
                "outdated"
            };
            json!({
                "name": name,
                "state": state,
                "checked_at": entry.checked_at,
                "outdated": outdated,
            })
        }
        Ok(None) => json!({ "name": name, "state": "unknown", "checked_at": null, "outdated": [] }),
        Err(_) => json!({ "name": name, "state": "error", "checked_at": null, "outdated": [] }),
    }
}

/// `GET /api/skills`: every installed skill with its lint summary and cached staleness. Never
/// calls an AI or the network.
pub fn list(app: &AppState) -> Result<Value, ApiError> {
    let paths = list_skills(&app.out_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let mut out = Vec::new();
    for path in paths {
        let raw = std::fs::read_to_string(&path).unwrap_or_default();
        let folder = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let parsed = Skill::parse(&raw).ok();
        let name = parsed.as_ref().map(|s| s.name.clone()).unwrap_or(folder);
        let description = parsed
            .as_ref()
            .map(|s| s.description.clone())
            .unwrap_or_default();
        let findings = lint(&raw, Some(&name));
        let summary = json::lint_summary(&findings, &raw);
        let stale = stale_state(app, &path, &name);
        out.push(json!({
            "name": name,
            "description": description,
            "lint": { "errors": summary.errors, "warnings": summary.warnings, "tokens": summary.tokens },
            "stale": stale,
        }));
    }
    Ok(Value::Array(out))
}

/// `GET /api/skills/{name}`: raw text plus the full lint report.
pub fn get(app: &AppState, name: &str) -> Result<Value, ApiError> {
    let (_skill, raw, path) = load(app, name)?;
    let findings = lint(&raw, Some(name));
    let summary = json::lint_summary(&findings, &raw);
    Ok(json!({
        "name": name,
        "path": path.display().to_string(),
        "raw": raw,
        "lint": summary,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveBody {
    pub name: String,
    pub raw: String,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub confirm_errors: bool,
}

/// `POST /api/skills`: 409 when it exists and `overwrite` is false, 422 with the lint object in
/// `error.details` when lint has errors and `confirm_errors` is false, else writes atomically.
pub fn save(app: &AppState, body: SaveBody) -> Result<Value, ApiError> {
    validate_name(&body.name).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let findings = lint(&body.raw, Some(&body.name));
    let summary = json::lint_summary(&findings, &body.raw);
    let path = skill_file(app, &body.name)?;
    if path.exists() && !body.overwrite {
        return Err(ApiError::conflict(format!(
            "{} already exists; pass overwrite to replace it",
            path.display()
        )));
    }
    if summary.errors > 0 && !body.confirm_errors {
        return Err(ApiError::lint_errors(
            format!(
                "the skill has {} lint errors; confirm to save it anyway",
                summary.errors
            ),
            serde_json::to_value(&summary).unwrap_or(Value::Null),
        ));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| ApiError::internal(format!("cannot create {}: {e}", dir.display())))?;
    }
    if let Some(dir) = path.parent() {
        if !inside(&app.out_dir, dir) {
            return Err(ApiError::bad_request(
                "the skill folder resolves outside the configured skills folder",
            ));
        }
    }
    save_text(&path, &body.raw)
        .map_err(|e| ApiError::internal(format!("cannot write {}: {e}", path.display())))?;
    Ok(json!({
        "path": path.display().to_string(),
        "reload_hint": crate::RELOAD_HINT,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameBody {
    pub name: String,
}

/// `POST /api/update/analyze`: run the same pipeline the CLI uses, keep the analysis server-side
/// and return the items plus the line diff.
pub fn analyze(
    app: &std::sync::Arc<AppState>,
    body: NameBody,
    ctx: &crate::web::jobs::JobCtx,
) -> Result<Value, ApiError> {
    let (skill, raw, _path) = load(app, &body.name)?;
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    ctx.progress(app.now(), "Extracting claims and checking the registries");
    let sources = (app.engines.sources)();
    let search = (app.engines.search)();
    let items = crate::web::bridge::run_engine(
        |ask| {
            skillgen_update::run_update_with_web(
                &skill,
                ask,
                &sources,
                search
                    .as_ref()
                    .map(|s| s.as_ref() as &dyn skillgen_research::WebSearch),
            )
        },
        app.engines.ask.as_ref(),
    )?;
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    ctx.progress(app.now(), "Building the diff");
    let (_new_text, diff) =
        skillgen_update::preview(&raw, &skill, &items).map_err(ApiError::internal)?;
    let file_hash = content_hash(&raw);
    let id = {
        let mut analyses = app.analyses.lock().unwrap_or_else(|e| e.into_inner());
        let id = format!("a{}", analyses.len() + 1);
        let stored: Vec<(String, UpdateItem)> = items
            .iter()
            .enumerate()
            .map(|(i, item)| (format!("i{}", i + 1), item.clone()))
            .collect();
        analyses.insert(
            id.clone(),
            crate::web::Analysis {
                name: body.name.clone(),
                file_hash: file_hash.clone(),
                items: stored.clone(),
                created_at: app.now(),
            },
        );
        id
    };
    let rendered: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let mut value = serde_json::to_value(json::item(item)).unwrap_or(Value::Null);
            // The applied version keeps the precision the author used, exactly like the patch.
            if let Verdict::Outdated { latest, .. } = &item.verdict {
                value["latest"] = json!(skillgen_update::patch::at_precision(
                    &item.claim.stated_version,
                    latest
                ));
            }
            value["id"] = json!(format!("i{}", i + 1));
            value
        })
        .collect();
    Ok(json!({
        "analysis_id": id,
        "file_hash": file_hash,
        "items": rendered,
        "diff": diff_json(&diff),
    }))
}

fn diff_json(diff: &[DiffLine]) -> Vec<Value> {
    diff.iter()
        .map(|d| match d {
            DiffLine::Same(t) => json!({ "kind": "same", "text": t }),
            DiffLine::Removed(t) => json!({ "kind": "removed", "text": t }),
            DiffLine::Added(t) => json!({ "kind": "added", "text": t }),
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyBody {
    pub analysis_id: String,
    pub accepted: Vec<String>,
}

/// `POST /api/update/apply`: re-read the file, answer `409 conflict` when its hash changed since
/// the analysis, and write only the accepted changes.
pub fn apply(app: &AppState, body: ApplyBody) -> Result<Value, ApiError> {
    let analysis = {
        let analyses = app.analyses.lock().unwrap_or_else(|e| e.into_inner());
        analyses
            .get(&body.analysis_id)
            .map(|a| (a.name.clone(), a.file_hash.clone(), a.items.clone()))
            .ok_or_else(|| ApiError::not_found("no such analysis; run analyze again"))?
    };
    let (name, file_hash, mut items) = analysis;
    let (_skill_unused, raw, path) = load(app, &name)?;
    if content_hash(&raw) != file_hash {
        return Err(ApiError::conflict(
            "the skill changed since the analysis; run analyze again",
        ));
    }
    let skill = Skill::parse(&raw)
        .map_err(|e| ApiError::internal(format!("cannot parse the skill: {e}")))?;
    for (id, item) in items.iter_mut() {
        item.accepted = body.accepted.iter().any(|a| a == id) && item.change.is_some();
    }
    let applied = items.iter().filter(|(_, i)| i.accepted).count();
    if applied == 0 {
        return Ok(json!({
            "path": path.display().to_string(),
            "applied": 0,
            "reload_hint": crate::RELOAD_HINT,
        }));
    }
    let accepted_items: Vec<UpdateItem> = items.iter().map(|(_, i)| i.clone()).collect();
    let (new_text, _diff) =
        skillgen_update::preview(&raw, &skill, &accepted_items).map_err(ApiError::internal)?;
    save_text(&path, &new_text)
        .map_err(|e| ApiError::internal(format!("cannot write {}: {e}", path.display())))?;
    Ok(json!({
        "path": path.display().to_string(),
        "applied": applied,
        "reload_hint": crate::RELOAD_HINT,
    }))
}

/// `POST /api/suggest` job body: search the web and ask the AI for missing market topics.
pub fn suggest(
    app: &std::sync::Arc<AppState>,
    body: NameBody,
    ctx: &crate::web::jobs::JobCtx,
) -> Result<Value, ApiError> {
    let (skill, _raw, _path) = load(app, &body.name)?;
    let Some(search) = (app.engines.search)() else {
        return Err(ApiError::not_configured(
            "suggest needs TAVILY_API_KEY; add it in Setup",
        ));
    };
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    ctx.progress(app.now(), "Searching the web for the skill's market");
    let topics = crate::web::bridge::run_engine(
        |ask| suggest_topics(&skill, search.as_ref(), ask),
        app.engines.ask.as_ref(),
    )?;
    let suggestions: Vec<Value> = topics
        .iter()
        .map(|t| {
            json!({
                "title": t.title,
                "why": t.why,
                "evidence_url": t.evidence_url,
            })
        })
        .collect();
    Ok(json!({ "suggestions": suggestions }))
}

/// `GET /api/stale`: statuses from the cache only; never calls the AI.
pub fn stale(app: &AppState) -> Result<Value, ApiError> {
    Ok(stale_payload(app))
}

fn stale_payload(app: &AppState) -> Value {
    let paths = list_skills(&app.out_dir).unwrap_or_default();
    let cache = StaleCache::new(&app.cache_dir);
    let mut statuses = Vec::new();
    let mut skill_statuses: Vec<SkillStatus> = Vec::new();
    for path in paths {
        let name = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        match cache.load(&path) {
            Ok(Some(entry)) => {
                let outdated: Vec<Value> = entry
                    .last_outdated
                    .iter()
                    .map(|c| {
                        json!({
                            "subject": c.subject,
                            "registry": c.registry,
                            "stated": c.stated,
                            "latest": c.latest,
                            "source_url": c.source_url,
                        })
                    })
                    .collect();
                let state = if outdated.is_empty() {
                    "current"
                } else {
                    "outdated"
                };
                statuses.push(json!({
                    "name": name,
                    "state": state,
                    "checked_at": entry.checked_at,
                    "outdated": outdated,
                }));
                skill_statuses.push(SkillStatus {
                    skill_path: path.clone(),
                    name,
                    outdated: entry.last_outdated,
                    checked: true,
                    known: true,
                    llm_used: false,
                    error: None,
                });
            }
            Ok(None) => {
                statuses.push(
                    json!({ "name": name, "state": "unknown", "checked_at": null, "outdated": [] }),
                );
                skill_statuses.push(SkillStatus {
                    skill_path: path.clone(),
                    name,
                    outdated: Vec::new(),
                    checked: false,
                    known: false,
                    llm_used: false,
                    error: None,
                });
            }
            Err(e) => {
                statuses.push(
                    json!({ "name": name, "state": "error", "checked_at": null, "outdated": [] }),
                );
                skill_statuses.push(SkillStatus {
                    skill_path: path.clone(),
                    name,
                    outdated: Vec::new(),
                    checked: false,
                    known: false,
                    llm_used: false,
                    error: Some(e),
                });
            }
        }
    }
    let summary = skillgen_update::stale::summary(&skill_statuses);
    json!({
        "statuses": statuses,
        "summary": {
            "text": summary.text,
            "outdated_skills": summary.outdated_skills,
            "checked_skills": summary.checked_skills,
        },
    })
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RefreshBody {
    #[serde(default)]
    pub force: bool,
}

/// `POST /api/stale/refresh` job: re-check the due skills through the same staleness engine.
pub fn refresh(
    app: &std::sync::Arc<AppState>,
    body: RefreshBody,
    ctx: &crate::web::jobs::JobCtx,
) -> Result<Value, ApiError> {
    let paths = list_skills(&app.out_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let cache = StaleCache::new(&app.cache_dir);
    let sources = (app.engines.sources)();
    for path in &paths {
        if ctx.cancelled() {
            return Err(ApiError::internal("cancelled"));
        }
        let name = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        ctx.progress(app.now(), format!("Checking {name}"));
        let loader = |p: &Path| load_skill(p).map_err(|e| e.to_string());
        let statuses = skillgen_update::stale::check_all(
            std::slice::from_ref(path),
            loader,
            &cache,
            &sources,
            |system, user| (app.engines.ask)(system, user).map_err(|e| e.message().to_string()),
            app.now(),
            body.force,
            DEFAULT_INTERVAL_SECS,
        );
        // A failing skill (missing key, unreadable file) is reported on its own status; the
        // refresh keeps going, exactly like `check_all`.
        if let Some(error) = statuses.iter().find_map(|s| s.error.clone()) {
            ctx.progress(app.now(), format!("{name}: {error}"));
        }
    }
    Ok(stale_payload(app))
}
