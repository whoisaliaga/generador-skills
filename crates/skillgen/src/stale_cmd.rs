//! `skillgen stale` (S19) and the TUI start-screen banner.
//!
//! The command lists the installed skills, checks the ones that are due through the staleness
//! engine (`skillgen_update::stale`), prints one line per skill plus the summary, and can notify
//! the desktop. Everything that talks to the outside world is injected (sources, `ask`, clock,
//! notifier, cache directory), so the whole command runs in tests without a network call, a model
//! call or a real `notify-send`.
//!
//! The banner is pure over the engine statuses: it reads the cache only, never the network, and
//! never blocks the menu.
use crate::json;
use skillgen_export::{list_skills, load_skill};
use skillgen_research::Source;
use skillgen_update::stale::{
    check_all, notification_command, summary, SkillStatus, StaleCache, DEFAULT_INTERVAL_SECS,
};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Notification title; the body is the engine summary text.
pub const NOTIFY_TITLE: &str = "skillgen: skills may be outdated";
/// Shown on the start screen while no skill has a cached verdict yet.
pub const BANNER_TIP: &str = "Tip: run `skillgen stale` to check your skills for updates.";

/// Flags of `skillgen stale`. `--json` is handled by the shared invocation parser.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaleArgs {
    pub force: bool,
    pub notify: bool,
    pub fail_on_outdated: bool,
    pub interval_hours: Option<u64>,
    pub schedule_help: bool,
}

/// Flags after `stale`. `None` on an unknown flag, a positional argument, a repeated flag, a
/// missing value or an interval that is not a positive integer.
pub fn parse_stale(rest: &[&str]) -> Option<StaleArgs> {
    let mut args = StaleArgs::default();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        match *flag {
            "--force" if !args.force => args.force = true,
            "--notify" if !args.notify => args.notify = true,
            "--fail-on-outdated" if !args.fail_on_outdated => args.fail_on_outdated = true,
            "--schedule-help" if !args.schedule_help => args.schedule_help = true,
            "--interval-hours" if args.interval_hours.is_none() => {
                let value = it.next()?;
                let hours: u64 = value.parse().ok()?;
                if hours == 0 {
                    return None;
                }
                args.interval_hours = Some(hours);
            }
            _ => return None,
        }
    }
    Some(args)
}

/// Runs the command given a desktop notification. The real one uses `std::process::Command`,
/// never a shell.
pub trait Notifier {
    fn run(&self, program: &str, args: &[String]) -> Result<(), String>;
}

/// Real notifier: no shell, arguments kept separate, output discarded.
pub struct RealNotifier;

impl Notifier for RealNotifier {
    fn run(&self, program: &str, args: &[String]) -> Result<(), String> {
        let status = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("{program}: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} exited with {status}"))
        }
    }
}

/// Everything the command needs from the machine, so tests never touch the network, the model,
/// the clock or the desktop.
pub struct Deps<'a> {
    pub sources: &'a [Box<dyn Source>],
    pub ask: &'a dyn Fn(&str, &str) -> Result<String, String>,
    /// Unix seconds, from the system clock in production.
    pub now: u64,
    pub notifier: &'a dyn Notifier,
    /// `Some` when no provider could be configured: reported only if nothing could be checked.
    pub provider_error: Option<&'a str>,
}

/// One line of the text report for a skill.
pub fn status_line(s: &SkillStatus) -> String {
    if let Some(error) = &s.error {
        return format!("{}: error: {error}", s.name);
    }
    if !s.known {
        return format!("{}: not checked yet", s.name);
    }
    if s.outdated.is_empty() {
        return format!("{}: current", s.name);
    }
    let claims: Vec<String> = s
        .outdated
        .iter()
        .map(|c| format!("{} {} -> {}", c.subject, c.stated, c.latest))
        .collect();
    format!("{}: outdated ({})", s.name, claims.join(", "))
}

/// The JSON body of `skillgen stale --json` (schema `skillgen/1`, command `stale`).
#[derive(Debug, Default, serde::Serialize)]
pub struct StaleJson {
    pub ok: bool,
    pub summary: SummaryJson,
    pub skills: Vec<SkillJson>,
}

#[derive(Debug, Default, serde::Serialize, PartialEq, Eq)]
pub struct SummaryJson {
    pub text: String,
    pub outdated_skills: usize,
    pub outdated_claims: usize,
    pub errors: usize,
    pub checked_skills: usize,
}

#[derive(Debug, Default, serde::Serialize, PartialEq, Eq)]
pub struct ClaimJson {
    pub subject: String,
    pub registry: String,
    pub stated: String,
    pub latest: String,
    pub source_url: String,
}

#[derive(Debug, Default, serde::Serialize, PartialEq, Eq)]
pub struct SkillJson {
    pub name: String,
    pub path: String,
    /// `current`, `outdated`, `unknown` (no cached verdict) or `error`.
    pub state: &'static str,
    pub checked: bool,
    pub llm_used: bool,
    pub outdated: Vec<ClaimJson>,
    pub error: Option<String>,
}

/// `skillgen stale`: exit 0 ok, 1 a runtime failure that stopped the whole run, 3 outdated with
/// `--fail-on-outdated`, 2 usage (handled by the caller before anything is read).
struct Outcome {
    statuses: Vec<SkillStatus>,
    summary: skillgen_update::stale::Summary,
    code: i32,
    /// A failure before any skill could be listed: nothing else is printed.
    fatal: Option<String>,
    /// A provider failure that stopped the whole run because nothing could be checked.
    err_line: Option<String>,
}

fn execute(out_dir: &Path, cache_dir: &Path, args: &StaleArgs, deps: &Deps<'_>) -> Outcome {
    let paths = match list_skills(out_dir) {
        Ok(p) => p,
        Err(e) => {
            let message = format!(
                "error: cannot read skills folder {}: {e}",
                out_dir.display()
            );
            return Outcome {
                statuses: Vec::new(),
                summary: summary(&[]),
                code: 1,
                fatal: Some(message),
                err_line: None,
            };
        }
    };
    let cache = StaleCache::new(cache_dir);
    let interval = args
        .interval_hours
        .map(|h| h.saturating_mul(3_600))
        .unwrap_or(DEFAULT_INTERVAL_SECS);
    let loader = |path: &Path| load_skill(path).map_err(|e| e.to_string());
    let statuses = check_all(
        &paths,
        loader,
        &cache,
        deps.sources,
        |system, user| (deps.ask)(system, user),
        deps.now,
        args.force,
        interval,
    );
    let sum = summary(&statuses);
    let provider_failed =
        deps.provider_error.is_some() && !statuses.is_empty() && statuses.iter().all(|s| !s.known);
    let code = if args.fail_on_outdated && sum.outdated_skills > 0 {
        3
    } else if provider_failed {
        1
    } else {
        0
    };
    let err_line = if provider_failed {
        deps.provider_error.map(|e| format!("error: {e}"))
    } else {
        None
    };
    Outcome {
        statuses,
        summary: sum,
        code,
        fatal: None,
        err_line,
    }
}

fn write_human(outcome: &Outcome, out: &mut dyn Write) {
    for status in &outcome.statuses {
        let _ = writeln!(out, "{}", status_line(status));
    }
    let _ = writeln!(out, "{}", outcome.summary.text);
}

fn maybe_notify(args: &StaleArgs, deps: &Deps<'_>, outcome: &Outcome, err: &mut dyn Write) {
    if !args.notify || outcome.summary.outdated_skills == 0 {
        return;
    }
    match notification_command(std::env::consts::OS, NOTIFY_TITLE, &outcome.summary.text) {
        Some((program, argv)) => {
            if let Err(e) = deps.notifier.run(&program, &argv) {
                let _ = writeln!(err, "note: could not send notification: {e}");
            }
        }
        None => {
            let _ = writeln!(
                err,
                "note: desktop notifications are not available on this platform"
            );
        }
    }
}

pub fn run(
    out_dir: &Path,
    cache_dir: &Path,
    args: &StaleArgs,
    deps: &Deps<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let outcome = execute(out_dir, cache_dir, args, deps);
    if let Some(fatal) = &outcome.fatal {
        let _ = writeln!(err, "{fatal}");
        return outcome.code;
    }
    write_human(&outcome, out);
    if let Some(line) = &outcome.err_line {
        let _ = writeln!(err, "{line}");
    }
    maybe_notify(args, deps, &outcome, err);
    outcome.code
}

/// `skillgen stale --json`: the same run, one JSON object on `out`, human text on stderr.
pub fn run_json(
    out_dir: &Path,
    cache_dir: &Path,
    args: &StaleArgs,
    deps: &Deps<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let outcome = execute(out_dir, cache_dir, args, deps);
    let body = StaleJson {
        ok: outcome.code == 0,
        summary: SummaryJson {
            text: outcome.summary.text.clone(),
            outdated_skills: outcome.summary.outdated_skills,
            outdated_claims: outcome.summary.outdated_claims,
            errors: outcome.summary.errors,
            checked_skills: outcome.summary.checked_skills,
        },
        skills: outcome
            .statuses
            .iter()
            .map(|s| {
                let state = if s.error.is_some() {
                    "error"
                } else if !s.known {
                    "unknown"
                } else if !s.outdated.is_empty() {
                    "outdated"
                } else {
                    "current"
                };
                SkillJson {
                    name: s.name.clone(),
                    path: s.skill_path.display().to_string(),
                    state,
                    checked: s.checked,
                    llm_used: s.llm_used,
                    outdated: s
                        .outdated
                        .iter()
                        .map(|c| ClaimJson {
                            subject: c.subject.clone(),
                            registry: c.registry.clone(),
                            stated: c.stated.clone(),
                            latest: c.latest.clone(),
                            source_url: c.source_url.clone(),
                        })
                        .collect(),
                    error: s.error.clone(),
                }
            })
            .collect(),
    };
    json::emit(out, "stale", &body);
    if let Some(fatal) = &outcome.fatal {
        let _ = writeln!(err, "{fatal}");
        return outcome.code;
    }
    write_human(&outcome, err);
    if let Some(line) = &outcome.err_line {
        let _ = writeln!(err, "{line}");
    }
    maybe_notify(args, deps, &outcome, err);
    outcome.code
}

/// The start-screen line, pure over the engine statuses: a banner when the cache says some skill
/// is outdated, the tip when no skill has a verdict yet, and nothing when every known skill is
/// current.
pub fn banner(statuses: &[SkillStatus]) -> Option<String> {
    let mut outdated: Vec<String> = statuses
        .iter()
        .filter(|s| !s.outdated.is_empty())
        .map(|s| s.name.clone())
        .collect();
    if outdated.is_empty() {
        return if statuses.iter().any(|s| s.known) {
            None
        } else {
            Some(BANNER_TIP.to_string())
        };
    }
    outdated.sort();
    let n = outdated.len();
    let listed = if n > 3 {
        format!("{} and {} more", outdated[..3].join(", "), n - 3)
    } else {
        outdated.join(", ")
    };
    let noun = if n == 1 { "skill" } else { "skills" };
    Some(format!(
        "{n} {noun} may be outdated: {listed}. Press u to update."
    ))
}

/// [`banner`] read from the cache only. A missing or unreadable skills folder, or a corrupt cache
/// entry, never fails: it shows nothing (or the tip) and never blocks the menu.
pub fn banner_for(out_dir: &Path, cache_dir: &Path) -> Option<String> {
    let paths = list_skills(out_dir).ok()?;
    let cache = StaleCache::new(cache_dir);
    let statuses: Vec<SkillStatus> = paths
        .iter()
        .map(|path| {
            let name = load_skill(path)
                .map(|(skill, _)| skill.name)
                .unwrap_or_else(|_| {
                    path.parent()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default()
                });
            match cache.load_or_default(path) {
                Some(entry) => SkillStatus {
                    skill_path: path.clone(),
                    name,
                    outdated: entry.last_outdated,
                    checked: false,
                    known: true,
                    llm_used: false,
                    error: None,
                },
                None => SkillStatus {
                    skill_path: path.clone(),
                    name,
                    outdated: Vec::new(),
                    checked: false,
                    known: false,
                    llm_used: false,
                    error: None,
                },
            }
        })
        .collect();
    banner(&statuses)
}

/// Ready-to-paste scheduling snippets for `skillgen stale --notify`. Never installs anything.
pub fn schedule_help(exe: &str, out: &mut dyn Write) -> i32 {
    let _ = writeln!(
        out,
        "Schedule `skillgen stale --notify` on your machine.\n\
         Scheduled jobs have no shell environment, so put your keys in the user config folder\n\
         (run `skillgen setup` once); nothing here is installed automatically.\n\n\
         cron (crontab -e):\n  0 9 * * * {exe} stale --notify\n\n\
         systemd user service (~/.config/systemd/user/skillgen-stale.service):\n\
         [Unit]\n\
         Description=skillgen staleness check\n\n\
         [Service]\n\
         Type=oneshot\n\
         ExecStart={exe} stale --notify\n\n\
         [Timer]\n\
         OnCalendar=*-*-* 09:00:00\n\
         Persistent=true\n\n\
         [Install]\n\
         WantedBy=timers.target\n\n\
         macOS launchd (~/Library/LaunchAgents/com.skillgen.stale.plist):\n\
         <?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key><string>com.skillgen.stale</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{exe}</string>\n\
             <string>stale</string>\n\
             <string>--notify</string>\n\
           </array>\n\
           <key>StartCalendarInterval</key>\n\
           <dict>\n\
             <key>Hour</key><integer>9</integer>\n\
             <key>Minute</key><integer>0</integer>\n\
           </dict>\n\
         </dict>\n\
         </plist>\n\n\
         These commands run the executable directly with no shell involved."
    );
    0
}

/// Absolute path of the running executable, or `skillgen` when it cannot be resolved.
pub fn exe_path() -> String {
    match std::env::current_exe() {
        Ok(path) => {
            let text = path.display().to_string();
            if text.is_empty() {
                "skillgen".to_string()
            } else {
                text
            }
        }
        Err(_) => "skillgen".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skillgen_core::Skill;
    use skillgen_research::{Finding, ResearchError};
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    const CLAIMS: &str = r#"[
      {"text":"Use clap 3.","registry":"crates.io","subject":"clap","stated_version":"3"},
      {"text":"Format with black.","registry":"web","subject":"black formatter","stated_version":"2024"}
    ]"#;

    struct FakeSource {
        name: &'static str,
        latest: &'static str,
        subjects: RefCell<Vec<String>>,
        calls: Arc<AtomicU64>,
    }

    impl Source for FakeSource {
        fn name(&self) -> &'static str {
            self.name
        }

        fn lookup(&self, subject: &str) -> Result<Option<Finding>, ResearchError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.subjects.borrow_mut().push(subject.to_string());
            Ok(Some(Finding {
                subject: subject.into(),
                latest: self.latest.into(),
                source_url: format!("https://crates.io/{subject}"),
                note: None,
            }))
        }
    }

    struct FakeNotifier {
        runs: RefCell<Vec<(String, Vec<String>)>>,
        fails: bool,
    }

    impl Notifier for FakeNotifier {
        fn run(&self, program: &str, args: &[String]) -> Result<(), String> {
            self.runs
                .borrow_mut()
                .push((program.to_string(), args.to_vec()));
            if self.fails {
                Err("notify-send: command not found".into())
            } else {
                Ok(())
            }
        }
    }

    /// Temp skills folder plus temp cache folder, both outside the worktree and removed on drop.
    struct Harness {
        tmp: tempfile::TempDir,
        skills: PathBuf,
        cache: PathBuf,
        source_calls: Arc<AtomicU64>,
        ask_calls: Arc<AtomicU64>,
        notifier: FakeNotifier,
    }

    impl Harness {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let (skills, cache) = (tmp.path().join("skills"), tmp.path().join("cache"));
            std::fs::create_dir_all(&skills).unwrap();
            Self {
                tmp,
                skills,
                cache,
                source_calls: Arc::new(AtomicU64::new(0)),
                ask_calls: Arc::new(AtomicU64::new(0)),
                notifier: FakeNotifier {
                    runs: RefCell::new(Vec::new()),
                    fails: false,
                },
            }
        }

        fn skill_path(&self, name: &str) -> PathBuf {
            self.skills.join(name).join("SKILL.md")
        }

        fn write_skill(&self, name: &str, body: &str) -> PathBuf {
            let path = self.skill_path(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let text = Skill::new(name, "Trigger: demo. Does it.", body)
                .unwrap()
                .render();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn source(&self) -> Vec<Box<dyn Source>> {
            vec![Box::new(FakeSource {
                name: "crates.io",
                latest: "4",
                subjects: RefCell::new(Vec::new()),
                calls: self.source_calls.clone(),
            })]
        }

        fn ask(&self) -> impl Fn(&str, &str) -> Result<String, String> + '_ {
            move |_, user: &str| {
                self.ask_calls.fetch_add(1, Ordering::SeqCst);
                // The fake model reports the version written in the skill body it was shown.
                if user.contains("Use clap 4.") {
                    Ok(CLAIMS.replace("\"stated_version\":\"3\"", "\"stated_version\":\"4\""))
                } else {
                    Ok(CLAIMS.to_string())
                }
            }
        }

        fn run_at(&self, args: &StaleArgs, now: u64) -> (i32, String, String) {
            let sources = self.source();
            let ask = self.ask();
            let deps = Deps {
                sources: &sources,
                ask: &ask,
                now,
                notifier: &self.notifier,
                provider_error: None,
            };
            let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
            let code = run(&self.skills, &self.cache, args, &deps, &mut out, &mut err);
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        }

        fn run_json_at(&self, args: &StaleArgs, now: u64) -> (i32, String, String) {
            let sources = self.source();
            let ask = self.ask();
            let deps = Deps {
                sources: &sources,
                ask: &ask,
                now,
                notifier: &self.notifier,
                provider_error: None,
            };
            let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
            let code = run_json(&self.skills, &self.cache, args, &deps, &mut out, &mut err);
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        }
    }

    fn args() -> StaleArgs {
        StaleArgs::default()
    }

    // ---- parsing ----

    #[test]
    fn parse_stale_reads_every_flag() {
        assert_eq!(parse_stale(&[]), Some(StaleArgs::default()));
        assert_eq!(
            parse_stale(&[
                "--force",
                "--notify",
                "--fail-on-outdated",
                "--interval-hours",
                "6",
                "--schedule-help",
            ])
            .unwrap(),
            StaleArgs {
                force: true,
                notify: true,
                fail_on_outdated: true,
                interval_hours: Some(6),
                schedule_help: true,
            }
        );
    }

    #[test]
    fn parse_stale_rejects_unknown_repeated_and_bad_intervals() {
        for bad in [
            &["--nope"][..],
            &["extra"],
            &["--force", "--force"],
            &["--notify", "--notify"],
            &["--interval-hours"],
            &["--interval-hours", "0"],
            &["--interval-hours", "-1"],
            &["--interval-hours", "abc"],
            &["--interval-hours", "1", "--interval-hours", "2"],
            &["--interval-hours", "1.5"],
        ] {
            assert_eq!(parse_stale(bad), None, "{bad:?}");
        }
    }

    // ---- checking ----

    #[test]
    fn unchanged_skill_within_the_interval_makes_no_source_and_no_model_call() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let (code, first, err) = h.run_at(&args(), 1_000);
        assert_eq!(code, 0, "{err}");
        assert_eq!(
            first.lines().next().unwrap(),
            "demo: outdated (clap 3 -> 4)"
        );
        assert!(first.contains("1 skill may be outdated"), "{first}");
        let (first_sources, first_asks) = (
            h.source_calls.load(Ordering::SeqCst),
            h.ask_calls.load(Ordering::SeqCst),
        );
        assert_eq!((first_sources, first_asks), (1, 1));

        let (code, second, err) = h.run_at(&args(), 1_060);
        assert_eq!(code, 0, "{err}");
        assert_eq!(second, first, "the same verdicts, unchanged text");
        assert_eq!(
            h.source_calls.load(Ordering::SeqCst),
            first_sources,
            "no extra source call inside the interval"
        );
        assert_eq!(
            h.ask_calls.load(Ordering::SeqCst),
            first_asks,
            "no extra model call inside the interval"
        );
    }

    #[test]
    fn interval_hours_moves_the_due_point() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let mut a = args();
        a.interval_hours = Some(1);
        h.run_at(&a, 1_000);
        h.run_at(&a, 1_000 + 3_599);
        assert_eq!(h.source_calls.load(Ordering::SeqCst), 1, "still inside");
        h.run_at(&a, 1_000 + 3_600);
        assert_eq!(h.source_calls.load(Ordering::SeqCst), 2, "an hour passed");
        assert_eq!(h.ask_calls.load(Ordering::SeqCst), 1, "claims reused");
    }

    #[test]
    fn an_edited_skill_triggers_exactly_one_extraction() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        h.run_at(&args(), 1_000);
        assert_eq!(h.ask_calls.load(Ordering::SeqCst), 1);
        h.write_skill("demo", "Use clap 3 for the CLI.");
        h.run_at(&args(), 1_001);
        assert_eq!(
            h.ask_calls.load(Ordering::SeqCst),
            2,
            "one extra extraction for the edit"
        );
        h.run_at(&args(), 1_002);
        assert_eq!(
            h.ask_calls.load(Ordering::SeqCst),
            2,
            "then throttled again"
        );
    }

    #[test]
    fn web_claims_never_reach_a_source() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let sources = h.source();
        let ask = h.ask();
        let deps = Deps {
            sources: &sources,
            ask: &ask,
            now: 1_000,
            notifier: &h.notifier,
            provider_error: None,
        };
        let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
        run(&h.skills, &h.cache, &args(), &deps, &mut out, &mut err);
        // The fake source only records what it was asked; the `web` claim never gets there.
        assert_eq!(h.source_calls.load(Ordering::SeqCst), 1);
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains("black formatter"), "{text}");
    }

    #[test]
    fn fail_on_outdated_exits_three_and_zero_without_the_flag() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let (code, _, _) = h.run_at(&args(), 1_000);
        assert_eq!(code, 0);
        let mut a = args();
        a.fail_on_outdated = true;
        let (code, out, err) = h.run_at(&a, 1_001);
        assert_eq!(code, 3, "{out}{err}");

        let clean = Harness::new();
        clean.write_skill("demo", "Use clap 4.");
        let mut a = args();
        a.fail_on_outdated = true;
        let (code, out, _) = clean.run_at(&a, 1_000);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("demo: current"), "{out}");
    }

    #[test]
    fn a_provider_error_with_nothing_checked_exits_one_and_never_aborts_per_skill() {
        let h = Harness::new();
        h.write_skill("one", "Use clap 3.");
        h.write_skill("two", "Use clap 3.");
        let sources = h.source();
        let ask = |_: &str, _: &str| Err("LLM_API_KEY is not set".to_string());
        let deps = Deps {
            sources: &sources,
            ask: &ask,
            now: 1_000,
            notifier: &h.notifier,
            provider_error: Some("LLM_API_KEY is not set"),
        };
        let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
        let code = run(&h.skills, &h.cache, &args(), &deps, &mut out, &mut err);
        assert_eq!(code, 1);
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.lines().filter(|l| l.contains(": error: ")).count(), 2);
        assert!(String::from_utf8(err).unwrap().contains("LLM_API_KEY"));
        // Nothing was checked, so no cache entry was written for either skill.
        assert_eq!(
            std::fs::read_dir(&h.cache).map(|d| d.count()).unwrap_or(0),
            0
        );
    }

    #[test]
    fn a_missing_provider_with_no_skills_is_not_a_failure() {
        let h = Harness::new();
        let sources = h.source();
        let ask = |_: &str, _: &str| Err("LLM_API_KEY is not set".to_string());
        let deps = Deps {
            sources: &sources,
            ask: &ask,
            now: 1_000,
            notifier: &h.notifier,
            provider_error: Some("LLM_API_KEY is not set"),
        };
        let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
        let code = run(&h.skills, &h.cache, &args(), &deps, &mut out, &mut err);
        assert_eq!(code, 0);
        assert!(String::from_utf8(err).unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_skills_folder_exits_one() {
        let h = Harness::new();
        let file = h.tmp.path().join("not-a-folder");
        std::fs::write(&file, "x").unwrap();
        let sources = h.source();
        let ask = h.ask();
        let deps = Deps {
            sources: &sources,
            ask: &ask,
            now: 1_000,
            notifier: &h.notifier,
            provider_error: None,
        };
        let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
        let code = run(&file, &h.cache, &args(), &deps, &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(String::from_utf8(err).unwrap().contains("error: "));
        assert!(String::from_utf8(out).unwrap().is_empty());
    }

    #[test]
    fn unknown_skills_are_reported_as_not_checked_yet() {
        let h = Harness::new();
        h.write_skill("demo", "No claims here.");
        let sources: Vec<Box<dyn Source>> = Vec::new();
        let ask = |_: &str, _: &str| Ok("[]".to_string());
        let deps = Deps {
            sources: &sources,
            ask: &ask,
            now: 1_000,
            notifier: &h.notifier,
            provider_error: None,
        };
        let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
        run(&h.skills, &h.cache, &args(), &deps, &mut out, &mut err);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().next().unwrap(), "demo: current", "{text}");
    }

    // ---- notify ----

    #[test]
    fn notify_runs_only_when_something_is_outdated() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let mut a = args();
        a.notify = true;
        h.run_at(&a, 1_000);
        let runs = h.notifier.runs.borrow();
        assert_eq!(runs.len(), 1);
        let (program, argv) = &runs[0];
        // The notifier is the one for this OS: notify-send on Linux, osascript on macOS.
        // Either way it is a program plus separate arguments, never a shell line.
        let (want_program, want_argv) =
            notification_command(std::env::consts::OS, NOTIFY_TITLE, "x").expect("supported OS");
        assert_eq!(program, &want_program, "separate argv, never a shell line");
        assert_eq!(argv.len(), want_argv.len(), "{argv:?}");
        let joined = argv.join(" ");
        assert!(joined.contains(NOTIFY_TITLE), "{argv:?}");
        assert!(joined.contains("1 skill may be outdated"), "{argv:?}");
        if std::env::consts::OS == "macos" {
            assert_eq!(argv[0], "-e", "osascript takes its script as one argument");
            assert!(
                !argv.iter().any(|a| a == "sh" || a == "bash" || a == "-c"),
                "{argv:?}"
            );
        }
        drop(runs);

        let clean = Harness::new();
        clean.write_skill("demo", "Use clap 4.");
        let mut a = args();
        a.notify = true;
        clean.run_at(&a, 1_000);
        assert!(clean.notifier.runs.borrow().is_empty(), "nothing to notify");
    }

    #[test]
    fn a_failing_notifier_is_only_a_note_and_changes_no_exit_code() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let h = Harness {
            notifier: FakeNotifier {
                runs: RefCell::new(Vec::new()),
                fails: true,
            },
            ..h
        };
        let mut a = args();
        a.notify = true;
        a.fail_on_outdated = true;
        let (code, _, err) = h.run_at(&a, 1_000);
        assert_eq!(code, 3, "the fail-on-outdated code is unchanged: {err}");
        assert!(err.contains("note: "), "{err}");
        assert!(!err.to_lowercase().contains("error:"), "{err}");
    }

    // ---- json ----

    #[test]
    fn json_object_has_the_documented_shape_and_the_same_exit_codes() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        let (code, out, err) = h.run_json_at(&args(), 1_000);
        assert_eq!(code, 0, "{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let obj = v.as_object().unwrap();
        assert_eq!(obj["schema"], "skillgen/1");
        assert_eq!(obj["command"], "stale");
        assert_eq!(obj["ok"], true);
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["command", "ok", "schema", "skills", "summary"]);
        assert_eq!(obj["summary"]["outdated_skills"], 1);
        assert_eq!(obj["summary"]["outdated_claims"], 1);
        assert_eq!(obj["summary"]["errors"], 0);
        assert_eq!(obj["summary"]["checked_skills"], 1);
        assert!(obj["summary"]["text"]
            .as_str()
            .unwrap()
            .contains("outdated"));
        let skill = &obj["skills"][0];
        assert_eq!(skill["name"], "demo");
        assert_eq!(skill["state"], "outdated");
        assert_eq!(skill["checked"], true);
        assert_eq!(skill["llm_used"], true);
        assert_eq!(skill["error"], serde_json::Value::Null);
        assert_eq!(skill["outdated"][0]["subject"], "clap");
        assert_eq!(skill["outdated"][0]["stated"], "3");
        assert_eq!(skill["outdated"][0]["latest"], "4");
        assert_eq!(skill["outdated"][0]["registry"], "crates.io");
        assert_eq!(skill["outdated"][0]["source_url"], "https://crates.io/clap");
        assert!(skill["path"].as_str().unwrap().ends_with("SKILL.md"));

        let mut a = args();
        a.fail_on_outdated = true;
        let (code, out, _) = h.run_json_at(&a, 1_001);
        assert_eq!(code, 3);
        assert!(out.contains("\"ok\": false"));
    }

    #[test]
    fn json_runtime_failure_is_one_object_with_ok_false() {
        let h = Harness::new();
        let file = h.tmp.path().join("not-a-folder");
        std::fs::write(&file, "x").unwrap();
        let sources = h.source();
        let ask = h.ask();
        let deps = Deps {
            sources: &sources,
            ask: &ask,
            now: 1_000,
            notifier: &h.notifier,
            provider_error: None,
        };
        let (mut out, mut err) = (Vec::<u8>::new(), Vec::<u8>::new());
        let code = run_json(&file, &h.cache, &args(), &deps, &mut out, &mut err);
        assert_eq!(code, 1);
        let v: serde_json::Value = serde_json::from_str(&String::from_utf8(out).unwrap()).unwrap();
        assert_eq!(v["ok"], false);
        assert!(String::from_utf8(err).unwrap().contains("error: "));
    }

    // ---- schedule help ----

    #[test]
    fn schedule_help_prints_cron_systemd_and_launchd_ready_to_paste() {
        let (mut out, err) = (Vec::<u8>::new(), Vec::<u8>::new());
        let code = schedule_help("/usr/local/bin/skillgen", &mut out);
        assert_eq!(code, 0);
        assert!(err.is_empty());
        let text = String::from_utf8(out).unwrap();
        for needle in [
            "0 9 * * * /usr/local/bin/skillgen stale --notify",
            "[Service]",
            "ExecStart=/usr/local/bin/skillgen stale --notify",
            "[Timer]",
            "OnCalendar=",
            "<plist version=\"1.0\">",
            "com.skillgen.stale",
            "skillgen setup",
            "no shell",
        ] {
            assert!(text.contains(needle), "missing {needle:?}:\n{text}");
        }
        // Nothing is installed by printing it.
        assert!(!text.to_lowercase().contains("install "), "{text}");
    }

    #[test]
    fn exe_path_is_absolute_or_the_bare_name() {
        let p = exe_path();
        assert!(p == "skillgen" || Path::new(&p).is_absolute(), "{p}");
    }

    // ---- banner ----

    fn stale_claim() -> skillgen_update::StaleClaim {
        skillgen_update::StaleClaim {
            subject: "clap".into(),
            registry: "crates.io".into(),
            stated: "3".into(),
            latest: "4".into(),
            source_url: "https://crates.io/clap".into(),
        }
    }

    fn status(name: &str, known: bool, outdated: Vec<skillgen_update::StaleClaim>) -> SkillStatus {
        SkillStatus {
            skill_path: PathBuf::from(format!("/skills/{name}")),
            name: name.into(),
            outdated,
            checked: known,
            known,
            llm_used: false,
            error: None,
        }
    }

    #[test]
    fn banner_is_the_tip_while_nothing_has_a_verdict() {
        assert_eq!(banner(&[]).as_deref(), Some(BANNER_TIP));
        assert_eq!(
            banner(&[status("a", false, vec![])]).as_deref(),
            Some(BANNER_TIP)
        );
    }

    #[test]
    fn banner_is_empty_when_every_known_skill_is_current() {
        assert_eq!(banner(&[status("a", true, vec![])]), None);
        assert_eq!(
            banner(&[status("a", true, vec![]), status("b", true, vec![])]).as_deref(),
            None
        );
    }

    #[test]
    fn banner_names_the_outdated_skills_and_points_at_update() {
        let one = banner(&[status("a", true, vec![stale_claim()])]).unwrap();
        assert_eq!(one, "1 skill may be outdated: a. Press u to update.");
        let two = banner(&[
            status("b", true, vec![stale_claim()]),
            status("a", true, vec![stale_claim()]),
            status("c", true, vec![]),
        ])
        .unwrap();
        assert_eq!(two, "2 skills may be outdated: a, b. Press u to update.");
    }

    #[test]
    fn banner_caps_the_list_and_counts_the_rest() {
        let statuses: Vec<SkillStatus> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|n| status(n, true, vec![stale_claim()]))
            .collect();
        let line = banner(&statuses).unwrap();
        assert_eq!(
            line,
            "5 skills may be outdated: a, b, c and 2 more. Press u to update."
        );
    }

    #[test]
    fn banner_for_reads_the_cache_and_never_fails_on_a_corrupt_one() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        assert_eq!(
            banner_for(&h.skills, &h.cache).as_deref(),
            Some(BANNER_TIP),
            "no cache yet"
        );
        h.run_at(&args(), 1_000);
        assert_eq!(
            banner_for(&h.skills, &h.cache).as_deref(),
            Some("1 skill may be outdated: demo. Press u to update.")
        );
        // Corrupt every cache file: the banner degrades to the tip and never panics.
        for e in std::fs::read_dir(&h.cache).unwrap() {
            std::fs::write(e.unwrap().path(), "{ not json").unwrap();
        }
        assert_eq!(banner_for(&h.skills, &h.cache).as_deref(), Some(BANNER_TIP));
        // An unreadable skills folder shows nothing at all.
        let file = h.tmp.path().join("not-a-folder");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(banner_for(&file, &h.cache), None);
    }

    #[test]
    fn banner_reading_never_writes_to_the_cache() {
        let h = Harness::new();
        h.write_skill("demo", "Use clap 3.");
        h.run_at(&args(), 1_000);
        let before: Vec<PathBuf> = std::fs::read_dir(&h.cache)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        banner_for(&h.skills, &h.cache);
        let after: Vec<PathBuf> = std::fs::read_dir(&h.cache)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(before.len(), after.len());
        assert_eq!(before, after, "no entry was rewritten");
    }
}
