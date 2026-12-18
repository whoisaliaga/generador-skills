//! Behaviour tests for the web module: the security model, the envelope, every endpoint through
//! the in-process router with injected fakes, and a real server on 127.0.0.1:0.
//!
//! Nothing here touches the network, a real vendor binary or a real dotenv file: config dirs are
//! temp dirs, keys are fake values, and the AI/registry/search seams are closures.
use super::http::{check_host_origin, has_cors_header, HttpRequest, CSP, MAX_BODY, TOKEN_HEADER};
use super::jobs::Jobs;
use super::secrets::{self, SECRETS};
use super::*;
use crate::FileConfig;
use serde_json::{json, Value};
use skillgen_research::{Finding, ResearchError, Source, WebSearch};
use skillgen_update::stale::StaleCache;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PORT: u16 = 4747;
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const FAKE_KEY: &str = "sk-fake-test-secret-1234";
const SIX: &str = "## Activation Contract\n\na\n\n## Hard Rules\n\nb\n\n## Decision Gates\n\nc\n\n## Execution Steps\n\nd\n\n## Output Contract\n\ne\n\n## References\n\nf";

// ---------- fixture ----------

type EnvMap = Arc<Mutex<HashMap<String, String>>>;

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
    cache: PathBuf,
    settings: PathBuf,
    env: EnvMap,
}

impl Fx {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("skills");
        let config = dir.path().join("config");
        let cache = dir.path().join("cache");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        Self {
            settings: config.join("config.toml"),
            _dir: dir,
            root,
            config,
            cache,
            env: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn with_env(self, pairs: &[(&str, &str)]) -> Self {
        for (k, v) in pairs {
            self.env
                .lock()
                .unwrap()
                .insert(k.to_string(), v.to_string());
        }
        self
    }

    fn env_view(&self) -> EnvView {
        let env_all = Arc::clone(&self.env);
        let env_set = Arc::clone(&self.env);
        let env_remove = Arc::clone(&self.env);
        EnvView {
            shell: HashMap::new(),
            dotenv: HashMap::new(),
            all: Box::new(move |k| env_all.lock().unwrap().get(k).cloned()),
            set: Box::new(move |k, v| {
                env_set.lock().unwrap().insert(k.to_string(), v.to_string());
            }),
            remove: Box::new(move |k| {
                env_remove.lock().unwrap().remove(k);
            }),
        }
    }

    fn state_with(&self, engines: Engines) -> Arc<AppState> {
        self.state_with_port(engines, PORT)
    }

    fn state_with_port(&self, engines: Engines, port: u16) -> Arc<AppState> {
        Arc::new(AppState {
            token: TOKEN.into(),
            port,
            out_dir: self.root.clone(),
            config_dir: Some(self.config.clone()),
            settings_path: self.settings.clone(),
            cache_dir: self.cache.clone(),
            file: Arc::new(Mutex::new(FileConfig::default())),
            env: self.env_view(),
            engines,
            jobs: Jobs::new(600),
            analyses: Mutex::new(HashMap::new()),
            clock: Box::new(|| 1_700_000_000),
        })
    }

    fn state(&self) -> Arc<AppState> {
        self.state_with(fake_engines())
    }

    fn req(&self, method: &str, path: &str, extra: &[(&str, &str)], body: &[u8]) -> HttpRequest {
        let mut headers = vec![
            ("Host".to_string(), router::expected_host(PORT)),
            (TOKEN_HEADER.to_string(), TOKEN.to_string()),
        ];
        for (k, v) in extra {
            headers.retain(|(existing, _): &(String, String)| !existing.eq_ignore_ascii_case(k));
            headers.push((k.to_string(), v.to_string()));
        }
        HttpRequest {
            method: method.into(),
            path: path.into(),
            headers,
            body: body.to_vec(),
        }
    }

    fn post(&self, path: &str, body: Value) -> HttpRequest {
        self.req(
            "POST",
            path,
            &[("Content-Type", "application/json")],
            body.to_string().as_bytes(),
        )
    }

    fn put(&self, path: &str, body: Value) -> HttpRequest {
        self.req(
            "PUT",
            path,
            &[("Content-Type", "application/json")],
            body.to_string().as_bytes(),
        )
    }

    fn call(&self, app: &SharedState, req: HttpRequest) -> (u16, Value) {
        let response = router::handle(app, req);
        let value: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        (response.status, value)
    }

    fn write_skill(&self, name: &str, raw: &str) {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), raw).unwrap();
    }
}

fn skill_raw(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: \"Trigger: {name}. Does it.\"\n---\n\n{body}\n")
}

fn fake_engines() -> Engines {
    fake_engines_with(|_, _| Ok(format!("DESCRIPTION: Trigger: demo. Does it.\n\n{SIX}")))
}

fn fake_engines_with(
    ask: impl Fn(&str, &str) -> Result<String, EngineError> + Send + Sync + 'static,
) -> Engines {
    Engines {
        ask: Box::new(ask),
        sources: Box::new(Vec::new),
        search: Box::new(|| None),
    }
}

fn fake_sources(latest: &'static str) -> super::engine::SourcesFn {
    Box::new(move || vec![Box::new(FakeSource { latest }) as Box<dyn Source>])
}

struct FakeSource {
    latest: &'static str,
}
impl Source for FakeSource {
    fn name(&self) -> &'static str {
        "crates.io"
    }
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
        Ok(Some(Finding {
            subject: subject.into(),
            latest: self.latest.into(),
            source_url: format!("https://crates.io/crates/{subject}"),
            note: None,
        }))
    }
}

struct FakeSearch {
    hits: Vec<skillgen_research::Hit>,
}
impl WebSearch for FakeSearch {
    fn search(&self, _q: &str, _n: usize) -> Result<Vec<skillgen_research::Hit>, ResearchError> {
        Ok(self.hits.clone())
    }
}

fn wait_job(app: &SharedState, id: &str) -> Value {
    for _ in 0..400 {
        let v = app.jobs.get(id, app.now()).unwrap();
        if v["state"] != "running" {
            return v;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("job {id} never finished");
}

fn job_id(v: &Value) -> String {
    v["data"]["job_id"].as_str().expect("job_id").to_string()
}

// ---------- token / host / origin ----------

#[test]
fn host_and_origin_allow_list() {
    let ok = |h: &str, o: Option<&str>| check_host_origin(Some(h), o, PORT).is_ok();
    assert!(ok("127.0.0.1:4747", None));
    assert!(ok("localhost:4747", None));
    assert!(ok("127.0.0.1:4747", Some("http://127.0.0.1:4747")));
    assert!(ok("localhost:4747", Some("http://localhost:4747")));

    for host in [
        "localhost.evil.com:4747",
        "evil.com",
        "127.0.0.1:4748",
        "127.0.0.1",
        "[::1]:4747",
        "0.0.0.0:4747",
        "127.0.0.1:4747.evil.com",
    ] {
        let err = check_host_origin(Some(host), None, PORT).unwrap_err();
        assert_eq!((err.status, err.code), (403, "forbidden_origin"), "{host}");
    }
    assert_eq!(check_host_origin(None, None, PORT).unwrap_err().status, 403);
    for origin in [
        "http://evil.com",
        "https://127.0.0.1:4747",
        "http://127.0.0.1:4748",
        "null",
        "http://localhost.evil.com:4747",
    ] {
        let err = check_host_origin(Some("127.0.0.1:4747"), Some(origin), PORT).unwrap_err();
        assert_eq!(err.code, "forbidden_origin", "{origin}");
    }
}

#[test]
fn api_needs_the_token_and_never_has_cors() {
    let fx = Fx::new();
    let app = fx.state();
    let (status, body) = fx.call(
        &app,
        HttpRequest::new("GET", "/api/status", &[("Host", "127.0.0.1:4747")], b""),
    );
    assert_eq!(status, 401);
    assert_eq!(body["error"]["code"], "unauthorized");

    let response = router::handle(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(response.status, 200);
    assert_eq!(response.header("Cache-Control"), Some("no-store"));
    assert!(!has_cors_header(&response));

    // A wrong token of the same length is rejected too.
    let (status, _) = fx.call(
        &app,
        fx.req(
            "GET",
            "/api/status",
            &[(TOKEN_HEADER, &TOKEN.replace('0', "1"))],
            b"",
        ),
    );
    assert_eq!(status, 401);

    // OPTIONS is always 405 and carries no CORS headers either.
    let response = router::handle(&app, fx.req("OPTIONS", "/api/status", &[], b""));
    assert_eq!(response.status, 405);
    assert!(!has_cors_header(&response));

    // A hostile Host is rejected even for a static page.
    let response = router::handle(
        &app,
        HttpRequest::new("GET", "/", &[("Host", "evil.com")], b""),
    );
    assert_eq!(response.status, 403);
    let body: Value = serde_json::from_slice(&response.body).unwrap();
    assert_eq!(body["error"]["code"], "forbidden_origin");
}

#[test]
fn static_pages_carry_the_exact_csp_and_hardening_headers() {
    let fx = Fx::new();
    let app = fx.state();
    let response = router::handle(&app, fx.req("GET", "/", &[], b""));
    assert_eq!(response.status, 200);
    assert_eq!(response.header("Content-Security-Policy"), Some(CSP));
    assert_eq!(response.header("X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(response.header("Referrer-Policy"), Some("no-referrer"));
    assert_eq!(response.header("X-Frame-Options"), Some("DENY"));
    assert!(!has_cors_header(&response));
    assert!(String::from_utf8_lossy(&response.body).contains("<html"));
    // The fallback page tells the user how to build the frontend when web/dist is absent.
    let text = String::from_utf8_lossy(&response.body).to_lowercase();
    assert!(
        text.contains("npm run build") || text.contains("<div id=\"root\">"),
        "{text}"
    );
    assert_eq!(
        router::handle(&app, fx.req("GET", "/missing.js", &[], b"")).status,
        404
    );
}

// ---------- body limits, content types, unknown fields ----------

#[test]
fn body_limit_content_type_and_unknown_fields() {
    let fx = Fx::new();
    let app = fx.state();

    let big = vec![b' '; MAX_BODY + 1];
    let (status, body) = fx.call(
        &app,
        fx.req(
            "POST",
            "/api/skills",
            &[("Content-Type", "application/json")],
            &big,
        ),
    );
    assert_eq!(status, 413);
    assert_eq!(body["error"]["code"], "too_large");

    let (status, body) = fx.call(
        &app,
        fx.req(
            "POST",
            "/api/skills",
            &[("Content-Type", "text/plain")],
            b"{}",
        ),
    );
    assert_eq!(status, 415);
    assert_eq!(body["error"]["code"], "unsupported_media_type");

    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/skills",
            json!({"name": "demo", "raw": "x", "overwrite": false, "surprise": 1}),
        ),
    );
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "bad_request");
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .contains("surprise"));
}

// ---------- secrets ----------

#[test]
fn secret_value_validation_never_repeats_the_value() {
    assert_eq!(secrets::validate_value("  abc-123  ").unwrap(), "abc-123");
    for bad in ["", "   ", "a b", "a\tb", "\"quoted\"", "'quoted'", "a\nb"] {
        let err = secrets::validate_value(bad).unwrap_err();
        assert_eq!(err.status, 400);
        let trimmed = bad.trim();
        if !trimmed.is_empty() {
            assert!(!err.message.contains(trimmed), "message repeats the value");
        }
    }
    let long = "a".repeat(secrets::MAX_SECRET_LEN + 1);
    let err = secrets::validate_value(&long).unwrap_err();
    assert!(!err.message.contains(&long));
    assert_eq!(
        secrets::validate_value(&"a".repeat(secrets::MAX_SECRET_LEN))
            .unwrap()
            .len(),
        secrets::MAX_SECRET_LEN
    );
}

#[test]
fn put_secret_writes_privately_updates_env_and_never_echoes() {
    let fx = Fx::new();
    let app = fx.state();
    let credentials = crate::userconfig::credentials_path(&fx.config);
    std::fs::write(
        &credentials,
        "# keep me\nLLM_API_KEY=old\nTAVILY_API_KEY=tvly-old\n",
    )
    .unwrap();

    let (status, body) = fx.call(
        &app,
        fx.put("/api/secrets/LLM_API_KEY", json!({ "value": FAKE_KEY })),
    );
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(body["data"]["status"], "set");
    assert_eq!(body["data"]["length"], FAKE_KEY.len());
    assert!(!body.to_string().contains(FAKE_KEY));

    let text = std::fs::read_to_string(&credentials).unwrap();
    assert!(text.contains(&format!("LLM_API_KEY={FAKE_KEY}")));
    assert!(text.contains("# keep me"));
    assert!(
        text.contains("TAVILY_API_KEY=tvly-old"),
        "other lines kept: {text}"
    );
    #[cfg(unix)]
    assert_eq!(
        crate::userconfig::file_mode(&credentials).map(|m| m & 0o777),
        Some(0o600)
    );
    assert_eq!(
        fx.env
            .lock()
            .unwrap()
            .get("LLM_API_KEY")
            .map(String::as_str),
        Some(FAKE_KEY)
    );

    // Status reports set + length only, and never the value.
    let (status, body) = fx.call(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(status, 200);
    let text = body.to_string();
    assert!(!text.contains(FAKE_KEY), "status leaked the secret: {text}");
    let llm = body["data"]["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "LLM_API_KEY")
        .unwrap();
    assert_eq!(llm["status"], "set");
    assert_eq!(llm["length"], FAKE_KEY.len());
    assert_eq!(llm["purpose"], SECRETS[0].purpose);
    assert_eq!(llm["get_it"], SECRETS[0].get_it);

    let (status, body) = fx.call(&app, fx.req("DELETE", "/api/secrets/LLM_API_KEY", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(body["data"]["status"], "unset");
    let text = std::fs::read_to_string(&credentials).unwrap();
    assert!(!text.contains(FAKE_KEY));
    assert!(!text.contains("LLM_API_KEY="));
    assert_eq!(fx.env.lock().unwrap().get("LLM_API_KEY"), None);

    // Only the four whitelisted names are accepted.
    let (status, _) = fx.call(&app, fx.put("/api/secrets/PATH", json!({ "value": "x" })));
    assert_eq!(status, 400);
}

#[test]
fn status_lists_the_four_secrets_and_every_provider_explanation() {
    let fx = Fx::new().with_env(&[("TAVILY_API_KEY", "tvly-fake-123456")]);
    let app = fx.state();
    // Make the default provider require LLM_API_KEY and mark it unset.
    let (status, body) = fx.call(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(status, 200);
    let names: Vec<&str> = body["data"]["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "LLM_API_KEY",
            "OPENCODE_API_KEY",
            "TAVILY_API_KEY",
            "GITHUB_TOKEN"
        ]
    );
    let providers = body["data"]["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 3);
    let names: Vec<&str> = providers
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["llmapi", "openai-compatible", "opencode-go"]);
    assert!(providers
        .iter()
        .all(|p| p["explain"].as_str().unwrap().len() > 10));
    assert_eq!(body["data"]["provider"]["name"], "llmapi");
    let tavily = body["data"]["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "TAVILY_API_KEY")
        .unwrap();
    assert!(
        tavily["get_it"].as_str().unwrap().starts_with("tavily.com"),
        "{tavily}"
    );
    assert_eq!(
        body["data"]["settings"]["config_dir"],
        json!(fx.config.display().to_string())
    );
    assert!(body["data"]["problems"].as_u64().unwrap() >= 1);
    // No key material in the response.
    assert!(!body.to_string().contains("tvly-fake-123456"));
}

// ---------- status: the permission problems `check` reports ----------

#[cfg(unix)]
fn chmod(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// What `skillgen check` prints for `config_dir` with these permission bits. The status endpoint
/// must report exactly the same sentences.
#[cfg(unix)]
fn check_text(config_dir: &std::path::Path, dir_mode: u32, creds_mode: Option<u32>) -> String {
    let none = |_: &str| None;
    let env = crate::check::Env {
        shell: &none,
        dotenv: &none,
        all: &none,
    };
    let report = crate::check::build_report(
        &env,
        crate::check::Files {
            config_dir: Some(config_dir.to_path_buf()),
            config_dir_mode: Some(dir_mode),
            credentials_mode: creds_mode,
            ..Default::default()
        },
    );
    crate::check::render(&report)
}

#[cfg(unix)]
fn problem_codes(body: &Value) -> Vec<String> {
    body["data"]["problem_list"]
        .as_array()
        .unwrap_or_else(|| panic!("no problem_list: {body}"))
        .iter()
        .map(|p| p["code"].as_str().unwrap().to_string())
        .collect()
}

#[cfg(unix)]
#[test]
fn status_reports_the_config_dir_problem_with_the_text_check_prints() {
    let fx = Fx::new().with_env(&[("LLM_API_KEY", FAKE_KEY)]);
    chmod(&fx.config, 0o777);
    let app = fx.state();
    let (status, body) = fx.call(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(problem_codes(&body), ["config-dir-writable"]);
    let message = crate::userconfig::config_dir_writable_problem(&fx.config);
    assert_eq!(body["data"]["problem_list"][0]["message"], json!(message));
    // The CLI prints exactly the shared sentence for the same directory.
    let text = check_text(&fx.config, 0o777, None);
    assert!(text.contains(&format!("PROBLEM: {message}")), "{text}");
    // `problems` counts the list plus the per-secret problems (none: the key is set).
    assert_eq!(body["data"]["problems"], json!(1));
    assert!(!body.to_string().contains(FAKE_KEY), "leaked: {body}");
}

#[cfg(unix)]
#[test]
fn status_is_clean_with_a_private_config_dir_and_credentials() {
    let fx = Fx::new().with_env(&[
        ("LLM_API_KEY", FAKE_KEY),
        ("TAVILY_API_KEY", "tvly-fake-1234"),
    ]);
    chmod(&fx.config, 0o700);
    let credentials = crate::userconfig::credentials_path(&fx.config);
    std::fs::write(&credentials, format!("LLM_API_KEY={FAKE_KEY}\n")).unwrap();
    chmod(&credentials, 0o600);
    let app = fx.state();
    let (status, body) = fx.call(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(problem_codes(&body), Vec::<String>::new(), "{body}");
    assert_eq!(body["data"]["problems"], json!(0), "{body}");
    assert!(!body.to_string().contains(FAKE_KEY), "leaked: {body}");
    let text = check_text(&fx.config, 0o700, Some(0o600));
    assert!(
        !text.contains("PROBLEM: writable") && !text.contains("PROBLEM: readable"),
        "{text}"
    );
}

#[cfg(unix)]
#[test]
fn status_reports_group_readable_credentials_with_the_text_check_prints() {
    let fx = Fx::new().with_env(&[("LLM_API_KEY", FAKE_KEY)]);
    chmod(&fx.config, 0o700);
    let credentials = crate::userconfig::credentials_path(&fx.config);
    std::fs::write(&credentials, format!("LLM_API_KEY={FAKE_KEY}\n")).unwrap();
    chmod(&credentials, 0o644);
    let app = fx.state();
    let (status, body) = fx.call(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(problem_codes(&body), ["credentials-readable"]);
    let message = crate::userconfig::credentials_readable_problem(&fx.config);
    assert_eq!(body["data"]["problem_list"][0]["message"], json!(message));
    assert!(message.contains(&format!("chmod 600 {}", credentials.display())));
    let text = check_text(&fx.config, 0o700, Some(0o644));
    assert!(text.contains(&format!("PROBLEM: {message}")), "{text}");
    assert!(!body.to_string().contains(FAKE_KEY), "leaked: {body}");
}

#[test]
fn stale_summary_says_nothing_has_been_checked_yet_for_an_empty_cache() {
    let fx = Fx::new();
    fx.write_skill("demo", &skill_raw("demo", SIX));
    let app = fx.state();
    let (status, body) = fx.call(&app, fx.req("GET", "/api/stale", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(
        body["data"]["summary"]["text"],
        "No skills have been checked yet. Run `skillgen stale` to check them."
    );
    assert_eq!(body["data"]["summary"]["checked_skills"], json!(0));
}

// ---------- names and paths ----------

#[test]
fn names_are_validated_and_paths_cannot_escape() {
    let fx = Fx::new();
    let app = fx.state();
    for bad in ["../x", "a/b", ".hidden", "Bad", "a--b", ""] {
        let err = skills::skill_dir(&app, bad).unwrap_err();
        assert_eq!(err.status, 400, "{bad}");
    }
    assert_eq!(
        skills::skill_dir(&app, "good-name").unwrap(),
        fx.root.join("good-name")
    );

    // A symlink inside the skills folder that points outside is rejected.
    #[cfg(unix)]
    {
        let outside = fx._dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("SKILL.md"), skill_raw("evil", SIX)).unwrap();
        std::os::unix::fs::symlink(&outside, fx.root.join("evil")).unwrap();
        let err = skills::skill_dir(&app, "evil").unwrap_err();
        assert_eq!(err.status, 400);
        assert!(err.message.contains("outside"));
    }
}

// ---------- skills ----------

#[test]
fn list_read_and_save_conflict_and_lint_errors() {
    let fx = Fx::new();
    let app = fx.state();
    fx.write_skill("demo", &skill_raw("demo", SIX));

    let (status, body) = fx.call(&app, fx.req("GET", "/api/skills", &[], b""));
    assert_eq!(status, 200);
    let list = body["data"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "demo");
    assert_eq!(list[0]["stale"]["state"], "unknown");
    assert_eq!(list[0]["lint"]["errors"], 0);

    let (status, body) = fx.call(&app, fx.req("GET", "/api/skills/demo", &[], b""));
    assert_eq!(status, 200);
    assert!(body["data"]["raw"]
        .as_str()
        .unwrap()
        .contains("## Hard Rules"));
    assert!(body["data"]["lint"]["findings"].is_array());
    assert_eq!(
        fx.call(&app, fx.req("GET", "/api/skills/missing", &[], b""))
            .0,
        404
    );

    let raw = skill_raw("new-skill", SIX);
    let (status, body) = fx.call(
        &app,
        fx.post("/api/skills", json!({"name": "new-skill", "raw": raw})),
    );
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(body["data"]["reload_hint"], json!(crate::RELOAD_HINT));
    assert!(fx.root.join("new-skill/SKILL.md").is_file());

    // Existing + overwrite false => 409.
    let (status, body) = fx.call(
        &app,
        fx.post("/api/skills", json!({"name": "new-skill", "raw": raw})),
    );
    assert_eq!(status, 409);
    assert_eq!(body["error"]["code"], "conflict");

    // Lint errors + confirm_errors false => 422 with the lint object in details.
    let broken = skill_raw("broken", &format!("{SIX}\n{}", "x".repeat(6000)));
    let (status, body) = fx.call(
        &app,
        fx.post("/api/skills", json!({"name": "broken", "raw": broken})),
    );
    assert_eq!(status, 422);
    assert_eq!(body["error"]["code"], "lint_errors");
    assert!(body["error"]["details"]["errors"].as_u64().unwrap() >= 1);
    assert!(!fx.root.join("broken").exists());

    // Confirm and overwrite paths succeed.
    let (status, _) = fx.call(
        &app,
        fx.post(
            "/api/skills",
            json!({"name": "broken", "raw": broken, "confirm_errors": true}),
        ),
    );
    assert_eq!(status, 200);
    let (status, _) = fx.call(
        &app,
        fx.post(
            "/api/skills",
            json!({"name": "broken", "raw": broken, "overwrite": true, "confirm_errors": true}),
        ),
    );
    assert_eq!(status, 200);
}

// ---------- settings ----------

#[test]
fn put_settings_writes_the_file_atomically_and_normalizes_sources() {
    let fx = Fx::new();
    let app = fx.state();
    let (status, body) = fx.call(
        &app,
        fx.put(
            "/api/settings",
            json!({"model": "gpt-test", "out_dir": fx.root.display().to_string()}),
        ),
    );
    assert_eq!(status, 200);
    assert_eq!(body["data"]["model"]["value"], "gpt-test");
    assert_eq!(body["data"]["model"]["source"], "toml");
    assert_eq!(body["data"]["provider"]["name"], "llmapi");
    let text = std::fs::read_to_string(&fx.settings).unwrap();
    assert!(text.contains("model = \"gpt-test\""), "{text}");
    assert!(!text.contains(FAKE_KEY));

    let (status, body) = fx.call(&app, fx.put("/api/settings", json!({"provider": "nope"})));
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "bad_request");
}

// ---------- update pipeline ----------

fn update_engines() -> Engines {
    Engines {
        ask: Box::new(|system: &str, user: &str| {
            if system.contains("extract") {
                Ok(r#"[{"text":"Use clap 3 for args.","registry":"crates.io","subject":"clap","stated_version":"3"}]"#.into())
            } else if system.contains("minimal edits") {
                Ok("Use clap 4 for args.".into())
            } else {
                Ok("unused".into())
            }
            .inspect(|_: &String| {
                let _ = user;
            })
        }),
        sources: fake_sources("4.6.10"),
        search: Box::new(|| None),
    }
}

#[test]
fn update_analyze_then_apply_writes_only_accepted_changes() {
    let fx = Fx::new();
    fx.write_skill(
        "demo",
        "---\nname: demo\ndescription: \"Trigger: demo.\"\n---\n\nUse clap 3 for args.\n",
    );
    let app = fx.state_with(update_engines());

    let (status, body) = fx.call(
        &app,
        fx.post("/api/update/analyze", json!({"name": "demo"})),
    );
    assert_eq!(status, 200);
    let id = job_id(&body);
    let done = wait_job(&app, &id);
    assert_eq!(done["state"], "done", "{done}");
    let result = &done["result"];
    let analysis_id = result["analysis_id"].as_str().unwrap().to_string();
    assert!(result["file_hash"].as_str().unwrap().len() == 16);
    assert_eq!(result["items"][0]["id"], "i1");
    assert_eq!(result["items"][0]["verdict"], "outdated");
    assert_eq!(result["items"][0]["latest"], "4");
    assert!(result["diff"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["kind"] == "added"));

    // A changed file is a 409 conflict.
    std::fs::write(
        fx.root.join("demo/SKILL.md"),
        skill_raw("demo", "Use clap 3 for args.\n\nEdited."),
    )
    .unwrap();
    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/update/apply",
            json!({"analysis_id": analysis_id, "accepted": ["i1"]}),
        ),
    );
    assert_eq!(status, 409);
    assert_eq!(body["error"]["code"], "conflict");

    // Re-analyze and apply.
    let (_, body) = fx.call(
        &app,
        fx.post("/api/update/analyze", json!({"name": "demo"})),
    );
    let done = wait_job(&app, &job_id(&body));
    let analysis_id = done["result"]["analysis_id"].as_str().unwrap().to_string();
    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/update/apply",
            json!({"analysis_id": analysis_id, "accepted": ["i1"]}),
        ),
    );
    assert_eq!(status, 200);
    assert_eq!(body["data"]["applied"], 1);
    let text = std::fs::read_to_string(fx.root.join("demo/SKILL.md")).unwrap();
    assert!(text.contains("Use clap 4 for args."), "{text}");
}

#[test]
fn apply_of_an_unknown_analysis_is_404() {
    let fx = Fx::new();
    let app = fx.state();
    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/update/apply",
            json!({"analysis_id": "a99", "accepted": []}),
        ),
    );
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
}

// ---------- jobs: create / guide / suggest / stale ----------

#[test]
fn guided_creation_flows_through_jobs_and_saves_nothing() {
    let fx = Fx::new();
    let app = fx.state_with(Engines {
        ask: Box::new(|system: &str, _user: &str| {
            if system.contains("ask AT MOST") {
                Ok(r#"{"summary":"s","questions":[{"id":"q1","question":"Who is it for?","why":"level"}]}"#.into())
            } else if system.contains("propose the whole skill") {
                Ok(r#"{"name":"Rust CLI!","purpose":"Build CLIs","stack":"Rust","level":"advanced","language":"English","triggers":["create a cli"],"notes":"n"}"#.into())
            } else {
                Ok(format!("DESCRIPTION: Trigger: create a cli. Builds CLIs.\n\n{SIX}"))
            }
        }),
        sources: fake_sources("4.0.0"),
        search: Box::new(|| None),
    });

    let (status, body) = fx.call(
        &app,
        fx.post("/api/guide/interview", json!({"idea": "cli"})),
    );
    assert_eq!(status, 200);
    let done = wait_job(&app, &job_id(&body));
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["questions"][0]["id"], "q1");

    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/guide/proposal",
            json!({"idea": "cli", "summary": "s", "questions": [], "answers": []}),
        ),
    );
    assert_eq!(status, 200);
    let done = wait_job(&app, &job_id(&body));
    assert_eq!(done["result"]["name"], "rust-cli");

    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/create",
            json!({"name": "rust-cli", "purpose": "Build CLIs", "stack": "Rust", "level": "advanced", "language": "English"}),
        ),
    );
    assert_eq!(status, 200);
    let done = wait_job(&app, &job_id(&body));
    assert_eq!(done["state"], "done", "{done}");
    let raw = done["result"]["raw"].as_str().unwrap();
    assert!(raw.starts_with("---\nname: rust-cli\n"));
    assert_eq!(done["result"]["shortened"], false);
    assert_eq!(done["result"]["usage"], Value::Null);
    // Nothing written by create.
    assert!(!fx.root.join("rust-cli").exists());
}

#[test]
fn suggest_without_a_tavily_key_is_503_without_a_job() {
    let fx = Fx::new();
    fx.write_skill("demo", &skill_raw("demo", SIX));
    let app = fx.state();
    let (status, body) = fx.call(&app, fx.post("/api/suggest", json!({"name": "demo"})));
    assert_eq!(status, 503);
    assert_eq!(body["error"]["code"], "not_configured");
    assert_eq!(app.jobs.get("j1", app.now()).unwrap_err().status, 404);
}

#[test]
fn suggest_job_reports_topics_with_evidence_urls() {
    let fx = Fx::new();
    fx.write_skill("demo", &skill_raw("demo", SIX));
    let app = fx.state_with(Engines {
        ask: Box::new(|system: &str, _user: &str| {
            if system.contains("web search results") {
                Ok(r#"[{"title":"Testing","why":"not covered","evidence_url":"https://hit.test/1"}]"#.into())
            } else {
                Ok("unused".into())
            }
        }),
        sources: fake_sources("1.0.0"),
        search: Box::new(|| {
            Some(Box::new(FakeSearch {
                hits: vec![skillgen_research::Hit {
                    title: "Page".into(),
                    url: "https://hit.test/1".into(),
                    content: "c".into(),
                    score: None,
                }],
            }) as Box<dyn WebSearch>)
        }),
    });
    let (status, body) = fx.call(&app, fx.post("/api/suggest", json!({"name": "demo"})));
    assert_eq!(status, 200);
    let done = wait_job(&app, &job_id(&body));
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["suggestions"][0]["title"], "Testing");
    assert_eq!(
        done["result"]["suggestions"][0]["evidence_url"],
        "https://hit.test/1"
    );
}

#[test]
fn provider_failures_map_to_502_and_missing_keys_to_503() {
    let fx = Fx::new();
    fx.write_skill("demo", &skill_raw("demo", SIX));
    for (error, want) in [
        (
            EngineError::NotConfigured("LLM_API_KEY is not set".into()),
            503,
        ),
        (EngineError::Provider("gateway said no".into()), 502),
    ] {
        let message = error.message().to_string();
        let ask = Box::new(move |_: &str, _: &str| Err(error.clone()));
        let result = super::bridge::run_engine(
            |a| skillgen_update::guide::run_interview("idea", a),
            ask.as_ref(),
        );
        let err = result.unwrap_err();
        assert_eq!(err.status, want);
        assert!(err.message.contains(&message));
    }
}

#[test]
fn stale_list_comes_from_the_cache_and_never_calls_the_ai() {
    let fx = Fx::new();
    fx.write_skill("demo", &skill_raw("demo", SIX));
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let app = fx.state_with(Engines {
        ask: Box::new(move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(EngineError::Provider("must not be called".into()))
        }),
        sources: fake_sources("1.0.0"),
        search: Box::new(|| None),
    });
    let (status, body) = fx.call(&app, fx.req("GET", "/api/stale", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(body["data"]["statuses"][0]["name"], "demo");
    assert_eq!(body["data"]["statuses"][0]["state"], "unknown");
    assert_eq!(body["data"]["summary"]["outdated_skills"], 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // A seeded cache entry is reported and never re-checks the skill.
    let cache = StaleCache::new(&fx.cache);
    let path = fx.root.join("demo/SKILL.md");
    cache
        .store(&skillgen_update::stale::CacheEntry {
            skill_path: path.display().to_string(),
            body_hash: skillgen_update::stale::content_hash(SIX),
            claims: Vec::new(),
            checked_at: 1_600_000_000,
            last_outdated: vec![skillgen_update::stale::StaleClaim {
                subject: "clap".into(),
                registry: "crates.io".into(),
                stated: "3".into(),
                latest: "4".into(),
                source_url: "https://crates.io/crates/clap".into(),
            }],
        })
        .unwrap();
    let (status, body) = fx.call(&app, fx.req("GET", "/api/stale", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(body["data"]["statuses"][0]["state"], "outdated");
    assert_eq!(body["data"]["summary"]["outdated_skills"], 1);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn two_running_jobs_make_the_third_busy() {
    let fx = Fx::new();
    let app = fx.state_with(Engines {
        // Blocks the worker until the gate opens.
        ask: Box::new(|_, _| {
            std::thread::sleep(Duration::from_millis(150));
            Ok(format!("DESCRIPTION: Trigger: t. d.\n\n{SIX}"))
        }),
        sources: fake_sources("1.0.0"),
        search: Box::new(|| None),
    });
    let mut ids = Vec::new();
    for _ in 0..2 {
        let (status, body) = fx.call(
            &app,
            fx.post(
                "/api/create",
                json!({"name": "demo", "purpose": "p", "stack": "", "level": "", "language": ""}),
            ),
        );
        assert_eq!(status, 200);
        ids.push(job_id(&body));
    }
    let (status, body) = fx.call(
        &app,
        fx.post(
            "/api/create",
            json!({"name": "demo", "purpose": "p", "stack": "", "level": "", "language": ""}),
        ),
    );
    assert_eq!(status, 429);
    assert_eq!(body["error"]["code"], "busy");
    for id in ids {
        let _ = wait_job(&app, &id);
    }
    let (status, _) = fx.call(
        &app,
        fx.post(
            "/api/create",
            json!({"name": "demo", "purpose": "p", "stack": "", "level": "", "language": ""}),
        ),
    );
    assert_eq!(status, 200);
}

#[test]
fn jobs_get_and_delete_cancel() {
    let fx = Fx::new();
    let app = fx.state_with(Engines {
        ask: Box::new(|_, _| {
            std::thread::sleep(Duration::from_millis(100));
            Ok(format!("DESCRIPTION: Trigger: t. d.\n\n{SIX}"))
        }),
        sources: fake_sources("1.0.0"),
        search: Box::new(|| None),
    });
    let (_, body) = fx.call(
        &app,
        fx.post(
            "/api/create",
            json!({"name": "demo", "purpose": "p", "stack": "", "level": "", "language": ""}),
        ),
    );
    let id = job_id(&body);
    let (status, body) = fx.call(&app, fx.req("GET", &format!("/api/jobs/{id}"), &[], b""));
    assert_eq!(status, 200);
    assert!(body["data"]["progress"].is_array());
    let (status, body) = fx.call(&app, fx.req("DELETE", &format!("/api/jobs/{id}"), &[], b""));
    assert_eq!(status, 200);
    assert_eq!(body["data"]["cancelled"], true);
    let (status, _) = fx.call(&app, fx.req("GET", "/api/jobs/j99", &[], b""));
    assert_eq!(status, 404);
}

// ---------- routing / envelope ----------

#[test]
fn unknown_api_is_404_and_a_wrong_method_is_405() {
    let fx = Fx::new();
    let app = fx.state();
    assert_eq!(fx.call(&app, fx.req("GET", "/api/nope", &[], b"")).0, 404);
    assert_eq!(
        fx.call(&app, fx.req("DELETE", "/api/status", &[], b"")).0,
        405
    );
    let (status, body) = fx.call(&app, fx.req("GET", "/api/status", &[], b""));
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert!(body["data"].is_object());
}

// ---------- real server ----------

#[test]
fn real_server_enforces_the_contract_over_http() {
    let fx = Fx::new();
    let (server, port) = server::bind(0).unwrap();
    assert_ne!(port, 0);
    let state = fx.state_with_port(fake_engines(), port);
    let handle =
        std::thread::spawn(move || server::run_server(server, state, Duration::from_secs(60)));
    let base = format!("http://127.0.0.1:{port}");
    let host = format!("127.0.0.1:{port}");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();

    let status_of = |method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>| {
        let mut req = agent.request(method, &format!("{base}{path}"));
        for (k, v) in headers {
            req = req.set(k, v);
        }
        let result = match body {
            Some(b) => req.send_string(b),
            None => req.call(),
        };
        match result {
            Ok(r) => (r.status(), r),
            Err(ureq::Error::Status(code, r)) => (code, r),
            Err(e) => panic!("{e}"),
        }
    };

    // No token => 401.
    let (code, _) = status_of("GET", "/api/status", &[("Host", &host)], None);
    assert_eq!(code, 401);
    // Good token => 200, no-store, no CORS, and no secret anywhere.
    let (code, r) = status_of(
        "GET",
        "/api/status",
        &[("Host", &host), (TOKEN_HEADER, TOKEN)],
        None,
    );
    assert_eq!(code, 200);
    assert_eq!(r.header("Cache-Control"), Some("no-store"));
    assert!(r.header("Access-Control-Allow-Origin").is_none());
    let body = r.into_string().unwrap();
    assert!(!body.contains(FAKE_KEY));
    // Wrong Host => 403 even with a valid token.
    let (code, _) = status_of(
        "GET",
        "/api/status",
        &[("Host", "localhost.evil.com"), (TOKEN_HEADER, TOKEN)],
        None,
    );
    assert_eq!(code, 403);
    // Evil Origin => 403.
    let (code, _) = status_of(
        "GET",
        "/api/status",
        &[
            ("Host", &host),
            (TOKEN_HEADER, TOKEN),
            ("Origin", "http://evil.com"),
        ],
        None,
    );
    assert_eq!(code, 403);
    // CSP on the page.
    let (code, r) = status_of("GET", "/", &[("Host", &host)], None);
    assert_eq!(code, 200);
    assert_eq!(r.header("Content-Security-Policy"), Some(CSP));
    assert!(r.header("Access-Control-Allow-Origin").is_none());
    // Save a fake secret, then prove it appears nowhere.
    let (code, r) = status_of(
        "PUT",
        "/api/secrets/LLM_API_KEY",
        &[
            ("Host", &host),
            (TOKEN_HEADER, TOKEN),
            ("Content-Type", "application/json"),
        ],
        Some(&json!({"value": FAKE_KEY}).to_string()),
    );
    assert_eq!(code, 200);
    assert!(!r.into_string().unwrap().contains(FAKE_KEY));
    let (code, r) = status_of(
        "GET",
        "/api/status",
        &[("Host", &host), (TOKEN_HEADER, TOKEN)],
        None,
    );
    assert_eq!(code, 200);
    let body = r.into_string().unwrap();
    assert!(!body.contains(FAKE_KEY));
    // The banner never carries a secret either.
    assert!(!server::banner(port, TOKEN).contains(FAKE_KEY));
    // An oversized body is 413, not an empty body parsed as 400.
    let oversized = format!("{{\"raw\":\"{}\"}}", "x".repeat(MAX_BODY));
    let (code, _) = status_of(
        "POST",
        "/api/skills",
        &[
            ("Host", &host),
            (TOKEN_HEADER, TOKEN),
            ("Content-Type", "application/json"),
        ],
        Some(&oversized),
    );
    assert_eq!(code, 413);
    drop(handle);
}

// ---------- CLI parser ----------

#[test]
fn serve_is_parsed_and_other_commands_are_unchanged() {
    use crate::check::{parse_args, parse_invocation, Cmd, USAGE};
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_args(&args(&["serve"])),
        Ok(Cmd::Serve {
            port: DEFAULT_PORT,
            no_open: false
        })
    );
    assert_eq!(
        parse_args(&args(&["serve", "--no-open", "--port", "8080"])),
        Ok(Cmd::Serve {
            port: 8080,
            no_open: true
        })
    );
    assert_eq!(
        parse_args(&args(&["serve", "--port", "0"])),
        Ok(Cmd::Serve {
            port: 0,
            no_open: false
        })
    );
    for bad in [
        &["serve", "--port"][..],
        &["serve", "--port", "x"],
        &["serve", "--port", "1", "--port", "2"],
        &["serve", "--no-open", "--no-open"],
        &["serve", "extra"],
        &["serve", "--json"],
    ] {
        assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
    }
    // `--json` with serve is a usage error, never JSON output.
    assert_eq!(parse_invocation(&args(&["serve", "--json"])), Err(USAGE));
    // Existing commands keep working.
    assert_eq!(parse_args(&args(&[])), Ok(Cmd::Tui));
    assert_eq!(
        parse_args(&args(&["check"])),
        Ok(Cmd::Check { live: false })
    );
    assert_eq!(parse_args(&args(&["init"])), Ok(Cmd::Init { force: false }));
    assert_eq!(parse_args(&args(&["--version"])), Ok(Cmd::Version));
    assert_eq!(parse_args(&args(&["--help"])), Ok(Cmd::Help));
    assert!(USAGE.contains("skillgen serve [--port N] [--no-open]"));
}

#[test]
fn cache_dir_resolution_order() {
    let get = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| v.to_string())
        }
    };
    assert_eq!(
        cache_dir(get(&[("SKILLGEN_CACHE_DIR", "/c")])),
        Some(PathBuf::from("/c"))
    );
    assert_eq!(
        cache_dir(get(&[("XDG_CACHE_HOME", "/x")])),
        Some(PathBuf::from("/x/skillgen"))
    );
    assert_eq!(
        cache_dir(get(&[("HOME", "/h")])),
        Some(PathBuf::from("/h/.cache/skillgen"))
    );
    assert_eq!(
        cache_dir(get(&[("LOCALAPPDATA", "C:/l")])),
        Some(PathBuf::from("C:/l").join("skillgen"))
    );
    assert_eq!(cache_dir(get(&[])), None);
}

#[test]
fn idle_timeout_uses_the_last_authenticated_request() {
    use std::time::{Duration, Instant};
    let last = Instant::now();
    assert!(!server::idle_expired(
        last,
        last + Duration::from_secs(super::IDLE_TIMEOUT_SECS - 1),
        Duration::from_secs(super::IDLE_TIMEOUT_SECS)
    ));
    assert!(server::idle_expired(
        last,
        last + Duration::from_secs(super::IDLE_TIMEOUT_SECS),
        Duration::from_secs(super::IDLE_TIMEOUT_SECS)
    ));
}
