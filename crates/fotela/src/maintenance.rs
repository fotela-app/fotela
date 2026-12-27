//! Maintenance an administrator starts from the page (OpenSpec
//! `admin-console`, D7, U2 and U6): verifying the libraries and emptying the
//! trash, each a job of the server's one desk ([`Jobs`](crate::console::Jobs)).
//!
//! A verify is `fotela verify`'s [`VerifyRun`](fotela_core::VerifyRun): its
//! steps and its end are writer jobs, and the reading of originals runs
//! beside them, so writes are answered meanwhile. It only reads: every
//! writer job of it answers `Ok`, whatever went wrong, so that nothing it
//! meets stops the writer.
//!
//! Emptying the trash removes what has been in it 30 days or more, from the
//! page once when an administrator asks (with the password again) and
//! every day under `serve --empty-trash`, through the same round: each
//! library in writer jobs of its own ([`trash::begin`], `step`, `finish`),
//! after any backup that takes its cut and pushes has ended
//! ([`BackupDesk::purging`]), and not at all while a backup folder is set up
//! and its newest backup is not known to be complete
//! ([`BackupDesk::purge_refusal`]) or lacks a copy it lists
//! ([`BackupDesk::copies_refusal`]). Both take the desk, so no
//! two jobs overlap; the daily round, finding it taken, tries again within a
//! minute, and kept from emptying by a backup, within the hour, recording
//! a round again only when the reason has changed. No other route purges:
//! the write route refuses `asset.purge`.
//!
//! [`trash::begin`]: fotela_core::trash::begin
//! [`BackupDesk::purging`]: crate::backup::BackupDesk::purging
//! [`BackupDesk::purge_refusal`]: crate::backup::BackupDesk::purge_refusal
//! [`BackupDesk::copies_refusal`]: crate::backup::BackupDesk::copies_refusal

use crate::auth::Identity;
use crate::console::{Kind, MAX_FINDINGS, Ticket};
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::trash::{self, EmptyReport};
use fotela_core::{Error, Instance, VerifyOptions, VerifyReport, Writer};
use fotela_protocol::Leftover;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn accepted() -> Response {
    (
        StatusCode::ACCEPTED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({})),
    )
        .into_response()
}

/// `POST /api/admin/verify` `{"full"}`: verify every library, as `fotela
/// verify [--full]` does. 202: the job has begun, and `GET /api/admin/jobs`
/// follows it.
pub(crate) async fn verify(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let full = match parse_full(&body) {
        Ok(full) => full,
        Err(message) => return bad_request(message),
    };
    if app.writer.stopped() {
        return fail_stop(&app, &Error::Environment("the writer has stopped".into())).into_response();
    }
    let ticket = match app.jobs.begin(Kind::Verify, None) {
        Ok(ticket) => ticket,
        Err(running) => return Failure(StatusCode::CONFLICT, running.into()).into_response(),
    };
    tokio::spawn(verify_job(app.writer.clone(), ticket, VerifyOptions { full }));
    accepted()
}

fn parse_full(body: &[u8]) -> Result<bool, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["full"])?;
    match object.get("full") {
        Some(serde_json::Value::Bool(full)) => Ok(*full),
        Some(_) => Err("\"full\" is not true or false".into()),
        None => Err("\"full\" is missing".into()),
    }
}

/// The verify job: holds the desk until it ends, and says how.
async fn verify_job(writer: Writer, ticket: Ticket, options: VerifyOptions) {
    match verify_steps(&writer, &ticket, options).await {
        Ok(report) => {
            let findings = findings(&report);
            ticket.end_with(report.ok(), report.summary(), findings);
        }
        Err(message) => {
            eprintln!("error: verify: {message}");
            ticket.end(false, message);
        }
    }
}

/// Errors first, then warnings, each with its `level`; `None` when there is neither.
fn findings(report: &VerifyReport) -> Option<serde_json::Value> {
    let all = (report.errors.iter().map(|i| ("error", i)))
        .chain(report.warnings.iter().map(|i| ("warning", i)))
        .take(MAX_FINDINGS)
        .map(|(level, issue)| {
            let mut found = serde_json::to_value(issue).expect("an issue serialises");
            found["level"] = level.into();
            found
        });
    let all: Vec<_> = all.collect();
    (!all.is_empty()).then(|| all.into())
}

/// Run `f` on the writer as a job that cannot stop it: whatever goes wrong,
/// a panic included, is this job's. `Err`: what ended it, for a person.
async fn reading<T: Send + 'static>(
    writer: &Writer,
    f: impl FnOnce(&Instance) -> fotela_core::Result<T> + Send + 'static,
) -> Result<T, String> {
    let w = writer.clone();
    let done = tokio::task::spawn_blocking(move || {
        w.run(move |inst| {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(inst)))
                .unwrap_or_else(|_| Err(Error::Environment("the verify could not go on".into())));
            Ok(done)
        })
    })
    .await
    .map_err(|_| "the verify was abandoned".to_owned())?;
    // The outer error: only a writer that had stopped before.
    done.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

/// Every step of the verify: the writer's, then the reading beside it, then the end.
async fn verify_steps(writer: &Writer, ticket: &Ticket, options: VerifyOptions) -> Result<VerifyReport, String> {
    let mut run = reading(writer, move |inst| inst.verify_begin(None, options)).await?;
    loop {
        let (back, more) = reading(writer, move |inst| {
            let more = run.step(inst)?;
            Ok((run, more))
        })
        .await?;
        run = back;
        let (done, total) = run.progress();
        ticket.progress(done, total);
        if !more {
            break;
        }
    }
    loop {
        let (back, more) = tokio::task::spawn_blocking(move || {
            let more = run.read();
            (run, more)
        })
        .await
        .map_err(|_| "the verify was abandoned".to_owned())?;
        run = back;
        let (done, total) = run.progress();
        ticket.progress(done, total);
        if !more {
            break;
        }
    }
    reading(writer, move |inst| run.finish(inst)).await
}

// ---- Emptying the trash ---------------------------------------------------------------------

/// `GET /api/admin/trash`: what emptying would remove now, per library, and
/// `refused`, why nothing would be, when a backup keeps it from it.
pub(crate) async fn trash_plan(State(app): State<Arc<App>>) -> Response {
    let retention_s = app.trash_retention_s;
    let w = app.writer.clone();
    let planned = tokio::task::spawn_blocking(move || {
        w.run(move |inst| {
            // It only reads: whatever goes wrong is this request's, never the writer's.
            let planned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (inst.libraries().iter())
                    .map(|lib| Ok((lib.slug.to_string(), trash::plan(inst, lib.slug.as_str(), retention_s)?)))
                    .collect::<fotela_core::Result<Vec<_>>>()
            }))
            .unwrap_or_else(|_| Err(Error::Environment("the trash could not be looked at".into())));
            Ok(planned)
        })
    })
    .await;
    let planned = match planned {
        Ok(Ok(Ok(planned))) => planned,
        Ok(Ok(Err(e))) => return Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()).into_response(),
        Ok(Err(e)) => return fail_stop(&app, &e).into_response(),
        Err(_) => return Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response(),
    };
    let libraries: Vec<_> = (planned.iter())
        .map(|(slug, plan)| {
            serde_json::json!({
                "slug": slug,
                "assets": plan.assets.len(),
                "bytes": plan.bytes,
                "leftovers": plan.leftovers.len(),
            })
        })
        .collect();
    let mut body = serde_json::json!({ "older_than_s": retention_s, "libraries": libraries });
    if let Some(why) = kept_from_emptying(&app) {
        body["refused"] = why.into();
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `POST /api/admin/trash/empty` `{"password"}`: empty the trash of every
/// library now, of what the daily emptying would remove. 202: the job has
/// begun; 409 while another runs, or while a backup keeps it from removing
/// anything (the answer says why).
pub(crate) async fn trash_empty(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let password = match parse_password(&body) {
        Ok(password) => password,
        Err(message) => return bad_request(message),
    };
    let refused =
        "log in to empty the trash; without a login, stop the server and run `fotela trash empty --library <slug> --apply`";
    if let Some(refusal) = password_again(&app, &identity, &peer, &headers, password, refused).await {
        return refusal;
    }
    if app.writer.stopped() {
        return fail_stop(&app, &Error::Environment("the writer has stopped".into())).into_response();
    }
    if let Some(why) = app.backup.purge_refusal() {
        return Failure(StatusCode::CONFLICT, why.into()).into_response();
    }
    let ticket = match app.jobs.begin(Kind::Trash, None) {
        Ok(ticket) => ticket,
        Err(running) => return Failure(StatusCode::CONFLICT, running.into()).into_response(),
    };
    let shared = app.clone();
    tokio::spawn(async move {
        let round = empty_all(&shared, &ticket).await;
        round.end(ticket);
    });
    accepted()
}

/// Why nothing in the trash is removed now, if it is not: the server is look only, or a backup keeps it.
fn kept_from_emptying(app: &App) -> Option<String> {
    let look_only = app.look_only.is_on().then(|| Error::LookOnly.to_string());
    look_only.or_else(|| app.backup.purge_refusal())
}

fn parse_password(body: &[u8]) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["password"])?;
    match object.get("password") {
        Some(serde_json::Value::String(password)) => Ok(password.clone()),
        Some(_) => Err("\"password\" is not a string".into()),
        None => Err("\"password\" is missing".into()),
    }
}

/// What one round of emptying did, over every library.
#[derive(Default)]
struct Round {
    purged: u64,
    kept: u64,
    bytes: u64,
    /// Files that could not be removed, by library.
    leftovers: Vec<(String, Leftover)>,
    /// Why the libraries from one on were not emptied: a backup keeps them from it, or the server is look only.
    refused: Option<String>,
    /// What went wrong, by library.
    failed: Vec<String>,
}

impl Round {
    /// End the job with how the round went, in words, and the files that
    /// could not be removed as its findings.
    fn end(self, ticket: Ticket) {
        let mut said = Vec::new();
        if self.purged > 0 || self.kept > 0 {
            said.push(format!("{} purged ({} bytes), {} kept", self.purged, self.bytes, self.kept));
        }
        if !self.leftovers.is_empty() {
            said.push(format!("{} files could not be removed", self.leftovers.len()));
        }
        said.extend(self.failed.iter().cloned());
        if let Some(why) = &self.refused {
            said.push(format!("nothing more was emptied: {why}"));
        }
        if said.is_empty() {
            said.push("nothing has been in the trash long enough".into());
        }
        let findings = (!self.leftovers.is_empty()).then(|| {
            let shown = (self.leftovers.iter().take(MAX_FINDINGS)).map(|(library, leftover)| {
                serde_json::json!({
                    "library": library,
                    "locator": leftover.locator.to_string(),
                    "content_hash": leftover.content_hash.to_string(),
                })
            });
            serde_json::Value::from(shown.collect::<Vec<_>>())
        });
        let ok = self.refused.is_none() && self.failed.is_empty() && self.leftovers.is_empty();
        ticket.end_with(ok, said.join("; "), findings);
    }

    fn add(&mut self, slug: &str, report: EmptyReport) {
        self.purged += report.purged;
        self.kept += report.kept;
        self.bytes += report.bytes;
        (self.leftovers).extend(report.leftovers.into_iter().map(|l| (slug.to_owned(), l)));
    }
}

/// Empty the trash of every library of the list as it is now, holding the
/// desk with `ticket`: what has been in it [`App::trash_retention_s`] or
/// longer. Each library waits for a backup that takes its cut and pushes
/// (`purging`), and is not emptied while a backup keeps it from it (U6), or
/// once the server is look only.
async fn empty_all(app: &App, ticket: &Ticket) -> Round {
    let libraries = app.libraries.now();
    let total = libraries.len() as u64;
    let mut round = Round::default();
    // When the newest backup's copies were last looked for: it runs restic and reads the folder.
    let mut looked: Option<Instant> = None;
    for (n, lib) in libraries.iter().enumerate() {
        ticket.progress(n as u64, total);
        let slug = lib.slug.as_str();
        let _purging = app.backup.purging.lock().await;
        let mut kept = kept_from_emptying(app);
        if kept.is_none() && looked.is_none_or(|at| at.elapsed() > Duration::from_secs(60)) {
            looked = Some(Instant::now());
            kept = app.backup.copies_refusal().await;
        }
        if let Some(why) = kept {
            let line = format!("trash: nothing more was emptied: {why}");
            app.backup.log(&line, "trash: nothing more was emptied");
            round.refused = Some(why);
            break;
        }
        match empty_one(&app.writer, slug, app.trash_retention_s).await {
            Ok(Some(report)) => {
                eprintln!(
                    "trash {}: purged {}, kept {}, {} files could not be removed",
                    app.log_name(slug),
                    report.purged,
                    report.kept,
                    report.leftovers.len()
                );
                round.add(slug, report);
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("error: emptying the trash {}: {e}", app.log_name(slug));
                round.failed.push(format!("{slug}: {e}"));
                if app.writer.stopped() {
                    break;
                }
            }
        }
    }
    ticket.progress(total, total);
    round
}

/// Under `serve --empty-trash`: a round after `first_ms`, then every
/// `every_ms`, until the writer stops. A round takes the desk only when
/// something is due, and finding it taken (another job, a change) tries again
/// after `every_ms`, at most a minute. Kept from emptying by a backup, it
/// tries again after `every_ms`, at most an hour, so that the trash is
/// emptied soon after a complete backup; a round is run and recorded again
/// only when the reason has changed, so `last.trash` stays the first refusal.
pub(crate) fn empty_trash_every(app: Arc<App>, first_ms: u64, every_ms: u64) {
    let again_ms = every_ms.min(60_000);
    let refused_again_ms = every_ms.min(3_600_000);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(first_ms)).await;
        // Said once while the desk stays taken, not at every try.
        let mut waiting = false;
        // Why the last round emptied nothing more, while that holds.
        let mut refused: Option<String> = None;
        loop {
            let wait = match daily(&app, refused.as_deref()).await {
                Daily::Done => {
                    waiting = false;
                    refused = None;
                    every_ms
                }
                Daily::Refused(why) => {
                    waiting = false;
                    refused = Some(why);
                    refused_again_ms
                }
                Daily::Busy(running) => {
                    if !waiting {
                        let running = if app.names_nothing() {
                            "another job is running"
                        } else {
                            running.as_str()
                        };
                        eprintln!("trash: not emptied now, {running}: tried again until it has ended");
                    }
                    waiting = true;
                    again_ms
                }
                Daily::LookOnly => {
                    refused = None;
                    refused_again_ms
                }
                Daily::Stopped => return,
            };
            tokio::time::sleep(Duration::from_millis(wait.max(1))).await;
        }
    });
}

enum Daily {
    Done,
    /// A backup kept the round from emptying (the rest): why, in words.
    Refused(String),
    /// The desk is taken: what holds it, in words.
    Busy(String),
    /// Nothing is emptied for now, and nothing is said of it.
    LookOnly,
    Stopped,
}

/// One daily round; `refused`, why the last one emptied nothing more. While
/// that reason holds the round is not run again, so not recorded again.
async fn daily(app: &Arc<App>, refused: Option<&str>) -> Daily {
    if app.look_only.is_on() {
        return Daily::LookOnly;
    }
    match due(app).await {
        Ok(false) => return Daily::Done,
        Ok(true) => {}
        Err(_) => return Daily::Stopped,
    }
    let mut kept = app.backup.purge_refusal();
    if kept.is_none() && refused.is_some() {
        // It may have been a copy that is missing, which only a look at the backup folder tells.
        kept = app.backup.copies_refusal().await;
    }
    if let Some(why) = kept.filter(|why| Some(why.as_str()) == refused) {
        return Daily::Refused(why);
    }
    let ticket = match app.jobs.begin(Kind::Trash, None) {
        Ok(ticket) => ticket,
        Err(running) => return Daily::Busy(running),
    };
    let round = empty_all(app, &ticket).await;
    let refused = round.refused.clone();
    round.end(ticket);
    match refused {
        _ if app.writer.stopped() => Daily::Stopped,
        Some(why) => Daily::Refused(why),
        None => Daily::Done,
    }
}

/// Whether any library has something to empty: what has been in the trash
/// long enough, or files of an earlier emptying to try again. A library that
/// cannot be planned counts, so that its emptying says why. `Err`: the writer
/// has stopped.
async fn due(app: &App) -> Result<bool, Error> {
    let (w, retention_s) = (app.writer.clone(), app.trash_retention_s);
    let slugs: Vec<String> = app.libraries.now().iter().map(|l| l.slug.to_string()).collect();
    tokio::task::spawn_blocking(move || {
        w.run(move |inst| {
            // It only reads: a panic is this round's, and the round says it.
            let due = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                slugs.iter().any(|slug| {
                    trash::plan(inst, slug, retention_s).map_or(true, |p| !p.assets.is_empty() || !p.leftovers.is_empty())
                })
            }));
            Ok(due.unwrap_or(true))
        })
    })
    .await
    .map_err(|_| Error::Environment("the emptying was abandoned".into()))?
}

/// One library's emptying, in writer jobs of their own. `Ok(None)` when nothing was to do.
///
/// Nothing is written until [`trash::begin`] has succeeded (a record that
/// cannot be written is a refusal), so whatever ends it is this emptying's,
/// never the writer's. A step or the end that fails half-way stops the
/// writer, as any write that fails half-way does.
async fn empty_one(writer: &Writer, slug: &str, retention_s: u64) -> Result<Option<EmptyReport>, String> {
    let blocking = |e: tokio::task::JoinError| e.to_string();
    let (w, slug) = (writer.clone(), slug.to_owned());
    let begun = tokio::task::spawn_blocking(move || {
        w.run(move |inst| {
            let begun = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                trash::begin(inst, &slug, retention_s, "trash")
            }));
            Ok(begun.unwrap_or_else(|_| Err(Error::Environment("the emptying could not begin".into()))))
        })
    })
    .await
    .map_err(blocking)?
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let Some(mut run) = begun else {
        return Ok(None);
    };
    loop {
        let w = writer.clone();
        let (back, more) = tokio::task::spawn_blocking(move || {
            w.run(move |inst| {
                let more = run.step(inst)?;
                Ok((run, more))
            })
        })
        .await
        .map_err(blocking)?
        .map_err(|e| e.to_string())?;
        run = back;
        if !more {
            break;
        }
    }
    let w = writer.clone();
    let report = tokio::task::spawn_blocking(move || w.run(move |inst| run.finish(inst)))
        .await
        .map_err(blocking)?
        .map_err(|e| e.to_string())?;
    Ok(Some(report))
}
