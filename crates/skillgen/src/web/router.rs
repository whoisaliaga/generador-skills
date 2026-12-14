//! Request routing, the envelope and every defence that runs before a handler. The order is
//! fixed by the contract: Host/Origin allow-list, token for `/api`, then method and body checks.
use crate::web::create;
use crate::web::http::{
    allowed_hosts, check_host_origin, ApiError, HttpRequest, HttpResponse, MAX_BODY, TOKEN_HEADER,
};
use crate::web::{assets, secrets, skills, status, token, SharedState};
use serde_json::{json, Value};

/// Route one request. Pure enough to test in-process: no sockets, no global state.
pub fn handle(app: &SharedState, req: HttpRequest) -> HttpResponse {
    // DNS rebinding and cross-site requests are rejected before anything else, including static
    // pages, so a hostile page can never tell whether the server is running.
    if let Err(error) = check_host_origin(req.header("Host"), req.header("Origin"), app.port) {
        return HttpResponse::api_error(&error);
    }
    if req.method.eq_ignore_ascii_case("OPTIONS") {
        return HttpResponse::api_error(&ApiError::method_not_allowed());
    }
    let is_api = req.path == "/api" || req.path.starts_with("/api/");
    if is_api {
        let given = req.header(TOKEN_HEADER).unwrap_or("");
        if !token::tokens_equal(given, &app.token) {
            return HttpResponse::api_error(&ApiError::unauthorized());
        }
        return api(app, req);
    }
    static_page(req)
}

fn static_page(req: HttpRequest) -> HttpResponse {
    if !(req.method.eq_ignore_ascii_case("GET") || req.method.eq_ignore_ascii_case("HEAD")) {
        return HttpResponse::api_error(&ApiError::method_not_allowed());
    }
    match assets::page(&req.path) {
        Some(asset) => {
            let mut response = HttpResponse::static_page(asset.content_type, asset.bytes);
            if req.method.eq_ignore_ascii_case("HEAD") {
                response.body.clear();
            }
            response
        }
        None => HttpResponse::plain(404, "not found"),
    }
}

fn api(app: &SharedState, req: HttpRequest) -> HttpResponse {
    match dispatch(app, &req) {
        Ok(data) => HttpResponse::api_ok(data),
        Err(error) => HttpResponse::api_error(&error),
    }
}

fn segments(path: &str) -> Vec<&str> {
    path.trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect()
}

/// Paths the router knows, used to answer 405 for a wrong method and 404 for an unknown path.
fn known(segs: &[&str]) -> bool {
    matches!(
        segs,
        ["api", "status"]
            | ["api", "settings"]
            | ["api", "check", "live"]
            | ["api", "skills"]
            | ["api", "stale"]
            | ["api", "stale", "refresh"]
            | ["api", "guide", "interview"]
            | ["api", "guide", "proposal"]
            | ["api", "create"]
            | ["api", "update", "analyze"]
            | ["api", "update", "apply"]
            | ["api", "suggest"]
    ) || matches!(
        segs,
        ["api", "secrets", _] | ["api", "skills", _] | ["api", "jobs", _]
    )
}

fn body_limit(req: &HttpRequest) -> Result<(), ApiError> {
    if req.body.len() > MAX_BODY {
        return Err(ApiError::too_large());
    }
    Ok(())
}

fn dispatch(app: &SharedState, req: &HttpRequest) -> Result<Value, ApiError> {
    body_limit(req)?;
    let segs = segments(&req.path);
    let method = req.method.to_ascii_uppercase();
    match (method.as_str(), segs.as_slice()) {
        ("GET", ["api", "status"]) => status::status(app),
        ("PUT", ["api", "settings"]) => {
            let body = req.json()?;
            status::put_settings(app, body)
        }
        ("POST", ["api", "check", "live"]) => status::check_live(app),
        ("PUT", ["api", "secrets", name]) => {
            let body = req.json()?;
            secrets::put(app, name, body)
        }
        ("DELETE", ["api", "secrets", name]) => secrets::delete(app, name),
        ("GET", ["api", "skills"]) => skills::list(app),
        ("GET", ["api", "skills", name]) => skills::get(app, name),
        ("POST", ["api", "skills"]) => {
            let body = req.json()?;
            skills::save(app, body)
        }
        ("POST", ["api", "guide", "interview"]) => {
            let body = req.json()?;
            start_job(app, "interview", move |app, ctx| {
                create::interview(app, body, ctx)
            })
        }
        ("POST", ["api", "guide", "proposal"]) => {
            let body = req.json()?;
            start_job(app, "proposal", move |app, ctx| {
                create::proposal(app, body, ctx)
            })
        }
        ("POST", ["api", "create"]) => {
            let body = req.json()?;
            start_job(app, "create", move |app, ctx| {
                create::create(app, body, ctx)
            })
        }
        ("POST", ["api", "update", "analyze"]) => {
            let body = req.json()?;
            start_job(app, "update-analyze", move |app, ctx| {
                skills::analyze(app, body, ctx)
            })
        }
        ("POST", ["api", "update", "apply"]) => {
            let body = req.json()?;
            skills::apply(app, body)
        }
        ("POST", ["api", "suggest"]) => {
            let body = req.json()?;
            // Needs a Tavily key before any job: `503 not_configured` otherwise.
            if (app.engines.search)().is_none() {
                return Err(ApiError::not_configured(
                    "suggest needs TAVILY_API_KEY; add it in Setup",
                ));
            }
            start_job(app, "suggest", move |app, ctx| {
                skills::suggest(app, body, ctx)
            })
        }
        ("GET", ["api", "stale"]) => skills::stale(app),
        ("POST", ["api", "stale", "refresh"]) => {
            let body = req.json_or_default()?;
            start_job(app, "stale-refresh", move |app, ctx| {
                skills::refresh(app, body, ctx)
            })
        }
        ("GET", ["api", "jobs", id]) => app.jobs.get(id, app.now()),
        ("DELETE", ["api", "jobs", id]) => app.jobs.cancel(id, app.now()),
        (_, segs) if known(segs) => Err(ApiError::method_not_allowed()),
        _ => Err(ApiError::not_found("no such endpoint")),
    }
}

fn start_job<F>(app: &SharedState, kind: &str, work: F) -> Result<Value, ApiError>
where
    F: FnOnce(&SharedState, &crate::web::jobs::JobCtx) -> Result<Value, ApiError> + Send + 'static,
{
    let job_app = std::sync::Arc::clone(app);
    let id = app
        .jobs
        .start(kind, app.now(), move |ctx| work(&job_app, &ctx))?;
    Ok(json!({ "job_id": id }))
}

/// `Host` header the browser must send; exported for the integration test.
pub fn expected_host(port: u16) -> String {
    allowed_hosts(port)[0].clone()
}
