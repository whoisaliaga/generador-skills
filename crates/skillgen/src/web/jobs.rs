//! The in-memory job table: one worker thread per job, at most two running, finished jobs kept
//! ten minutes for polling, and a best-effort cancel flag.
use crate::web::http::ApiError;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// At most this many jobs run at once.
pub const MAX_RUNNING: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Progress {
    at: u64,
    message: String,
}

#[derive(Debug, Default, Clone)]
struct JobState {
    state: &'static str,
    progress: Vec<Progress>,
    result: Option<Value>,
    error: Option<(String, String)>,
}

/// One job, shared between the table, the worker and the poller.
pub struct Job {
    pub id: String,
    pub kind: String,
    pub created_at: u64,
    cancel: AtomicBool,
    state: Mutex<JobState>,
}

/// What a worker receives: progress reporting and the cancel flag.
#[derive(Clone)]
pub struct JobCtx {
    job: Arc<Job>,
}

impl JobCtx {
    /// Append one plain-language progress line.
    pub fn progress(&self, at: u64, message: impl Into<String>) {
        if let Ok(mut state) = self.job.state.lock() {
            state.progress.push(Progress {
                at,
                message: message.into(),
            });
        }
    }

    pub fn cancelled(&self) -> bool {
        self.job.cancel.load(Ordering::SeqCst)
    }
}

struct Inner {
    next: u64,
    jobs: HashMap<String, Arc<Job>>,
}

/// The table, with an injectable retention window so tests do not sleep.
pub struct Jobs {
    inner: Mutex<Inner>,
    retention_secs: u64,
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new(crate::web::JOB_RETENTION_SECS)
    }
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Jobs")
    }
}

impl Jobs {
    pub fn new(retention_secs: u64) -> Self {
        Self {
            inner: Mutex::new(Inner {
                next: 1,
                jobs: HashMap::new(),
            }),
            retention_secs,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A poisoned lock only means a previous handler panicked; the table itself is still usable.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Drop finished jobs older than the retention window.
    pub fn prune(&self, now: u64) {
        let mut inner = self.lock();
        let retention = self.retention_secs;
        inner.jobs.retain(|_, job| {
            let finished = job
                .state
                .lock()
                .map(|s| s.state != "running")
                .unwrap_or(false);
            !(finished && now.saturating_sub(job.created_at) >= retention)
        });
    }

    /// Number of jobs currently running.
    pub fn running(&self) -> usize {
        self.lock()
            .jobs
            .values()
            .filter(|j| {
                j.state
                    .lock()
                    .map(|s| s.state == "running")
                    .unwrap_or(false)
            })
            .count()
    }

    /// Queue a job. `429 busy` when two are already running.
    pub fn start<F>(&self, kind: &str, now: u64, work: F) -> Result<String, ApiError>
    where
        F: FnOnce(JobCtx) -> Result<Value, ApiError> + Send + 'static,
    {
        self.prune(now);
        let mut inner = self.lock();
        let running = inner
            .jobs
            .values()
            .filter(|j| {
                j.state
                    .lock()
                    .map(|s| s.state == "running")
                    .unwrap_or(false)
            })
            .count();
        if running >= MAX_RUNNING {
            return Err(ApiError::busy());
        }
        let id = format!("j{}", inner.next);
        inner.next += 1;
        let job = Arc::new(Job {
            id: id.clone(),
            kind: kind.to_string(),
            created_at: now,
            cancel: AtomicBool::new(false),
            state: Mutex::new(JobState {
                state: "running",
                ..Default::default()
            }),
        });
        inner.jobs.insert(id.clone(), Arc::clone(&job));
        drop(inner);
        let ctx = JobCtx {
            job: Arc::clone(&job),
        };
        std::thread::spawn(move || {
            let outcome = work(ctx.clone());
            let cancelled = ctx.cancelled();
            if let Ok(mut state) = job.state.lock() {
                // A cancel wins over a late result: the app must never act on a cancelled job.
                if cancelled {
                    state.state = "error";
                    state.error = Some(("cancelled".into(), "the job was cancelled".into()));
                } else {
                    match outcome {
                        Ok(value) => {
                            state.state = "done";
                            state.result = Some(value);
                        }
                        Err(e) => {
                            state.state = "error";
                            state.error = Some((e.code.to_string(), e.message));
                        }
                    }
                }
            }
        });
        Ok(id)
    }

    /// `GET /api/jobs/{id}` shape, or `404`.
    pub fn get(&self, id: &str, now: u64) -> Result<Value, ApiError> {
        self.prune(now);
        let job = self
            .lock()
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::not_found("no such job"))?;
        let state = job
            .state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|e| e.into_inner().clone());
        let error = state
            .error
            .map(|(code, message)| json!({ "code": code, "message": message }));
        Ok(json!({
            "id": job.id,
            "kind": job.kind,
            "state": state.state,
            "progress": state.progress.iter().map(|p| json!({"at": p.at, "message": p.message})).collect::<Vec<_>>(),
            "result": state.result,
            "error": error,
        }))
    }

    /// `DELETE /api/jobs/{id}`: set the flag and, if it is still running, move it to `error` with
    /// code `cancelled` at once so the app stops polling.
    pub fn cancel(&self, id: &str, _now: u64) -> Result<Value, ApiError> {
        let job = self
            .lock()
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::not_found("no such job"))?;
        job.cancel.store(true, Ordering::SeqCst);
        if let Ok(mut state) = job.state.lock() {
            if state.state == "running" {
                state.state = "error";
                state.error = Some(("cancelled".into(), "the job was cancelled".into()));
            }
        }
        Ok(json!({ "cancelled": true }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_done(jobs: &Jobs, id: &str, now: u64) -> Value {
        for _ in 0..200 {
            let v = jobs.get(id, now).unwrap();
            if v["state"] != "running" {
                return v;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("job {id} never finished");
    }

    #[test]
    fn running_jobs_are_capped_and_busy_is_429() {
        let jobs = Jobs::new(600);
        let gate = Arc::new(Mutex::new(false));
        let mut ids = Vec::new();
        for i in 0..MAX_RUNNING {
            let g = Arc::clone(&gate);
            ids.push(
                jobs.start("create", 1, move |ctx| {
                    while !*g.lock().unwrap() {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    ctx.progress(1, "done");
                    Ok(json!({ "n": i }))
                })
                .unwrap(),
            );
        }
        assert_eq!(jobs.running(), MAX_RUNNING);
        let err = jobs.start("create", 1, |_| Ok(json!(null))).unwrap_err();
        assert_eq!((err.status, err.code), (429, "busy"));
        *gate.lock().unwrap() = true;
        for id in ids {
            assert_eq!(wait_done(&jobs, &id, 1)["state"], "done");
        }
        assert_eq!(jobs.running(), 0);
        // A freed slot accepts a new job.
        let id = jobs.start("create", 1, |_| Ok(json!(true))).unwrap();
        assert_eq!(wait_done(&jobs, &id, 1)["result"], json!(true));
    }

    #[test]
    fn progress_and_result_are_visible_and_errors_map_the_envelope() {
        let jobs = Jobs::new(600);
        let id = jobs
            .start("create", 10, |ctx| {
                ctx.progress(11, "Asking the AI to write the skill");
                Ok(json!({ "raw": "x" }))
            })
            .unwrap();
        let v = wait_done(&jobs, &id, 10);
        assert_eq!(v["id"], json!(id));
        assert_eq!(v["kind"], json!("create"));
        assert_eq!(v["state"], json!("done"));
        assert_eq!(
            v["progress"][0]["message"],
            json!("Asking the AI to write the skill")
        );
        assert_eq!(v["progress"][0]["at"], json!(11));
        assert_eq!(v["result"], json!({"raw": "x"}));
        assert_eq!(v["error"], Value::Null);

        let id = jobs
            .start("create", 10, |_| {
                Err(ApiError::not_configured("LLM_API_KEY is not set"))
            })
            .unwrap();
        let v = wait_done(&jobs, &id, 10);
        assert_eq!(v["state"], json!("error"));
        assert_eq!(v["error"]["code"], json!("not_configured"));
        assert!(v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("LLM_API_KEY"));
    }

    #[test]
    fn cancel_is_best_effort_and_wins_over_a_late_result() {
        let jobs = Jobs::new(600);
        let gate = Arc::new(Mutex::new(false));
        let g = Arc::clone(&gate);
        let id = jobs
            .start("create", 1, move |ctx| {
                while !*g.lock().unwrap() {
                    if ctx.cancelled() {
                        return Ok(json!({ "late": true }));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Ok(json!(null))
            })
            .unwrap();
        let out = jobs.cancel(&id, 1).unwrap();
        assert_eq!(out, json!({ "cancelled": true }));
        // The state is already terminal so the app stops polling.
        assert_eq!(jobs.get(&id, 1).unwrap()["state"], json!("error"));
        let v = wait_done(&jobs, &id, 1);
        assert_eq!(v["error"]["code"], json!("cancelled"));
        assert_eq!(v["result"], Value::Null);
        assert_eq!(jobs.cancel("nope", 1).unwrap_err().code, "not_found");
    }

    #[test]
    fn finished_jobs_are_dropped_after_the_retention_window() {
        let jobs = Jobs::new(10);
        let id = jobs.start("suggest", 100, |_| Ok(json!(null))).unwrap();
        wait_done(&jobs, &id, 100);
        assert!(jobs.get(&id, 109).is_ok());
        assert_eq!(jobs.get(&id, 110).unwrap_err().status, 404);
    }

    #[test]
    fn unknown_job_is_404() {
        let jobs = Jobs::new(600);
        assert_eq!(jobs.get("j9", 1).unwrap_err().code, "not_found");
    }
}
