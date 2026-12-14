//! HTTP plumbing shared by the router and the tiny_http adapter: the request/response shapes, the
//! security headers, the Host/Origin allow-list, the body limit and the JSON envelope.
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

/// Largest accepted request body.
pub const MAX_BODY: usize = 1024 * 1024;
/// The header the React app sends the per-run token in.
pub const TOKEN_HEADER: &str = "X-Skillgen-Token";
/// Exact CSP from `docs/web-api.md`; no inline scripts, no third-party hosts.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// One failure, mapped to the envelope and status code of the contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// Extra machine-readable data (the lint object for `422 lint_errors`).
    pub details: Option<Value>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, "bad_request", message)
    }
    pub fn unauthorized() -> Self {
        Self::new(
            401,
            "unauthorized",
            "missing or invalid X-Skillgen-Token header",
        )
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, "forbidden_origin", message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, "not_found", message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(409, "conflict", message)
    }
    pub fn too_large() -> Self {
        Self::new(413, "too_large", "request body is larger than 1 MiB")
    }
    pub fn unsupported_media() -> Self {
        Self::new(
            415,
            "unsupported_media_type",
            "request body must be application/json",
        )
    }
    pub fn lint_errors(message: impl Into<String>, details: Value) -> Self {
        Self {
            status: 422,
            code: "lint_errors",
            message: message.into(),
            details: Some(details),
        }
    }
    pub fn busy() -> Self {
        Self::new(429, "busy", "two jobs are already running; try again")
    }
    pub fn provider_error(message: impl Into<String>) -> Self {
        Self::new(502, "provider_error", message)
    }
    pub fn not_configured(message: impl Into<String>) -> Self {
        Self::new(503, "not_configured", message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "internal", message)
    }
    pub fn method_not_allowed() -> Self {
        Self::new(405, "method_not_allowed", "method not allowed")
    }

    /// `{"ok": false, "error": {"code", "message"[, "details"]}}`
    pub fn body(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(details) = &self.details {
            error["details"] = details.clone();
        }
        json!({ "ok": false, "error": error })
    }
}

/// A request as the router sees it; the tiny_http adapter builds one of these.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    /// Header names keep their original case; lookups are case-insensitive.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn new(method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Self {
        Self {
            method: method.to_string(),
            path: path.to_string(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: body.to_vec(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Content-Type without parameters, lowercased.
    pub fn content_type(&self) -> Option<String> {
        self.header("Content-Type")
            .map(|v| v.split(';').next().unwrap_or("").trim().to_lowercase())
    }

    /// Parse a JSON body with `deny_unknown_fields` on the target type. Enforces the 1 MiB limit
    /// and the `application/json` requirement; a malformed body or an unknown field is
    /// `400 bad_request`. An empty body parses only when the caller asked for that.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, ApiError> {
        if self.body.len() > MAX_BODY {
            return Err(ApiError::too_large());
        }
        if self.body.is_empty() {
            return Err(ApiError::bad_request("request body is empty"));
        }
        if self.content_type().as_deref() != Some("application/json") {
            return Err(ApiError::unsupported_media());
        }
        serde_json::from_slice(&self.body).map_err(|e| ApiError::bad_request(e.to_string()))
    }

    /// Optional JSON body: an empty body uses `T::default()` and needs no Content-Type.
    pub fn json_or_default<T: DeserializeOwned + Default>(&self) -> Result<T, ApiError> {
        if self.body.is_empty() {
            return Ok(T::default());
        }
        self.json()
    }
}

/// A response the adapter writes out. Static pages get the security headers too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    fn with_json_headers(status: u16, value: &Value) -> Self {
        Self {
            status,
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("Cache-Control".into(), "no-store".into()),
            ],
            body: value.to_string().into_bytes(),
        }
    }

    pub fn api_ok(data: Value) -> Self {
        Self::with_json_headers(200, &json!({ "ok": true, "data": data }))
    }

    pub fn api_error(error: &ApiError) -> Self {
        Self::with_json_headers(error.status, &error.body())
    }

    /// A static page/file: the exact CSP plus the three hardening headers.
    pub fn static_page(content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            headers: vec![
                ("Content-Type".into(), content_type.to_string()),
                ("Content-Security-Policy".into(), CSP.into()),
                ("X-Content-Type-Options".into(), "nosniff".into()),
                ("Referrer-Policy".into(), "no-referrer".into()),
                ("X-Frame-Options".into(), "DENY".into()),
            ],
            body,
        }
    }

    pub fn plain(status: u16, text: &str) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// `Host` values the server answers to. Anything else is a DNS-rebinding attempt.
pub fn allowed_hosts(port: u16) -> [String; 2] {
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
}

/// `Origin` values the server accepts; a request without `Origin` is fine (same-origin fetch).
pub fn allowed_origins(port: u16) -> [String; 2] {
    [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ]
}

/// Reject a request whose `Host` is not the loopback host:port or whose present `Origin` is not
/// the loopback app origin. A missing `Host` is rejected too.
pub fn check_host_origin(
    host: Option<&str>,
    origin: Option<&str>,
    port: u16,
) -> Result<(), ApiError> {
    let host_ok = host.is_some_and(|h| allowed_hosts(port).iter().any(|a| a == h));
    if !host_ok {
        return Err(ApiError::forbidden(
            "host is not the local skillgen address",
        ));
    }
    if let Some(origin) = origin {
        if !allowed_origins(port).iter().any(|a| a == origin) {
            return Err(ApiError::forbidden("origin is not the local skillgen app"));
        }
    }
    Ok(())
}

/// `true` when any response header is an `Access-Control-*` header (there must never be one).
pub fn has_cors_header(response: &HttpResponse) -> bool {
    response
        .headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("access-control-"))
}
