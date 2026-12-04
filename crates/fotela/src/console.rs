//! What an administrator sees and changes about the server from the page
//! (OpenSpec `admin-console`): the desk of long jobs, and the routes under
//! `/api/admin/`. Every one is an `Administrator` entry of the route table.
//!
//! A long job (a backup today) runs one at a time, server-wide: a second
//! start while one runs is refused with a sentence naming the one that runs.
//! The desk keeps what runs, how far it has come, and how the last job of
//! each kind ended. What a job does is its own module's; the desk only
//! knows that it runs.

use crate::serve::App;
use axum::Json;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use fotela_protocol::Timestamp;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// A long job an administrator starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Backup,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Backup => "backup",
        }
    }
}

struct Running {
    kind: Kind,
    library: Option<String>,
    started: Timestamp,
    done: u64,
    total: u64,
}

impl Running {
    /// What a refused start is told: "a backup is running".
    fn sentence(&self) -> String {
        let what = match self.kind {
            Kind::Backup => "a backup".to_owned(),
        };
        match &self.library {
            Some(slug) => format!("{what} of {slug} is running"),
            None => format!("{what} is running"),
        }
    }
}

struct Last {
    library: Option<String>,
    started: Timestamp,
    finished: Timestamp,
    ok: bool,
    summary: String,
}

#[derive(Default)]
struct Now {
    running: Option<Running>,
    last: BTreeMap<Kind, Last>,
}

/// One long job at a time, server-wide, and how the last of each kind ended.
#[derive(Default)]
pub(crate) struct Jobs {
    now: Mutex<Now>,
}

pub(crate) fn time_now() -> Timestamp {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Timestamp::from_unix_seconds(seconds)
}

impl Jobs {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take the desk for a job of `kind`, about `library` when it is about
    /// one. `Err`: the sentence that names the job that runs.
    pub(crate) fn begin(self: &Arc<Self>, kind: Kind, library: Option<String>) -> Result<Ticket, String> {
        let mut now = self.now();
        if let Some(running) = &now.running {
            return Err(running.sentence());
        }
        now.running = Some(Running {
            kind,
            library,
            started: time_now(),
            done: 0,
            total: 0,
        });
        Ok(Ticket {
            jobs: self.clone(),
            ended: false,
        })
    }

    /// What `GET /api/admin/jobs` answers: `running` while a job runs, and
    /// `last`, by kind, how the last of each ended.
    pub(crate) fn answer(&self) -> serde_json::Value {
        let now = self.now();
        let mut out = serde_json::json!({ "last": {} });
        if let Some(r) = &now.running {
            out["running"] = serde_json::json!({
                "kind": r.kind.name(),
                "started": r.started,
                "progress": { "done": r.done, "total": r.total },
            });
            if let Some(slug) = &r.library {
                out["running"]["library"] = slug.as_str().into();
            }
        }
        for (kind, l) in &now.last {
            let mut last = serde_json::json!({
                "started": l.started,
                "finished": l.finished,
                "ok": l.ok,
                "summary": l.summary,
            });
            if let Some(slug) = &l.library {
                last["library"] = slug.as_str().into();
            }
            out["last"][kind.name()] = last;
        }
        out
    }

    fn end(&self, ok: bool, summary: String) {
        let mut now = self.now();
        if let Some(r) = now.running.take() {
            let last = Last {
                library: r.library,
                started: r.started,
                finished: time_now(),
                ok,
                summary,
            };
            now.last.insert(r.kind, last);
        }
    }
}

/// The desk while one job runs. Its end is said with [`Ticket::end`]; a
/// ticket dropped without it (a panic, a task that was given up) ends the
/// job as abandoned, so the desk is never held by a job that is gone.
pub(crate) struct Ticket {
    jobs: Arc<Jobs>,
    ended: bool,
}

impl Ticket {
    /// How far the job has come: `done` of `total`, in its own unit.
    pub(crate) fn progress(&self, done: u64, total: u64) {
        if let Some(r) = self.jobs.now().running.as_mut() {
            (r.done, r.total) = (done, total);
        }
    }

    /// The job ended: whether it did what it was for, and what to tell a person.
    pub(crate) fn end(mut self, ok: bool, summary: String) {
        self.ended = true;
        self.jobs.end(ok, summary);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.ended {
            self.jobs.end(false, "the job was abandoned".into());
        }
    }
}

/// `GET /api/admin/jobs`
pub(crate) async fn jobs(State(app): State<Arc<App>>) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(app.jobs.answer())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_runs_at_a_time_and_a_second_is_told_which_runs() {
        let jobs = Arc::new(Jobs::default());
        assert_eq!(jobs.answer(), serde_json::json!({ "last": {} }));
        let ticket = jobs.begin(Kind::Backup, None).unwrap();
        ticket.progress(3, 10);
        assert_eq!(jobs.begin(Kind::Backup, None).err().unwrap(), "a backup is running");
        let running = &jobs.answer()["running"];
        assert_eq!(running["kind"], "backup");
        assert_eq!(running["progress"], serde_json::json!({ "done": 3, "total": 10 }));
        assert!(running.get("library").is_none());

        ticket.end(true, "complete; 0 problems".into());
        let answer = jobs.answer();
        assert!(answer.get("running").is_none(), "{answer}");
        assert_eq!(answer["last"]["backup"]["ok"], true);
        assert_eq!(answer["last"]["backup"]["summary"], "complete; 0 problems");
        jobs.begin(Kind::Backup, None)
            .expect("the desk is free again")
            .end(false, "failed".into());
        assert_eq!(jobs.answer()["last"]["backup"]["summary"], "failed", "the last one is kept");
    }

    #[test]
    fn a_ticket_dropped_without_an_end_frees_the_desk_and_says_the_job_was_abandoned() {
        let jobs = Arc::new(Jobs::default());
        drop(jobs.begin(Kind::Backup, None).unwrap());
        let answer = jobs.answer();
        assert!(answer.get("running").is_none(), "{answer}");
        assert_eq!(answer["last"]["backup"]["ok"], false);
        assert_eq!(answer["last"]["backup"]["summary"], "the job was abandoned");
        assert!(jobs.begin(Kind::Backup, None).is_ok());
    }
}
