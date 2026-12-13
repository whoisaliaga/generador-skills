//! Client for the LLM API gateway (OpenAI-compatible chat completions).

pub const DEFAULT_BASE_URL: &str = "https://api.llmapi.ai";
pub const DEFAULT_MODEL: &str = "gpt-4o";

#[derive(Clone)]
pub struct Config {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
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
    MissingKey,
    Http { status: u16, body: String },
    Transport(String),
    BadResponse(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::MissingKey => write!(f, "LLM_API_KEY is not set"),
            LlmError::Http { status, body } => write!(f, "gateway returned HTTP {status}: {body}"),
            LlmError::Transport(e) => write!(f, "could not reach the gateway: {e}"),
            LlmError::BadResponse(e) => write!(f, "unexpected gateway response: {e}"),
        }
    }
}

impl std::error::Error for LlmError {}

impl Config {
    /// Build from a variable lookup (testable without touching the process env).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, LlmError> {
        let api_key = get("LLM_API_KEY")
            .filter(|k| !k.trim().is_empty())
            .ok_or(LlmError::MissingKey)?;
        Ok(Self {
            base_url: get("LLM_API_BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.to_string()),
            api_key,
            model: get("LLM_API_MODEL").unwrap_or_else(|| DEFAULT_MODEL.to_string()),
        })
    }

    pub fn from_env() -> Result<Self, LlmError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }
}

pub fn chat(cfg: &Config, system: &str, user: &str) -> Result<Reply, LlmError> {
    let url = format!("{}/v1/chat/completions", cfg.base_url.trim_end_matches('/'));
    let payload = serde_json::json!({
        "model": cfg.model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
    });
    let resp = ureq::post(&url)
        .set("Authorization", &format!("Bearer {}", cfg.api_key))
        .send_json(payload);
    let resp = match resp {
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
            base_url: base.to_string(),
            api_key: "sk-secret".into(),
            model: "gpt-4o".into(),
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
        assert_eq!(
            (c.base_url.as_str(), c.model.as_str()),
            (DEFAULT_BASE_URL, DEFAULT_MODEL)
        );
        let c = Config::from_lookup(|k| match k {
            "LLM_API_KEY" => Some("k".into()),
            "LLM_API_BASE_URL" => Some("http://x".into()),
            "LLM_API_MODEL" => Some("m".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!((c.base_url.as_str(), c.model.as_str()), ("http://x", "m"));
    }

    #[test]
    fn debug_never_prints_the_key() {
        assert!(!format!("{:?}", cfg("http://x")).contains("sk-secret"));
    }
}
