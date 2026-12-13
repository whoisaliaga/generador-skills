//! Web search as a second source: used only for claims the registries cannot verify.
//! Every hit carries the URL it came from, so a verdict built on it can cite a real page.
use crate::ResearchError;
use std::time::Duration;

pub const DEFAULT_TAVILY_URL: &str = "https://api.tavily.com";
/// Per-hit content is cut to this many characters to keep prompts small.
pub const MAX_CONTENT_CHARS: usize = 1500;
pub const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub content: String,
    pub score: Option<f64>,
}

pub trait WebSearch {
    fn search(&self, query: &str, max_results: usize) -> Result<Vec<Hit>, ResearchError>;
}

/// Tavily search client. The key is private and `Debug` never shows it.
pub struct Tavily {
    pub base_url: String,
    api_key: String,
}

impl Tavily {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            base_url: DEFAULT_TAVILY_URL.into(),
            api_key: api_key.into(),
        }
    }
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }
}

impl std::fmt::Debug for Tavily {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tavily")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

fn clip(text: &str) -> String {
    let t = text.trim();
    match t.char_indices().nth(MAX_CONTENT_CHARS) {
        Some((i, _)) => t[..i].to_string(),
        None => t.to_string(),
    }
}

impl WebSearch for Tavily {
    fn search(&self, query: &str, max_results: usize) -> Result<Vec<Hit>, ResearchError> {
        let url = format!("{}/search", self.base_url.trim_end_matches('/'));
        let body = serde_json::json!({"query": query, "max_results": max_results, "search_depth": "basic"});
        let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
        let resp = agent
            .post(&url)
            .set("User-Agent", crate::USER_AGENT)
            .set("Authorization", &format!("Bearer {}", self.api_key))
            .send_json(body);
        // Error bodies are dropped unread: they may echo the key.
        let v: serde_json::Value = match resp {
            Ok(r) => r
                .into_json()
                .map_err(|e| ResearchError::BadResponse(e.to_string()))?,
            Err(ureq::Error::Status(status, _)) => return Err(ResearchError::Http { status, url }),
            Err(e) => return Err(ResearchError::Transport(e.kind().to_string())),
        };
        let results = v
            .get("results")
            .and_then(|r| r.as_array())
            .ok_or_else(|| ResearchError::BadResponse("missing results".into()))?;
        let field =
            |r: &serde_json::Value, k: &str| r.get(k).and_then(|x| x.as_str()).map(str::to_string);
        Ok(results
            .iter()
            .filter_map(|r| {
                let url = field(r, "url").filter(|u| !u.trim().is_empty())?;
                Some(Hit {
                    title: field(r, "title").unwrap_or_default().trim().to_string(),
                    url,
                    content: clip(&field(r, "content").unwrap_or_default()),
                    score: r.get("score").and_then(|s| s.as_f64()),
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const KEY: &str = "tvly-super-secret-123";

    /// One-shot mock that reads the full request (head + body) and answers `status` + `body`.
    fn mock(status: &'static str, body: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let k = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..k]);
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
                if k == 0 {
                    break;
                }
            }
            let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            s.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (url, h)
    }

    fn body_of(req: &str) -> serde_json::Value {
        serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[test]
    fn search_posts_query_with_bearer_and_parses_hits() {
        let reply = r#"{"query":"q","results":[
            {"title":"Clap 4.6","url":"https://docs.rs/clap","content":"  clap 4.6.10 released  ","score":0.91},
            {"title":"No score","url":"https://e.x/2","content":"c2"},
            {"title":"broken, no url","content":"x"}
        ]}"#;
        let (url, h) = mock("200 OK", reply.into());
        let hits = Tavily::new(KEY)
            .with_base_url(format!("{url}/"))
            .search("clap latest version", 3)
            .unwrap();
        assert_eq!(
            hits,
            vec![
                Hit {
                    title: "Clap 4.6".into(),
                    url: "https://docs.rs/clap".into(),
                    content: "clap 4.6.10 released".into(),
                    score: Some(0.91)
                },
                Hit {
                    title: "No score".into(),
                    url: "https://e.x/2".into(),
                    content: "c2".into(),
                    score: None
                },
            ]
        );
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /search HTTP/1.1"), "{req}");
        let lower = req.to_ascii_lowercase();
        assert!(
            lower.contains(&format!("authorization: bearer {KEY}")),
            "{req}"
        );
        assert!(lower.contains("content-type: application/json"), "{req}");
        assert_eq!(
            body_of(&req),
            serde_json::json!({"query":"clap latest version","max_results":3,"search_depth":"basic"})
        );
    }

    #[test]
    fn content_is_trimmed_to_the_limit_on_char_boundaries() {
        let long = "ñ".repeat(MAX_CONTENT_CHARS + 50);
        let reply = serde_json::json!({"results":[{"title":"t","url":"https://u","content":long}]})
            .to_string();
        let (url, _h) = mock("200 OK", reply);
        let hits = Tavily::new(KEY).with_base_url(url).search("q", 1).unwrap();
        assert_eq!(hits[0].content.chars().count(), MAX_CONTENT_CHARS);
    }

    #[test]
    fn rejected_key_is_an_http_error_without_key_or_body() {
        for (status, code) in [("401 Unauthorized", 401), ("403 Forbidden", 403)] {
            let (url, _h) = mock(status, format!("{{\"detail\":\"bad key {KEY}\"}}"));
            let err = Tavily::new(KEY)
                .with_base_url(url)
                .search("q", 1)
                .unwrap_err();
            assert!(
                matches!(err, ResearchError::Http { status, .. } if status == code),
                "{err:?}"
            );
            for text in [err.to_string(), format!("{err:?}")] {
                assert!(
                    !text.contains("super-secret") && !text.contains("bad key"),
                    "leak: {text}"
                );
            }
        }
    }

    #[test]
    fn missing_results_is_bad_response() {
        let (url, _h) = mock("200 OK", r#"{"answer":"x"}"#.into());
        assert!(matches!(
            Tavily::new(KEY).with_base_url(url).search("q", 1),
            Err(ResearchError::BadResponse(_))
        ));
    }

    #[test]
    fn debug_redacts_the_key() {
        let t = Tavily::new(KEY).with_base_url("http://127.0.0.1:9");
        let d = format!("{t:?}");
        assert!(!d.contains("super-secret") && !d.contains(KEY), "{d}");
        assert!(
            d.contains("http://127.0.0.1:9") && d.contains("redacted"),
            "{d}"
        );
        assert_eq!(Tavily::new(KEY).base_url, DEFAULT_TAVILY_URL);
    }

    /// Real Tavily search; spends 1 credit. Run: TAVILY_API_KEY=... cargo test -p skillgen-research -- --ignored live_tavily
    #[test]
    #[ignore = "needs network and TAVILY_API_KEY; spends 1 credit"]
    fn live_tavily_returns_hits_with_urls() {
        let key = std::env::var("TAVILY_API_KEY").expect("TAVILY_API_KEY not set");
        let hits = Tavily::new(key)
            .search("clap rust crate latest version", 2)
            .unwrap_or_else(|e| panic!("search failed: {e}"));
        assert!(!hits.is_empty() && hits.iter().all(|h| h.url.starts_with("http")));
        for h in hits {
            println!("{} {}", h.title, h.url);
        }
    }
}
