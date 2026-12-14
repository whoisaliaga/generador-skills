//! The tiny_http server loop: bind loopback only, print the token link, open the browser, and
//! exit after the idle timeout without an authenticated request.
use crate::web::http::{HttpRequest, HttpResponse};
use crate::web::{cache_dir, router, token, EnvView, SharedState};
use crate::FileConfig;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// `true` from `last` + `idle` on.
pub fn idle_expired(last: Instant, now: Instant, idle: Duration) -> bool {
    now.duration_since(last) >= idle
}

/// Bind `127.0.0.1:{port}`; `port == 0` and a busy port both end on a random free port.
pub fn bind(port: u16) -> Result<(tiny_http::Server, u16), String> {
    let server = tiny_http::Server::http(("127.0.0.1", port))
        .or_else(|_| tiny_http::Server::http("127.0.0.1:0"))
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let actual = match server.server_addr() {
        tiny_http::ListenAddr::IP(addr) => addr.port(),
        _ => port,
    };
    Ok((server, actual))
}

/// Read a request body up to `limit` bytes; `None` when it is larger.
fn read_body(req: &mut tiny_http::Request, limit: usize) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    let reader = req.as_reader();
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                body.extend_from_slice(&chunk[..n]);
                if body.len() > limit {
                    return None;
                }
            }
            Err(_) => break,
        }
    }
    Some(body)
}

fn to_http_request(mut req: tiny_http::Request) -> (HttpRequest, tiny_http::Request) {
    let method = req.method().as_str().to_string();
    let path = req.url().to_string();
    let headers: Vec<(String, String)> = req
        .headers()
        .iter()
        .map(|h| (h.field.to_string(), h.value.to_string()))
        .collect();
    // An oversized body is replaced by an over-limit marker so the router answers 413.
    let body = read_body(&mut req, crate::web::http::MAX_BODY)
        .unwrap_or_else(|| vec![0u8; crate::web::http::MAX_BODY + 1]);
    (
        HttpRequest {
            method,
            path,
            headers,
            body,
        },
        req,
    )
}

fn write_response(req: tiny_http::Request, response: HttpResponse) {
    let mut out = tiny_http::Response::from_data(response.body).with_status_code(response.status);
    for (name, value) in response.headers {
        if let Ok(header) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            out = out.with_header(header);
        }
    }
    let _ = req.respond(out);
}

/// Whether a request counts for the idle timer: an authenticated `/api` call only.
fn authenticated(app: &crate::web::AppState, req: &HttpRequest) -> bool {
    let is_api = req.path == "/api" || req.path.starts_with("/api/");
    is_api
        && req
            .header(crate::web::http::TOKEN_HEADER)
            .is_some_and(|given| token::tokens_equal(given, &app.token))
}

/// Serve until the idle timeout elapses. Each request runs on its own thread.
pub fn run_server(server: tiny_http::Server, state: SharedState, idle: Duration) {
    let last = Arc::new(Mutex::new(Instant::now()));
    let shutdown = Arc::new(AtomicBool::new(false));
    loop {
        match server.recv_timeout(Duration::from_millis(250)) {
            Ok(Some(req)) => {
                let (request, raw) = to_http_request(req);
                if authenticated(&state, &request) {
                    if let Ok(mut last) = last.lock() {
                        *last = Instant::now();
                    }
                }
                let app = Arc::clone(&state);
                let stop = Arc::clone(&shutdown);
                std::thread::spawn(move || {
                    let response = router::handle(&app, request);
                    if stop.load(Ordering::SeqCst) {
                        // Shutting down: still answer what is in flight.
                    }
                    write_response(raw, response);
                });
            }
            Ok(None) => {}
            Err(_) => break,
        }
        let expired = last
            .lock()
            .map(|last| idle_expired(*last, Instant::now(), idle))
            .unwrap_or(false);
        if expired {
            shutdown.store(true, Ordering::SeqCst);
            break;
        }
    }
    server.unblock();
}

/// Print the link and its warning; the token is only ever on stdout, never in a log line.
pub fn banner(port: u16, token: &str) -> String {
    format!(
        "skillgen web: http://127.0.0.1:{port}/#token={token}\n\
         This link contains this session's token: do not share it or paste it anywhere.\n"
    )
}

/// Try to open the default browser; a failure is not an error.
pub fn open_browser(url: &str) {
    #[cfg(target_os = "linux")]
    let program = "xdg-open";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(target_os = "windows")]
    let program = "cmd";
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let mut command = {
        let _ = url;
        return;
    };
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new(program);
    #[cfg(target_os = "windows")]
    command.args(["/c", "start", ""]).arg(url);
    #[cfg(not(target_os = "windows"))]
    let mut command = std::process::Command::new(program);
    #[cfg(not(target_os = "windows"))]
    command.arg(url);
    let _ = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Current Unix seconds.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Fake engines that only exist so `AppState` is constructible before the real wiring.
fn config_dir() -> Option<PathBuf> {
    crate::userconfig::config_dir_once()
}

/// `skillgen serve [--port N] [--no-open]`: load the same config chain as the other commands,
/// then serve until the idle timeout.
pub fn serve(port: u16, no_open: bool) -> i32 {
    let shell = crate::web::snapshot_env();
    let dir = config_dir();
    if let Err(e) =
        crate::userconfig::load_env_chain(Path::new(concat!(".", "env")), dir.as_deref())
    {
        eprintln!("error: {e}");
        return 1;
    }
    let dotenv = crate::web::snapshot_env();
    let choice = crate::userconfig::choose_toml(Path::new("skillgen.toml"), dir.as_deref());
    let settings_path = choice.path.clone().unwrap_or_else(|| match &dir {
        Some(d) => crate::userconfig::config_path(d),
        None => PathBuf::from("skillgen.toml"),
    });
    let file = match FileConfig::load(&settings_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let out_dir = PathBuf::from(file.out_dir(|k| std::env::var(k).ok()));
    let cache = cache_dir(|k| std::env::var(k).ok()).unwrap_or_else(|| PathBuf::from(".cache"));
    let (server, port) = match bind(port) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let token = token::generate();
    let file_state = Arc::new(Mutex::new(file));
    let mut env: EnvView = crate::web::process_env(shell, dotenv);
    env.path_env = std::env::var("PATH").ok();
    let state = Arc::new(crate::web::AppState {
        token: token.clone(),
        port,
        out_dir,
        config_dir: dir,
        settings_path,
        cache_dir: cache,
        file: Arc::clone(&file_state),
        env,
        engines: crate::web::engine::real_engines(file_state),
        jobs: crate::web::jobs::Jobs::default(),
        analyses: Mutex::new(std::collections::HashMap::new()),
        clock: Box::new(unix_now),
    });
    print!("{}", banner(port, &token));
    let _ = std::io::Write::flush(&mut std::io::stdout());
    if !no_open {
        open_browser(&format!("http://127.0.0.1:{port}/#token={token}"));
    }
    run_server(
        server,
        state,
        Duration::from_secs(crate::web::IDLE_TIMEOUT_SECS),
    );
    0
}
