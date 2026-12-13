//! Market sources: official registries answer "what is the current version of X?".
//! Every finding carries the URL it came from; nothing is reported without a source.
use serde_json::Value;
pub mod web;
pub use web::{Hit, Tavily, WebSearch};

const USER_AGENT: &str = concat!("skillgen/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub subject: String,
    pub latest: String,
    pub source_url: String,
    /// Extra facts worth showing: deprecation, end-of-life, release date.
    pub note: Option<String>,
}

#[derive(Debug)]
pub enum ResearchError {
    Http { status: u16, url: String },
    Transport(String),
    BadResponse(String),
}

impl std::fmt::Display for ResearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResearchError::Http { status, url } => write!(f, "{url} returned HTTP {status}"),
            ResearchError::Transport(e) => write!(f, "request failed: {e}"),
            ResearchError::BadResponse(e) => write!(f, "unexpected response: {e}"),
        }
    }
}

impl std::error::Error for ResearchError {}

pub trait Source {
    fn name(&self) -> &'static str;
    /// `Ok(None)` means the source does not know the subject (HTTP 404).
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError>;
}

/// GET a JSON document. 404 is `Ok(None)`; other failures are errors.
fn get_json(url: &str, bearer: Option<&str>) -> Result<Option<Value>, ResearchError> {
    let mut req = ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/json");
    if let Some(t) = bearer {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    match req.call() {
        Ok(r) => r
            .into_json()
            .map(Some)
            .map_err(|e| ResearchError::BadResponse(e.to_string())),
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(ureq::Error::Status(status, _)) => Err(ResearchError::Http {
            status,
            url: url.to_string(),
        }),
        Err(e) => Err(ResearchError::Transport(e.to_string())),
    }
}

fn missing(what: &str) -> ResearchError {
    ResearchError::BadResponse(format!("missing {what}"))
}

fn s(v: &Value, path: &[&str]) -> Option<String> {
    let mut cur = v;
    for p in path {
        cur = cur.get(*p)?;
    }
    cur.as_str().map(str::to_string)
}

fn base(url: &str) -> &str {
    url.trim_end_matches('/')
}

pub struct CratesIo {
    pub base_url: String,
}
pub struct Npm {
    pub base_url: String,
}
pub struct PyPi {
    pub base_url: String,
}
pub struct GitHubReleases {
    pub base_url: String,
    pub token: Option<String>,
}
pub struct EndOfLife {
    pub base_url: String,
}

impl Default for CratesIo {
    fn default() -> Self {
        Self::new()
    }
}
impl Default for Npm {
    fn default() -> Self {
        Self::new()
    }
}
impl Default for PyPi {
    fn default() -> Self {
        Self::new()
    }
}
impl Default for EndOfLife {
    fn default() -> Self {
        Self::new()
    }
}

impl CratesIo {
    pub fn new() -> Self {
        Self {
            base_url: "https://crates.io".into(),
        }
    }
}
impl Npm {
    pub fn new() -> Self {
        Self {
            base_url: "https://registry.npmjs.org".into(),
        }
    }
}
impl PyPi {
    pub fn new() -> Self {
        Self {
            base_url: "https://pypi.org".into(),
        }
    }
}
impl GitHubReleases {
    pub fn new(token: Option<String>) -> Self {
        Self {
            base_url: "https://api.github.com".into(),
            token,
        }
    }
}
impl EndOfLife {
    pub fn new() -> Self {
        Self {
            base_url: "https://endoflife.date".into(),
        }
    }
}

impl Source for CratesIo {
    fn name(&self) -> &'static str {
        "crates.io"
    }
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
        let Some(v) = get_json(
            &format!("{}/api/v1/crates/{subject}", base(&self.base_url)),
            None,
        )?
        else {
            return Ok(None);
        };
        let latest = s(&v, &["crate", "max_stable_version"])
            .or_else(|| s(&v, &["crate", "newest_version"]))
            .ok_or_else(|| missing("crate.max_stable_version"))?;
        Ok(Some(Finding {
            subject: subject.into(),
            latest,
            source_url: format!("https://crates.io/crates/{subject}"),
            note: None,
        }))
    }
}
impl Source for Npm {
    fn name(&self) -> &'static str {
        "npm"
    }
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
        let path = subject.replace('/', "%2F");
        let Some(v) = get_json(&format!("{}/{path}/latest", base(&self.base_url)), None)? else {
            return Ok(None);
        };
        let latest = s(&v, &["version"]).ok_or_else(|| missing("version"))?;
        let note = s(&v, &["deprecated"]).map(|d| format!("deprecated: {d}"));
        Ok(Some(Finding {
            subject: subject.into(),
            latest,
            source_url: format!("https://www.npmjs.com/package/{subject}"),
            note,
        }))
    }
}
impl Source for PyPi {
    fn name(&self) -> &'static str {
        "pypi"
    }
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
        let Some(v) = get_json(
            &format!("{}/pypi/{subject}/json", base(&self.base_url)),
            None,
        )?
        else {
            return Ok(None);
        };
        let latest = s(&v, &["info", "version"]).ok_or_else(|| missing("info.version"))?;
        Ok(Some(Finding {
            subject: subject.into(),
            latest,
            source_url: format!("https://pypi.org/project/{subject}/"),
            note: None,
        }))
    }
}
impl Source for GitHubReleases {
    fn name(&self) -> &'static str {
        "github-releases"
    }
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
        if subject.split('/').filter(|p| !p.is_empty()).count() != 2 {
            return Err(ResearchError::BadResponse(format!(
                "github subject must be owner/repo, got '{subject}'"
            )));
        }
        let url = format!("{}/repos/{subject}/releases/latest", base(&self.base_url));
        let Some(v) = get_json(&url, self.token.as_deref())? else {
            return Ok(None);
        };
        let latest = s(&v, &["tag_name"]).ok_or_else(|| missing("tag_name"))?;
        let source_url = s(&v, &["html_url"])
            .unwrap_or_else(|| format!("https://github.com/{subject}/releases"));
        let note = s(&v, &["published_at"])
            .map(|d| format!("released {}", d.split('T').next().unwrap_or(&d)));
        Ok(Some(Finding {
            subject: subject.into(),
            latest,
            source_url,
            note,
        }))
    }
}
impl Source for EndOfLife {
    fn name(&self) -> &'static str {
        "endoflife.date"
    }
    fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
        let Some(v) = get_json(
            &format!("{}/api/{subject}.json", base(&self.base_url)),
            None,
        )?
        else {
            return Ok(None);
        };
        let first = v.get(0).ok_or_else(|| missing("first release cycle"))?;
        let latest = s(first, &["latest"]).ok_or_else(|| missing("latest"))?;
        let cycle = s(first, &["cycle"]).unwrap_or_default();
        let eol = match first.get("eol") {
            Some(Value::String(d)) => d.clone(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => "unknown".into(),
        };
        Ok(Some(Finding {
            subject: subject.into(),
            latest,
            source_url: format!("https://endoflife.date/{subject}"),
            note: Some(format!("cycle {cycle} end of life: {eol}")),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// One-shot mock server returning (base_url, handle yielding the raw request head).
    fn mock(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let h = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            while !String::from_utf8_lossy(&buf).contains("\r\n\r\n") {
                let n = sock.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            sock.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (url, h)
    }

    fn first_line(req: &str) -> &str {
        req.lines().next().unwrap()
    }

    #[test]
    fn crates_io_reports_max_stable_version_with_source_url() {
        let (url, h) = mock(
            "200 OK",
            r#"{"crate":{"max_stable_version":"1.2.3","newest_version":"2.0.0-rc.1"}}"#,
        );
        let f = CratesIo { base_url: url }.lookup("clap").unwrap().unwrap();
        assert_eq!(
            f,
            Finding {
                subject: "clap".into(),
                latest: "1.2.3".into(),
                source_url: "https://crates.io/crates/clap".into(),
                note: None
            }
        );
        let req = h.join().unwrap();
        assert_eq!(first_line(&req), "GET /api/v1/crates/clap HTTP/1.1");
        assert!(
            req.to_ascii_lowercase().contains("user-agent: skillgen/"),
            "crates.io requires a User-Agent"
        );
    }

    #[test]
    fn npm_reports_latest_and_deprecation() {
        let (url, h) = mock("200 OK", r#"{"version":"4.1.0","deprecated":"use other"}"#);
        let f = Npm { base_url: url }.lookup("@scope/pkg").unwrap().unwrap();
        assert_eq!(f.latest, "4.1.0");
        assert_eq!(f.source_url, "https://www.npmjs.com/package/@scope/pkg");
        assert_eq!(f.note.as_deref(), Some("deprecated: use other"));
        assert_eq!(
            first_line(&h.join().unwrap()),
            "GET /@scope%2Fpkg/latest HTTP/1.1"
        );
    }

    #[test]
    fn pypi_reports_latest() {
        let (url, h) = mock("200 OK", r#"{"info":{"version":"3.9.1"}}"#);
        let f = PyPi { base_url: url }.lookup("requests").unwrap().unwrap();
        assert_eq!(
            (f.latest.as_str(), f.source_url.as_str()),
            ("3.9.1", "https://pypi.org/project/requests/")
        );
        assert_eq!(
            first_line(&h.join().unwrap()),
            "GET /pypi/requests/json HTTP/1.1"
        );
    }

    #[test]
    fn github_releases_reports_tag_and_sends_token_when_given() {
        let (url, h) = mock(
            "200 OK",
            r#"{"tag_name":"v0.9.0","html_url":"https://github.com/o/r/releases/tag/v0.9.0","published_at":"2026-01-02T00:00:00Z"}"#,
        );
        let f = GitHubReleases {
            base_url: url,
            token: Some("tok".into()),
        }
        .lookup("o/r")
        .unwrap()
        .unwrap();
        assert_eq!(f.latest, "v0.9.0");
        assert_eq!(f.source_url, "https://github.com/o/r/releases/tag/v0.9.0");
        assert_eq!(f.note.as_deref(), Some("released 2026-01-02"));
        let req = h.join().unwrap();
        assert_eq!(first_line(&req), "GET /repos/o/r/releases/latest HTTP/1.1");
        assert!(req
            .to_ascii_lowercase()
            .contains("authorization: bearer tok"));
    }

    #[test]
    fn github_without_token_sends_no_authorization() {
        let (url, h) = mock("200 OK", r#"{"tag_name":"v1","html_url":"u"}"#);
        GitHubReleases {
            base_url: url,
            token: None,
        }
        .lookup("o/r")
        .unwrap()
        .unwrap();
        assert!(!h
            .join()
            .unwrap()
            .to_ascii_lowercase()
            .contains("authorization"));
    }

    #[test]
    fn github_rejects_subject_that_is_not_owner_slash_repo() {
        let s = GitHubReleases {
            base_url: "http://127.0.0.1:1".into(),
            token: None,
        };
        assert!(matches!(
            s.lookup("justname"),
            Err(ResearchError::BadResponse(_))
        ));
    }

    #[test]
    fn endoflife_reports_newest_cycle_latest_and_eol() {
        let (url, h) = mock(
            "200 OK",
            r#"[{"cycle":"3.13","latest":"3.13.1","eol":"2029-10-31"},{"cycle":"3.8","latest":"3.8.20","eol":true}]"#,
        );
        let f = EndOfLife { base_url: url }
            .lookup("python")
            .unwrap()
            .unwrap();
        assert_eq!(f.latest, "3.13.1");
        assert_eq!(f.source_url, "https://endoflife.date/python");
        assert_eq!(
            f.note.as_deref(),
            Some("cycle 3.13 end of life: 2029-10-31")
        );
        assert_eq!(
            first_line(&h.join().unwrap()),
            "GET /api/python.json HTTP/1.1"
        );
    }

    #[test]
    fn unknown_subject_is_none_not_an_error() {
        let (url, _h) = mock("404 Not Found", r#"{"error":"nope"}"#);
        assert_eq!(PyPi { base_url: url }.lookup("zzz").unwrap(), None);
    }

    #[test]
    fn server_error_is_an_error_with_status() {
        let (url, _h) = mock("503 Service Unavailable", "{}");
        match (PyPi { base_url: url }).lookup("x").unwrap_err() {
            ResearchError::Http { status, .. } => assert_eq!(status, 503),
            e => panic!("unexpected {e:?}"),
        }
    }

    #[test]
    fn unexpected_shape_is_bad_response() {
        let (url, _h) = mock("200 OK", r#"{"info":{}}"#);
        assert!(matches!(
            PyPi { base_url: url }.lookup("x").unwrap_err(),
            ResearchError::BadResponse(_)
        ));
    }

    /// Hits the real public registries. Run: cargo test -p skillgen-research -- --ignored
    #[test]
    #[ignore = "needs network"]
    fn live_registries_answer_with_a_version_and_source() {
        let checks: Vec<(Box<dyn Source>, &str)> = vec![
            (Box::new(CratesIo::new()), "clap"),
            (Box::new(Npm::new()), "react"),
            (Box::new(PyPi::new()), "requests"),
            (Box::new(EndOfLife::new()), "python"),
            (
                Box::new(GitHubReleases::new(std::env::var("GITHUB_TOKEN").ok())),
                "BurntSushi/ripgrep",
            ),
        ];
        for (src, subject) in checks {
            let f = src
                .lookup(subject)
                .unwrap_or_else(|e| panic!("{}: {e}", src.name()))
                .unwrap_or_else(|| panic!("{} knows no {subject}", src.name()));
            assert!(
                !f.latest.is_empty() && f.source_url.starts_with("https://"),
                "{}: {f:?}",
                src.name()
            );
            println!(
                "{:16} {:20} {:12} {}",
                src.name(),
                subject,
                f.latest,
                f.source_url
            );
        }
        let none = CratesIo::new()
            .lookup("this-crate-does-not-exist-zzz-9999")
            .unwrap();
        assert_eq!(none, None);
    }
}
