//! Client for the AI provider: an OpenAI-compatible HTTP gateway (LLM API, any compatible
//! endpoint, OpenCode Go).
//!
//! The public entry points are [`chat`] and [`Config::from_lookup`]. Skillgen only talks to AI
//! through API keys; subscription CLIs are not supported.

pub const DEFAULT_BASE_URL: &str = "https://api.llmapi.ai";
pub const DEFAULT_MODEL: &str = "gpt-4o";
/// Base of the OpenCode Go endpoint; requests go to `{base}/v1/chat/completions`.
pub const DEFAULT_OPENCODE_BASE_URL: &str = "https://opencode.ai/inference/go/openai";
/// Every provider name accepted by `SKILLGEN_PROVIDER`, in the order the messages list them.
pub const PROVIDER_NAMES: [&str; 3] = ["llmapi", "openai-compatible", "opencode-go"];

/// Which AI answers. `LlmApi` is the default and behaves exactly like the first release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    LlmApi,
    OpenAiCompatible,
    OpenCodeGo,
}

impl Provider {
    pub fn parse(name: &str) -> Result<Self, LlmError> {
        match name.trim() {
            "llmapi" => Ok(Provider::LlmApi),
            "openai-compatible" => Ok(Provider::OpenAiCompatible),
            "opencode-go" => Ok(Provider::OpenCodeGo),
            other => Err(LlmError::UnknownProvider(other.to_string())),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::LlmApi => "llmapi",
            Provider::OpenAiCompatible => "openai-compatible",
            Provider::OpenCodeGo => "opencode-go",
        }
    }

    /// Environment variable holding the key this provider needs.
    pub fn key_var(self) -> Option<&'static str> {
        match self {
            Provider::OpenCodeGo => Some("OPENCODE_API_KEY"),
            _ => Some("LLM_API_KEY"),
        }
    }

    pub fn requires_key(self) -> bool {
        self.key_var().is_some()
    }
}

#[derive(Clone)]
pub struct Config {
    pub provider: Provider,
    /// Gateway base URL; `None` only before `openai-compatible` validation.
    pub base_url: Option<String>,
    /// Gateway key.
    pub api_key: Option<String>,
    /// Explicit model; defaults to [`DEFAULT_MODEL`].
    pub model: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("model", &self.model)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub content: String,
    pub usage: Option<Usage>,
}

#[derive(Debug)]
pub enum LlmError {
    /// `LLM_API_KEY` is unset (the `llmapi` and `openai-compatible` providers).
    MissingKey,
    /// Another required key is unset (the variable is named).
    MissingKeyVar(&'static str),
    /// `openai-compatible` needs an explicit base URL.
    MissingBaseUrl,
    /// Unknown `SKILLGEN_PROVIDER` name; the message lists the valid ones.
    UnknownProvider(String),
    Http {
        status: u16,
        body: String,
    },
    Transport(String),
    BadResponse(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::MissingKey => write!(f, "LLM_API_KEY is not set"),
            LlmError::MissingKeyVar(v) => write!(f, "{v} is not set"),
            LlmError::MissingBaseUrl => write!(
                f,
                "LLM_API_BASE_URL is not set; the openai-compatible provider needs a base URL (set LLM_API_BASE_URL or base_url in skillgen.toml)"
            ),
            LlmError::UnknownProvider(name) => write!(
                f,
                "unknown provider \"{name}\"; valid providers: {}",
                PROVIDER_NAMES.join(", ")
            ),
            LlmError::Http { status, body } => {
                write!(f, "gateway returned HTTP {status}: {body}")
            }
            LlmError::Transport(e) => write!(f, "could not reach the gateway: {e}"),
            LlmError::BadResponse(e) => write!(f, "unexpected gateway response: {e}"),
        }
    }
}

impl std::error::Error for LlmError {}

impl Config {
    /// Build from a variable lookup (testable without touching the process env).
    ///
    /// `SKILLGEN_PROVIDER` selects the provider (env > config file > `llmapi`, the caller's
    /// lookup already applies that order).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, LlmError> {
        let lookup = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let provider = match lookup("SKILLGEN_PROVIDER") {
            Some(name) => Provider::parse(&name)?,
            None => Provider::LlmApi,
        };
        let base_url = match provider {
            Provider::LlmApi => {
                Some(lookup("LLM_API_BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.to_string()))
            }
            Provider::OpenAiCompatible => {
                Some(lookup("LLM_API_BASE_URL").ok_or(LlmError::MissingBaseUrl)?)
            }
            Provider::OpenCodeGo => Some(
                lookup("LLM_API_BASE_URL").unwrap_or_else(|| DEFAULT_OPENCODE_BASE_URL.to_string()),
            ),
        };
        let api_key = match provider.key_var() {
            Some(var) => Some(lookup(var).ok_or(if var == "LLM_API_KEY" {
                LlmError::MissingKey
            } else {
                LlmError::MissingKeyVar(var)
            })?),
            None => None,
        };
        let model = Some(lookup("LLM_API_MODEL").unwrap_or_else(|| DEFAULT_MODEL.to_string()));
        Ok(Self {
            provider,
            base_url,
            api_key,
            model,
        })
    }

    pub fn from_env() -> Result<Self, LlmError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Model sent to an HTTP gateway: the explicit one, else [`DEFAULT_MODEL`].
    fn http_model(&self) -> &str {
        self.model.as_deref().unwrap_or(DEFAULT_MODEL)
    }
}

/// The opaque `x-opencode-session` id: one per process, from pid + nanosecond clock in hex.
pub fn opencode_session_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{:x}{:x}", std::process::id(), nanos)
    })
}

pub fn chat(cfg: &Config, system: &str, user: &str) -> Result<Reply, LlmError> {
    let base = cfg.base_url.as_deref().ok_or(LlmError::MissingBaseUrl)?;
    let key = cfg.api_key.as_deref().ok_or(LlmError::MissingKey)?;
    let url = format!("{}/v1/chat/completions", base.trim_end_matches('/'));
    let payload = serde_json::json!({
        "model": cfg.http_model(),
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
    });
    let mut request = ureq::post(&url).set("Authorization", &format!("Bearer {key}"));
    if cfg.provider == Provider::OpenCodeGo {
        request = request.set("x-opencode-session", opencode_session_id());
    }
    let resp = match request.send_json(payload) {
        Ok(r) => r,
        Err(ureq::Error::Status(status, r)) => {
            let body = r.into_string().unwrap_or_default();
            return Err(LlmError::Http { status, body });
        }
        Err(e) => return Err(LlmError::Transport(e.to_string())),
    };
    let v: serde_json::Value = resp
        .into_json()
        .map_err(|e| LlmError::BadResponse(e.to_string()))?;
    let content = v["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| LlmError::BadResponse("missing choices[0].message.content".into()))?
        .to_string();
    let usage = v.get("usage").and_then(|u| {
        Some(Usage {
            prompt_tokens: u.get("prompt_tokens")?.as_u64()?,
            completion_tokens: u.get("completion_tokens")?.as_u64()?,
            total_tokens: u.get("total_tokens")?.as_u64()?,
        })
    });
    Ok(Reply { content, usage })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// One-shot mock: returns (base_url, join handle yielding the raw request).
    fn mock(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let h = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(i) = text.find("\r\n\r\n") {
                    let len = text[..i]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if buf.len() >= i + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            s.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (url, h)
    }

    fn cfg(base: &str) -> Config {
        Config {
            provider: Provider::LlmApi,
            base_url: Some(base.to_string()),
            api_key: Some("sk-secret".into()),
            model: Some("gpt-4o".into()),
        }
    }

    const OK: &str = r#"{"choices":[{"message":{"role":"assistant","content":"hello"}}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}"#;

    #[test]
    fn sends_openai_compatible_request_and_parses_reply() {
        let (url, h) = mock("200 OK", OK);
        let reply = chat(&cfg(&url), "be brief", "hi").unwrap();
        assert_eq!(reply.content, "hello");
        assert_eq!(
            reply.usage,
            Some(Usage {
                prompt_tokens: 3,
                completion_tokens: 2,
                total_tokens: 5
            })
        );
        let req = h.join().unwrap();
        assert!(
            req.starts_with("POST /v1/chat/completions HTTP/1.1"),
            "{req}"
        );
        assert!(req
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-secret"));
        assert!(
            !req.to_ascii_lowercase().contains("x-opencode-session"),
            "{req}"
        );
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "gpt-4o");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "be brief");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "hi");
    }

    #[test]
    fn trailing_slash_in_base_url_is_tolerated() {
        let (url, h) = mock("200 OK", OK);
        chat(&cfg(&format!("{url}/")), "s", "u").unwrap();
        assert!(h.join().unwrap().starts_with("POST /v1/chat/completions "));
    }

    #[test]
    fn usage_is_optional() {
        let (url, _h) = mock("200 OK", r#"{"choices":[{"message":{"content":"x"}}]}"#);
        assert_eq!(chat(&cfg(&url), "s", "u").unwrap().usage, None);
    }

    #[test]
    fn http_error_carries_status_and_body() {
        let (url, _h) = mock("401 Unauthorized", r#"{"error":"bad key"}"#);
        match chat(&cfg(&url), "s", "u").unwrap_err() {
            LlmError::Http { status, body } => {
                assert_eq!(status, 401);
                assert!(body.contains("bad key"));
            }
            e => panic!("unexpected {e:?}"),
        }
    }

    #[test]
    fn malformed_body_is_bad_response() {
        let (url, _h) = mock("200 OK", r#"{"nope":1}"#);
        assert!(matches!(
            chat(&cfg(&url), "s", "u").unwrap_err(),
            LlmError::BadResponse(_)
        ));
    }

    #[test]
    fn config_requires_key_and_applies_defaults() {
        assert!(matches!(
            Config::from_lookup(|_| None),
            Err(LlmError::MissingKey)
        ));
        assert!(matches!(
            Config::from_lookup(|k| (k == "LLM_API_KEY").then(|| "  ".into())),
            Err(LlmError::MissingKey)
        ));
        let c = Config::from_lookup(|k| (k == "LLM_API_KEY").then(|| "k".into())).unwrap();
        assert_eq!(c.provider, Provider::LlmApi);
        assert_eq!(
            (c.base_url.as_deref(), c.model.as_deref()),
            (Some(DEFAULT_BASE_URL), Some(DEFAULT_MODEL))
        );
        let c = Config::from_lookup(|k| match k {
            "LLM_API_KEY" => Some("k".into()),
            "LLM_API_BASE_URL" => Some("http://x".into()),
            "LLM_API_MODEL" => Some("m".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            (c.base_url.as_deref(), c.model.as_deref()),
            (Some("http://x"), Some("m"))
        );
    }

    #[test]
    fn every_provider_name_parses_and_unknown_lists_the_valid_names() {
        let expected = ["llmapi", "openai-compatible", "opencode-go"];
        assert_eq!(PROVIDER_NAMES.as_slice(), expected.as_slice());
        for name in expected {
            assert_eq!(Provider::parse(name).unwrap().name(), name);
        }
        let e = Provider::parse("nope").unwrap_err().to_string();
        for name in expected {
            assert!(e.contains(name), "{e}");
        }
        assert!(matches!(
            Config::from_lookup(|k| (k == "SKILLGEN_PROVIDER").then(|| "nope".into())).map(|_| ()),
            Err(LlmError::UnknownProvider(_))
        ));
    }

    #[test]
    fn removed_subscription_providers_fail_with_the_three_valid_names() {
        for removed in ["claude-cli", "codex-cli"] {
            let e = Provider::parse(removed).unwrap_err().to_string();
            assert!(e.contains(removed), "{e}");
            for name in ["llmapi", "openai-compatible", "opencode-go"] {
                assert!(e.contains(name), "{e}");
            }
            let err =
                Config::from_lookup(|k| (k == "SKILLGEN_PROVIDER").then(|| removed.to_string()))
                    .unwrap_err()
                    .to_string();
            assert!(err.contains("unknown provider"), "{err}");
            for name in ["llmapi", "openai-compatible", "opencode-go"] {
                assert!(err.contains(name), "{err}");
            }
        }
    }

    #[test]
    fn provider_selects_key_model_and_base() {
        // OpenCode Go needs its own key variable.
        assert!(matches!(
            Config::from_lookup(|k| (k == "SKILLGEN_PROVIDER").then(|| "opencode-go".into())),
            Err(LlmError::MissingKeyVar("OPENCODE_API_KEY"))
        ));
        let c = Config::from_lookup(|k| match k {
            "SKILLGEN_PROVIDER" => Some("opencode-go".into()),
            "OPENCODE_API_KEY" => Some("oc_sk_sentinel".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(c.base_url.as_deref(), Some(DEFAULT_OPENCODE_BASE_URL));
        assert_eq!(c.model.as_deref(), Some(DEFAULT_MODEL));
        // openai-compatible requires an explicit base URL.
        assert!(matches!(
            Config::from_lookup(|k| match k {
                "SKILLGEN_PROVIDER" => Some("openai-compatible".into()),
                "LLM_API_KEY" => Some("k".into()),
                _ => None,
            }),
            Err(LlmError::MissingBaseUrl)
        ));
    }

    #[test]
    fn opencode_go_sends_the_session_header_and_bearer_key() {
        let c = Config {
            provider: Provider::OpenCodeGo,
            base_url: None,
            api_key: Some("oc_sk_sentinel".into()),
            model: Some(DEFAULT_MODEL.into()),
        };
        let (url, h) = mock("200 OK", OK);
        let c = Config {
            base_url: Some(url),
            ..c
        };
        chat(&c, "s", "u").unwrap();
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /v1/chat/completions "), "{req}");
        let lower = req.to_ascii_lowercase();
        assert!(
            lower.contains("authorization: bearer oc_sk_sentinel"),
            "{req}"
        );
        let id = opencode_session_id();
        assert!(!id.is_empty());
        assert_eq!(
            id,
            opencode_session_id(),
            "the id must be stable per process"
        );
        assert!(
            lower.contains(&format!("x-opencode-session: {id}")),
            "{req}"
        );
    }

    #[test]
    fn debug_never_prints_the_key() {
        let c = Config {
            api_key: Some("sk-secret".into()),
            ..cfg("http://x")
        };
        let d = format!("{c:?}");
        assert!(!d.contains("sk-secret"), "{d}");
        assert!(d.contains("redacted"), "{d}");
    }
}
