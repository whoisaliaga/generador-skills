//! Staleness (S19): tell the user when an installed skill probably needs updating, without
//! spending LLM tokens on every check.
//!
//! The cache lives in an injected directory (no global state, no env lookup): one JSON file per
//! skill. Claims are only re-extracted when the skill body actually changed; registry lookups are
//! still repeated when the check is due, because those are cheap. Every source and model call is
//! injected, so this module is pure logic.
use crate::web::WEB;
use crate::{extract_claims, verify_all, Claim, Verdict};
use skillgen_core::Skill;
use skillgen_research::Source;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Re-check a skill at most once a day unless the user forces it.
pub const DEFAULT_INTERVAL_SECS: u64 = 86_400;
/// Version of the on-disk cache entry shape.
const CACHE_FORMAT: u64 = 1;
/// Unique suffix so two writes in the same process never share a temp file.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A claim confirmed outdated, with the value the skill states and the one the source reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleClaim {
    pub subject: String,
    pub registry: String,
    pub stated: String,
    pub latest: String,
    pub source_url: String,
}

/// What the cache remembers about one skill between checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub skill_path: String,
    pub body_hash: String,
    pub claims: Vec<Claim>,
    /// Unix seconds of the last completed check.
    pub checked_at: u64,
    pub last_outdated: Vec<StaleClaim>,
}

/// One status per checked skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillStatus {
    pub skill_path: PathBuf,
    pub name: String,
    pub outdated: Vec<StaleClaim>,
    /// `false` when the check was throttled and the cached verdict was reused.
    pub checked: bool,
    /// A verdict exists: checked now, or reused from the cache. `false` when there is no cache
    /// entry yet and when the check failed, so "never checked" is never reported as "current".
    pub known: bool,
    pub llm_used: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub outdated_skills: usize,
    pub outdated_claims: usize,
    pub errors: usize,
    /// Statuses with a real verdict (`known`); `0` means nothing has been checked yet.
    pub checked_skills: usize,
    pub text: String,
}

/// FNV-1a 64-bit of the UTF-8 bytes, as 16 lowercase hex characters. For change detection only;
/// it is not a security primitive.
pub fn content_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Absolute form of `path`, as stored in the entry and hashed into the file name.
fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|e| format!("cannot resolve {}: {e}", path.display()))
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    let existed = dir.exists();
    fs::create_dir_all(dir)
        .map_err(|e| format!("cannot create the cache dir {}: {e}", dir.display()))?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot protect the cache dir {}: {e}", dir.display()))?;
    }
    Ok(())
}

fn claim_json(claim: &Claim) -> serde_json::Value {
    serde_json::json!({
        "text": claim.text,
        "registry": claim.registry,
        "subject": claim.subject,
        "stated_version": claim.stated_version,
    })
}

fn stale_json(claim: &StaleClaim) -> serde_json::Value {
    serde_json::json!({
        "subject": claim.subject,
        "registry": claim.registry,
        "stated": claim.stated,
        "latest": claim.latest,
        "source_url": claim.source_url,
    })
}

fn string_field(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

impl CacheEntry {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "format": CACHE_FORMAT,
            "skill_path": self.skill_path,
            "body_hash": self.body_hash,
            "checked_at": self.checked_at,
            "claims": self.claims.iter().map(claim_json).collect::<Vec<_>>(),
            "last_outdated": self.last_outdated.iter().map(stale_json).collect::<Vec<_>>(),
        })
    }

    fn from_json(v: &serde_json::Value) -> Result<Self, String> {
        let required = |key: &str| {
            v.get(key)
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .ok_or_else(|| format!("cache entry has no '{key}'"))
        };
        let checked_at = v
            .get("checked_at")
            .and_then(serde_json::Value::as_u64)
            .ok_or("cache entry has no 'checked_at'")?;
        let claims = v
            .get("claims")
            .and_then(|c| c.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .map(|i| Claim {
                text: string_field(i, "text"),
                registry: string_field(i, "registry"),
                subject: string_field(i, "subject"),
                stated_version: string_field(i, "stated_version"),
            })
            .collect();
        let last_outdated = v
            .get("last_outdated")
            .and_then(|c| c.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .map(|i| StaleClaim {
                subject: string_field(i, "subject"),
                registry: string_field(i, "registry"),
                stated: string_field(i, "stated"),
                latest: string_field(i, "latest"),
                source_url: string_field(i, "source_url"),
            })
            .collect();
        Ok(CacheEntry {
            skill_path: required("skill_path")?,
            body_hash: required("body_hash")?,
            claims,
            checked_at,
            last_outdated,
        })
    }
}

/// Per-skill cache stored in an injected directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleCache {
    dir: PathBuf,
}

impl StaleCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// `<hash of the absolute skill path>.json` inside the cache dir.
    fn entry_path(&self, skill_path: &Path) -> Result<PathBuf, String> {
        let absolute = absolute(skill_path)?;
        Ok(self.dir.join(format!(
            "{}.json",
            content_hash(&absolute.to_string_lossy())
        )))
    }

    /// Read the entry for `skill_path`. A missing file is `Ok(None)`; unreadable or corrupt
    /// content is an error so callers can tell "no entry" from "broken entry".
    pub fn load(&self, skill_path: &Path) -> Result<Option<CacheEntry>, String> {
        let path = self.entry_path(skill_path)?;
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(format!(
                    "cannot read the cache file {}: {e}",
                    path.display()
                ))
            }
        };
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("the cache file {} is not valid JSON: {e}", path.display()))?;
        CacheEntry::from_json(&value).map(Some)
    }

    /// Same as `load` but a corrupt or unreadable entry is treated as "no entry": a broken cache
    /// must never block a staleness check.
    pub fn load_or_default(&self, skill_path: &Path) -> Option<CacheEntry> {
        self.load(skill_path).ok().flatten()
    }

    /// Write the entry atomically (temp file in the same directory, then rename).
    pub fn store(&self, entry: &CacheEntry) -> Result<(), String> {
        ensure_private_dir(&self.dir)?;
        let target = self.entry_path(Path::new(&entry.skill_path))?;
        let body = entry.to_json().to_string();
        let unique = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let temp = self.dir.join(format!(
            ".{}.{}.{unique}.tmp",
            target
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
            std::process::id()
        ));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let written = options
            .open(&temp)
            .and_then(|mut f| std::io::Write::write_all(&mut f, body.as_bytes()));
        if let Err(e) = written {
            let _ = fs::remove_file(&temp);
            return Err(format!(
                "cannot write the cache file {}: {e}",
                target.display()
            ));
        }
        if let Err(e) = fs::rename(&temp, &target) {
            let _ = fs::remove_file(&temp);
            return Err(format!(
                "cannot replace the cache file {}: {e}",
                target.display()
            ));
        }
        Ok(())
    }
}

/// Cached claims when the body is unchanged (no model call), fresh claims otherwise.
/// `raw_text` is the skill file as written; the body hash is what decides reuse.
pub fn claims_for(
    skill: &Skill,
    _raw_text: &str,
    entry: Option<&CacheEntry>,
    ask: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<(Vec<Claim>, bool), String> {
    let body_hash = content_hash(&skill.body);
    if let Some(entry) = entry {
        if entry.body_hash == body_hash {
            return Ok((entry.claims.clone(), false));
        }
    }
    Ok((extract_claims(skill, ask)?, true))
}

/// `true` when there is no entry, when the interval elapsed, or when the clock went backwards.
pub fn due(entry: Option<&CacheEntry>, now: u64, interval_secs: u64) -> bool {
    match entry {
        None => true,
        Some(entry) => now < entry.checked_at || now - entry.checked_at >= interval_secs,
    }
}

/// Name to show when the skill itself could not be loaded.
fn fallback_name(skill_path: &Path) -> String {
    skill_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn failed(skill_path: &Path, error: String) -> SkillStatus {
    SkillStatus {
        skill_path: skill_path.to_path_buf(),
        name: fallback_name(skill_path),
        outdated: Vec::new(),
        checked: false,
        known: false,
        llm_used: false,
        error: Some(error),
    }
}

/// Check one skill: reuse or refresh the claims, verify registry claims only (never `web`), and
/// advance the cache on success. A failure is reported on the status and leaves the cache alone.
#[allow(clippy::too_many_arguments)]
pub fn check_skill(
    skill_path: &Path,
    skill: &Skill,
    raw_text: &str,
    cache: &StaleCache,
    sources: &[Box<dyn Source>],
    ask: impl Fn(&str, &str) -> Result<String, String>,
    now: u64,
    force: bool,
    interval_secs: u64,
) -> Result<SkillStatus, String> {
    let entry = cache.load_or_default(skill_path);
    // The throttle only protects an unchanged skill: an edit makes the cached verdict stale, so
    // it is re-checked at once (one model call to re-extract its claims), whatever the interval.
    let edited = entry
        .as_ref()
        .is_some_and(|e| e.body_hash != content_hash(&skill.body));
    if !force && !edited && !due(entry.as_ref(), now, interval_secs) {
        let cached = entry.is_some();
        return Ok(SkillStatus {
            skill_path: skill_path.to_path_buf(),
            name: skill.name.clone(),
            outdated: entry.map(|e| e.last_outdated).unwrap_or_default(),
            checked: false,
            // A throttled check reuses the cached verdict, so the user still has an answer.
            known: cached,
            llm_used: false,
            error: None,
        });
    }
    let (claims, llm_used) = match claims_for(skill, raw_text, entry.as_ref(), ask) {
        Ok(claims) => claims,
        Err(e) => return Ok(failed(skill_path, e)),
    };
    // Staleness never spends Tavily credits: only registry claims are checked against sources.
    let registry_claims: Vec<Claim> = claims
        .iter()
        .filter(|c| c.registry != WEB)
        .cloned()
        .collect();
    let outdated: Vec<StaleClaim> = verify_all(&registry_claims, sources)
        .into_iter()
        .filter_map(|(claim, verdict)| match verdict {
            Verdict::Outdated {
                latest, source_url, ..
            } => Some(StaleClaim {
                subject: claim.subject,
                registry: claim.registry,
                stated: claim.stated_version,
                latest,
                source_url,
            }),
            _ => None,
        })
        .collect();
    let body_hash = content_hash(&skill.body);
    let new_entry = CacheEntry {
        skill_path: absolute(skill_path)?.to_string_lossy().to_string(),
        body_hash,
        claims,
        checked_at: now,
        last_outdated: outdated.clone(),
    };
    let error = cache.store(&new_entry).err();
    Ok(SkillStatus {
        skill_path: skill_path.to_path_buf(),
        name: skill.name.clone(),
        outdated,
        checked: true,
        // The check ran here; a cache write failure is still an error, so no verdict is promised.
        known: error.is_none(),
        llm_used,
        error,
    })
}

/// Check every path in order. A failing loader or check becomes `error` on that status only.
#[allow(clippy::too_many_arguments)]
pub fn check_all(
    paths: &[PathBuf],
    loader: impl Fn(&Path) -> Result<(Skill, String), String>,
    cache: &StaleCache,
    sources: &[Box<dyn Source>],
    ask: impl Fn(&str, &str) -> Result<String, String>,
    now: u64,
    force: bool,
    interval_secs: u64,
) -> Vec<SkillStatus> {
    paths
        .iter()
        .map(|path| match loader(path) {
            Ok((skill, raw_text)) => check_skill(
                path,
                &skill,
                &raw_text,
                cache,
                sources,
                &ask,
                now,
                force,
                interval_secs,
            )
            .unwrap_or_else(|e| failed(path, e)),
            Err(e) => failed(path, e),
        })
        .collect()
}

/// Deterministic short message for the banner/notification, sorted by skill name.
pub fn summary(statuses: &[SkillStatus]) -> Summary {
    let errors = statuses.iter().filter(|s| s.error.is_some()).count();
    let checked_skills = statuses.iter().filter(|s| s.known).count();
    let mut outdated: Vec<&SkillStatus> =
        statuses.iter().filter(|s| !s.outdated.is_empty()).collect();
    outdated.sort_by(|a, b| a.name.cmp(&b.name));
    let outdated_skills = outdated.len();
    let outdated_claims = outdated.iter().map(|s| s.outdated.len()).sum();
    fn plural<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
        if n == 1 {
            one
        } else {
            many
        }
    }
    let mut text = if checked_skills == 0 {
        // Nothing has a verdict yet: "all current" would be a lie.
        "No skills have been checked yet. Run `skillgen stale` to check them.".to_string()
    } else if outdated_skills == 0 {
        "All checked skills look current.".to_string()
    } else {
        let listed: Vec<String> = outdated
            .iter()
            .take(3)
            .map(|s| {
                let claims: Vec<String> = s
                    .outdated
                    .iter()
                    .map(|c| format!("{} {} -> {}", c.subject, c.stated, c.latest))
                    .collect();
                format!("{} ({})", s.name, claims.join(", "))
            })
            .collect();
        let more = if outdated_skills > 3 {
            format!(" and {} more", outdated_skills - 3)
        } else {
            String::new()
        };
        format!(
            "{outdated_skills} {} may be outdated: {}{more}. Run `skillgen update <path>`.",
            plural(outdated_skills, "skill", "skills"),
            listed.join(", ")
        )
    };
    if errors > 0 {
        text.push_str(&format!(
            " {errors} {} could not be checked.",
            plural(errors, "skill", "skills")
        ));
    }
    Summary {
        outdated_skills,
        outdated_claims,
        errors,
        checked_skills,
        text,
    }
}

/// Escape a string for an AppleScript string literal: backslash first, then the double quote.
fn applescript_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Desktop notification invocation as a command plus separate arguments (never a shell line).
/// `linux` uses `notify-send`, `macos` uses `osascript`; anything else has none.
pub fn notification_command(os: &str, title: &str, body: &str) -> Option<(String, Vec<String>)> {
    match os {
        "linux" => Some((
            "notify-send".to_string(),
            vec![title.to_string(), body.to_string()],
        )),
        "macos" => Some((
            "osascript".to_string(),
            vec![
                "-e".to_string(),
                format!(
                    "display notification \"{}\" with title \"{}\"",
                    applescript_escape(body),
                    applescript_escape(title)
                ),
            ],
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_research::{Finding, ResearchError};
    use std::sync::Arc;

    const CLAIMS: &str = r#"[
        {"text":"Use clap 3.","registry":"crates.io","subject":"clap","stated_version":"3"},
        {"text":"Format with black.","registry":"web","subject":"python formatter","stated_version":"black"}
    ]"#;
    const BODY: &str = "Use clap 3.";

    /// Temp cache directory outside the worktree, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let mut p = std::env::temp_dir();
            let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
            p.push(format!(
                "skillgen-stale-test-{}-{tag}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&p);
            Scratch(p)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct FakeSource {
        name: &'static str,
        latest: &'static str,
        calls: Arc<AtomicU64>,
    }

    impl Source for FakeSource {
        fn name(&self) -> &'static str {
            self.name
        }

        fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(Finding {
                subject: subject.into(),
                latest: self.latest.into(),
                source_url: format!("https://{}/{subject}", self.name),
                note: None,
            }))
        }
    }

    fn source(name: &'static str, latest: &'static str) -> (Arc<AtomicU64>, Box<dyn Source>) {
        let calls = Arc::new(AtomicU64::new(0));
        let src = Box::new(FakeSource {
            name,
            latest,
            calls: calls.clone(),
        });
        (calls, src)
    }

    fn calls() -> Arc<AtomicU64> {
        Arc::new(AtomicU64::new(0))
    }

    fn asker(
        reply: &'static str,
        counter: &Arc<AtomicU64>,
    ) -> impl Fn(&str, &str) -> Result<String, String> {
        let counter = counter.clone();
        move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(reply.to_string())
        }
    }

    fn failing_asker(
        msg: &'static str,
        counter: &Arc<AtomicU64>,
    ) -> impl Fn(&str, &str) -> Result<String, String> {
        let counter = counter.clone();
        move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(msg.to_string())
        }
    }

    fn skill() -> Skill {
        Skill::new("demo", "Demo skill", BODY).unwrap()
    }

    fn entry(skill_path: &str, checked_at: u64) -> CacheEntry {
        CacheEntry {
            skill_path: skill_path.into(),
            body_hash: content_hash(BODY),
            claims: vec![],
            checked_at,
            last_outdated: vec![],
        }
    }

    fn status(name: &str, outdated: Vec<StaleClaim>) -> SkillStatus {
        SkillStatus {
            skill_path: PathBuf::from(format!("/skills/{name}")),
            name: name.into(),
            outdated,
            checked: true,
            known: true,
            llm_used: false,
            error: None,
        }
    }

    fn stale(subject: &str, stated: &str, latest: &str) -> StaleClaim {
        StaleClaim {
            subject: subject.into(),
            registry: "crates.io".into(),
            stated: stated.into(),
            latest: latest.into(),
            source_url: format!("https://crates.io/{subject}"),
        }
    }

    fn tmp_file(cache: &StaleCache) -> PathBuf {
        let mut files: Vec<PathBuf> = fs::read_dir(&cache.dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        assert_eq!(files.len(), 1, "one cache file per skill: {files:?}");
        files.remove(0)
    }

    // ---- hashing ----

    #[test]
    fn content_hash_is_fnv1a_64_lowercase_hex() {
        assert_eq!(content_hash(""), "cbf29ce484222325");
        assert_eq!(content_hash("a"), "af63dc4c8601ec8c");
        assert_eq!(content_hash("foobar"), "85944171f73967e8");
        assert!(content_hash("anything")
            .chars()
            .all(|c| c.is_ascii_hexdigit()));
        assert_ne!(content_hash("a"), content_hash("b"));
    }

    // ---- due ----

    #[test]
    fn due_covers_missing_elapsed_and_backwards_clock() {
        assert!(due(None, 0, 100));
        let e = entry("/s", 100);
        assert!(!due(Some(&e), 100, 100));
        assert!(!due(Some(&e), 199, 100));
        assert!(due(Some(&e), 200, 100));
        assert!(due(Some(&e), 50, 100), "clock went backwards");
        assert!(due(Some(&e), 100, 0));
    }

    // ---- cache ----

    #[test]
    fn cache_round_trips_an_entry_through_one_file() {
        let dir = Scratch::new("roundtrip");
        let cache = StaleCache::new(dir.path());
        let mut e = entry("/skills/demo", 42);
        e.claims = vec![Claim {
            text: "Use clap 3.".into(),
            registry: "crates.io".into(),
            subject: "clap".into(),
            stated_version: "3".into(),
        }];
        e.last_outdated = vec![stale("clap", "3", "4")];
        assert_eq!(cache.load(Path::new("/skills/demo")).unwrap(), None);
        cache.store(&e).unwrap();
        assert_eq!(
            cache.load(Path::new("/skills/demo")).unwrap(),
            Some(e.clone())
        );
        // Different skills get different files.
        cache.store(&entry("/skills/other", 7)).unwrap();
        assert_eq!(
            cache
                .load(Path::new("/skills/other"))
                .unwrap()
                .unwrap()
                .checked_at,
            7
        );
        // Paths are absolute in the file name: a relative and an absolute path hit one file.
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            2,
            "one file per skill"
        );
        assert_eq!(tmp_file_count(dir.path()), 0, "no temp files left");
    }

    fn tmp_file_count(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.extension()
                    .map(|x| x.to_string_lossy().contains("tmp"))
                    .unwrap_or(false)
            })
            .count()
    }

    #[test]
    fn cache_is_keyed_by_the_absolute_skill_path() {
        let dir = Scratch::new("keyed");
        let cache = StaleCache::new(dir.path());
        cache.store(&entry("/skills/demo", 1)).unwrap();
        let relative = Path::new("/skills/demo");
        assert!(cache.load(relative).unwrap().is_some());
        // A different path is a different file.
        assert!(cache.load(Path::new("/skills/demo2")).unwrap().is_none());
    }

    #[test]
    fn a_corrupt_cache_file_is_an_error_for_load_but_no_entry_for_load_or_default() {
        let dir = Scratch::new("corrupt");
        let cache = StaleCache::new(dir.path());
        cache.store(&entry("/skills/demo", 1)).unwrap();
        fs::write(tmp_file(&cache), "{ this is not json").unwrap();
        assert!(cache.load(Path::new("/skills/demo")).is_err());
        assert!(cache.load_or_default(Path::new("/skills/demo")).is_none());
    }

    #[test]
    fn store_replaces_the_entry_and_leaves_no_temp_files_behind() {
        let dir = Scratch::new("atomic");
        let cache = StaleCache::new(dir.path());
        cache.store(&entry("/skills/demo", 1)).unwrap();
        cache.store(&entry("/skills/demo", 2)).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            cache
                .load(Path::new("/skills/demo"))
                .unwrap()
                .unwrap()
                .checked_at,
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn cache_directory_is_0700_and_entries_are_0600_on_unix() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new("modes");
        let cache = StaleCache::new(dir.path());
        cache.store(&entry("/skills/demo", 1)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir.path()), 0o700, "cache dir is private");
        let file = tmp_file(&cache);
        assert_eq!(mode(&file), 0o600, "cache file is private");
    }

    // ---- claims_for ----

    #[test]
    fn unchanged_body_reuses_cached_claims_without_calling_the_model() {
        let counter = calls();
        let mut e = entry("/skills/demo", 5);
        e.claims = vec![Claim {
            text: "t".into(),
            registry: "crates.io".into(),
            subject: "clap".into(),
            stated_version: "3".into(),
        }];
        let (claims, llm_used) =
            claims_for(&skill(), BODY, Some(&e), asker(CLAIMS, &counter)).unwrap();
        assert_eq!(claims, e.claims);
        assert!(!llm_used);
        assert_eq!(counter.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn edited_body_extracts_fresh_claims_and_reports_the_model_use() {
        let counter = calls();
        let e = entry("/skills/demo", 5);
        let edited = Skill::new("demo", "Demo skill", "Use clap 3 for args.").unwrap();
        let (claims, llm_used) = claims_for(
            &edited,
            "Use clap 3 for args.",
            Some(&e),
            asker(CLAIMS, &counter),
        )
        .unwrap();
        assert_eq!(claims.len(), 2);
        assert!(llm_used);
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        // No entry at all also means a fresh extraction, and the asker error propagates.
        assert_eq!(
            claims_for(&skill(), BODY, None, failing_asker("no key", &counter)).unwrap_err(),
            "no key"
        );
    }

    // ---- check_skill / check_all ----

    #[test]
    fn fresh_cache_throttles_the_check_without_any_source_or_model_call() {
        let dir = Scratch::new("throttled");
        let cache = StaleCache::new(dir.path());
        let path = PathBuf::from("/skills/demo");
        let (src_calls, src) = source("crates.io", "4.6.10");
        let sources: Vec<Box<dyn Source>> = vec![src];
        let asked = calls();
        let first = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(first.checked && first.llm_used);
        assert_eq!(first.outdated, vec![local_stale()]);
        // Only the registry claim was looked up: the `web` claim never reaches a source.
        assert_eq!(src_calls.load(Ordering::SeqCst), 1);

        let second = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_060,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(!second.checked, "throttled");
        assert!(!second.llm_used && second.error.is_none());
        assert_eq!(second.outdated, first.outdated);
        assert_eq!(asked.load(Ordering::SeqCst), 1, "no extra model call");
        assert_eq!(src_calls.load(Ordering::SeqCst), 1, "no extra source call");
    }

    fn local_stale() -> StaleClaim {
        StaleClaim {
            subject: "clap".into(),
            registry: "crates.io".into(),
            stated: "3".into(),
            latest: "4.6.10".into(),
            source_url: "https://crates.io/clap".into(),
        }
    }

    #[test]
    fn past_the_interval_the_sources_are_asked_again_but_the_model_is_not() {
        let dir = Scratch::new("interval");
        let cache = StaleCache::new(dir.path());
        let path = PathBuf::from("/skills/demo");
        let (src_calls, src) = source("crates.io", "4.6.10");
        let sources: Vec<Box<dyn Source>> = vec![src];
        let asked = calls();
        let ask = || asker(CLAIMS, &asked);
        let at = |now: u64, force: bool| {
            check_skill(
                &path,
                &skill(),
                BODY,
                &cache,
                &sources,
                ask(),
                now,
                force,
                DEFAULT_INTERVAL_SECS,
            )
            .unwrap()
        };
        at(1_000, false);
        let again = at(1_000 + DEFAULT_INTERVAL_SECS, false);
        assert!(again.checked);
        assert!(!again.llm_used, "claims reused from the cache");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert_eq!(src_calls.load(Ordering::SeqCst), 2, "sources re-queried");
        // `force` ignores the interval completely.
        let forced = at(1_001 + DEFAULT_INTERVAL_SECS, true);
        assert!(forced.checked);
        assert_eq!(src_calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn an_edited_skill_calls_the_model_once() {
        let dir = Scratch::new("edited");
        let cache = StaleCache::new(dir.path());
        let path = PathBuf::from("/skills/demo");
        let sources: Vec<Box<dyn Source>> = vec![];
        let asked = calls();
        check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        let edited = Skill::new("demo", "Demo skill", "Use clap 4.").unwrap();
        // The body changed, so the cached verdict no longer describes this skill: it is checked
        // again right away, inside the interval, with exactly one model call.
        let status = check_skill(
            &path,
            &edited,
            "Use clap 4.",
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_001,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(status.checked && status.llm_used && status.error.is_none());
        assert_eq!(asked.load(Ordering::SeqCst), 2, "one call for the edit");
        // The new body hash is now cached, so an immediate re-check is throttled again.
        let again = check_skill(
            &path,
            &edited,
            "Use clap 4.",
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_002,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(!again.checked);
        assert_eq!(
            asked.load(Ordering::SeqCst),
            2,
            "no extra call while throttled"
        );
    }

    #[test]
    fn a_failed_check_reports_the_error_and_does_not_advance_the_cache() {
        let dir = Scratch::new("failure");
        let cache = StaleCache::new(dir.path());
        let path = PathBuf::from("/skills/demo");
        let sources: Vec<Box<dyn Source>> = vec![];
        let asked = calls();
        let status = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            failing_asker("model down", &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert_eq!(status.error.as_deref(), Some("model down"));
        assert!(status.outdated.is_empty());
        assert!(!status.llm_used);
        assert!(!status.checked);
        assert_eq!(cache.load(&path).unwrap(), None, "cache not advanced");
        // It is retried next time rather than staying broken.
        let retry = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            failing_asker("model down", &asked),
            1_001,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert_eq!(retry.error.as_deref(), Some("model down"));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_corrupt_cache_file_does_not_block_the_check() {
        let dir = Scratch::new("corrupt-check");
        let cache = StaleCache::new(dir.path());
        let path = PathBuf::from("/skills/demo");
        let sources: Vec<Box<dyn Source>> = vec![];
        let asked = calls();
        cache.store(&entry("/skills/demo", 1)).unwrap();
        fs::write(tmp_file(&cache), "garbage").unwrap();
        let status = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(status.checked && status.error.is_none());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(
            cache.load_or_default(&path).is_some(),
            "the broken entry is rewritten"
        );
    }

    #[test]
    fn check_all_keeps_order_and_isolates_one_failing_skill() {
        let dir = Scratch::new("all");
        let cache = StaleCache::new(dir.path());
        let sources: Vec<Box<dyn Source>> = vec![];
        let paths = vec![
            PathBuf::from("/skills/first"),
            PathBuf::from("/skills/broken"),
            PathBuf::from("/skills/third"),
        ];
        let loader = |p: &Path| {
            if p.ends_with("broken") {
                Err("cannot read file".into())
            } else {
                Ok((
                    Skill::new("demo", "Demo skill", BODY).unwrap(),
                    BODY.to_string(),
                ))
            }
        };
        let asked = calls();
        let out = check_all(
            &paths,
            loader,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        );
        assert_eq!(out.len(), 3);
        assert_eq!(
            out.iter().map(|s| s.skill_path.clone()).collect::<Vec<_>>(),
            paths
        );
        assert!(out[0].error.is_none() && out[0].checked);
        assert_eq!(out[1].error.as_deref(), Some("cannot read file"));
        assert!(!out[1].checked && out[1].outdated.is_empty());
        assert!(out[2].error.is_none() && out[2].checked);
        assert_eq!(
            asked.load(Ordering::SeqCst),
            2,
            "the broken path is skipped"
        );
    }

    #[test]
    fn check_all_propagates_an_asker_error_per_skill_without_aborting() {
        let dir = Scratch::new("all-asker");
        let cache = StaleCache::new(dir.path());
        let sources: Vec<Box<dyn Source>> = vec![];
        let paths = vec![PathBuf::from("/skills/a"), PathBuf::from("/skills/b")];
        let asked = calls();
        let out = check_all(
            &paths,
            |_| Ok((skill(), BODY.to_string())),
            &cache,
            &sources,
            failing_asker("no key", &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        );
        assert_eq!(out.len(), 2);
        for s in &out {
            assert_eq!(s.error.as_deref(), Some("no key"));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 2, "one attempt each");
    }

    // ---- summary ----

    #[test]
    fn summary_says_everything_is_current() {
        let out = summary(&[status("a", vec![]), status("b", vec![])]);
        assert_eq!(out.outdated_skills, 0);
        assert_eq!(out.outdated_claims, 0);
        assert_eq!(out.errors, 0);
        assert_eq!(out.text, "All checked skills look current.");
    }

    #[test]
    fn summary_lists_one_outdated_skill_with_its_claims() {
        let out = summary(&[status("rust-cli", vec![local_stale()])]);
        assert_eq!((out.outdated_skills, out.outdated_claims), (1, 1));
        assert_eq!(
            out.text,
            "1 skill may be outdated: rust-cli (clap 3 -> 4.6.10). Run `skillgen update <path>`."
        );
    }

    #[test]
    fn summary_is_sorted_by_skill_name() {
        let out = summary(&[
            status("web-ui", vec![stale("react", "17", "19")]),
            status("rust-cli", vec![stale("clap", "3", "4")]),
        ]);
        assert_eq!((out.outdated_skills, out.outdated_claims), (2, 2));
        assert_eq!(
            out.text,
            "2 skills may be outdated: rust-cli (clap 3 -> 4), web-ui (react 17 -> 19). Run `skillgen update <path>`."
        );
    }

    #[test]
    fn summary_caps_the_list_and_counts_the_rest() {
        let statuses: Vec<SkillStatus> = (1..=5)
            .map(|i| status(&format!("s{i}"), vec![stale("dep", "1", "2")]))
            .collect();
        let out = summary(&statuses);
        assert_eq!((out.outdated_skills, out.outdated_claims), (5, 5));
        assert_eq!(
            out.text,
            "5 skills may be outdated: s1 (dep 1 -> 2), s2 (dep 1 -> 2), s3 (dep 1 -> 2) and 2 more. Run `skillgen update <path>`."
        );
    }

    #[test]
    fn summary_mentions_errors_and_ignores_throttled_skills_without_findings() {
        let mut broken = status("broken", vec![]);
        broken.error = Some("model down".into());
        broken.checked = false;
        let out = summary(&[status("a", vec![]), broken]);
        assert_eq!(out.errors, 1);
        assert_eq!(
            out.text,
            "All checked skills look current. 1 skill could not be checked."
        );

        let mut broken2 = status("z", vec![]);
        broken2.error = Some("boom".into());
        let out = summary(&[status("rust-cli", vec![local_stale()]), broken2]);
        assert_eq!((out.outdated_skills, out.errors), (1, 1));
        assert!(out.text.contains("could not be checked"), "{}", out.text);
        assert!(
            out.text.starts_with("1 skill may be outdated: rust-cli"),
            "{}",
            out.text
        );
    }

    #[test]
    fn summary_says_nothing_has_been_checked_when_no_status_is_known() {
        let mut unchecked = status("a", vec![]);
        unchecked.known = false;
        unchecked.checked = false;
        let out = summary(&[unchecked.clone()]);
        assert_eq!(out.checked_skills, 0);
        assert_eq!(
            out.text,
            "No skills have been checked yet. Run `skillgen stale` to check them."
        );
        // Errors are still mentioned, and no "current" claim is made.
        let mut broken = status("b", vec![]);
        broken.known = false;
        broken.checked = false;
        broken.error = Some("no key".into());
        let out = summary(&[unchecked, broken]);
        assert_eq!((out.errors, out.checked_skills), (1, 0));
        assert_eq!(
            out.text,
            "No skills have been checked yet. Run `skillgen stale` to check them. 1 skill could not be checked."
        );
    }

    #[test]
    fn summary_counts_known_skills_and_keeps_the_current_wording() {
        let mut unchecked = status("b", vec![]);
        unchecked.known = false;
        unchecked.checked = false;
        let out = summary(&[status("a", vec![]), unchecked]);
        assert_eq!(out.checked_skills, 1);
        assert_eq!(out.text, "All checked skills look current.");

        let mut unchecked2 = status("z", vec![]);
        unchecked2.known = false;
        unchecked2.checked = false;
        let out = summary(&[status("rust-cli", vec![local_stale()]), unchecked2]);
        assert_eq!((out.checked_skills, out.outdated_skills), (1, 1));
        assert!(
            out.text.starts_with("1 skill may be outdated: rust-cli"),
            "{}",
            out.text
        );
    }

    #[test]
    fn check_skill_sets_known_only_when_a_verdict_exists() {
        let dir = Scratch::new("known");
        let cache = StaleCache::new(dir.path());
        let path = PathBuf::from("/skills/demo");
        let sources: Vec<Box<dyn Source>> = vec![];
        let asked = calls();
        // No cache entry and a failing model call: there is no verdict.
        let failed = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            failing_asker("no key", &asked),
            1_000,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(!failed.known && !failed.checked && failed.error.is_some());
        // A fresh check produced a verdict.
        let fresh = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_001,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(fresh.known && fresh.checked && fresh.error.is_none());
        // The throttled branch reuses the cached verdict: still known, without a check.
        let throttled = check_skill(
            &path,
            &skill(),
            BODY,
            &cache,
            &sources,
            asker(CLAIMS, &asked),
            1_060,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(throttled.known && !throttled.checked);
        // A rewritten skill with a failing model call loses its verdict again.
        let edited = Skill::new("demo", "Demo skill", "Use clap 4.").unwrap();
        let lost = check_skill(
            &path,
            &edited,
            "Use clap 4.",
            &cache,
            &sources,
            failing_asker("model down", &asked),
            1_061,
            false,
            DEFAULT_INTERVAL_SECS,
        )
        .unwrap();
        assert!(!lost.known && !lost.checked && lost.error.is_some());
    }

    // ---- notification ----

    #[test]
    fn notification_command_per_os() {
        assert_eq!(
            notification_command("linux", "skillgen", "2 skills may be outdated"),
            Some((
                "notify-send".to_string(),
                vec![
                    "skillgen".to_string(),
                    "2 skills may be outdated".to_string()
                ]
            ))
        );
        assert_eq!(
            notification_command("macos", "T", "B"),
            Some((
                "osascript".to_string(),
                vec![
                    "-e".to_string(),
                    "display notification \"B\" with title \"T\"".to_string()
                ]
            ))
        );
        assert_eq!(notification_command("windows", "T", "B"), None);
        assert_eq!(notification_command("", "T", "B"), None);
    }

    #[test]
    fn notification_escapes_quotes_and_backslashes_without_a_shell() {
        let (cmd, args) = notification_command("macos", "t\"x", "b\\y").unwrap();
        assert_eq!(cmd, "osascript");
        assert_eq!(args[0], "-e");
        assert_eq!(args[1], r#"display notification "b\\y" with title "t\"x""#);

        // Injection attempt: the payload cannot terminate the AppleScript string literal.
        let evil = "\"; do shell script \"x";
        let (cmd, args) = notification_command("macos", evil, "b").unwrap();
        assert_eq!(cmd, "osascript");
        let arg = &args[1];
        assert_eq!(
            arg,
            r#"display notification "b" with title "\"; do shell script \"x""#
        );
        let unescaped = arg
            .chars()
            .scan(' ', |prev, c| {
                let out = c == '"' && *prev != '\\';
                *prev = c;
                Some(out)
            })
            .filter(|&q| q)
            .count();
        assert_eq!(unescaped, 4, "only the four AppleScript delimiters: {arg}");

        // Linux passes the payload as separate arguments, never as one shell line.
        let (cmd, args) = notification_command("linux", "a b", "$(id); rm -rf /").unwrap();
        assert_eq!(cmd, "notify-send");
        assert_eq!(args, vec!["a b".to_string(), "$(id); rm -rf /".to_string()]);
    }
}
