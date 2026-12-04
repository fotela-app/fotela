//! Maintenance an administrator starts from the page (OpenSpec
//! `admin-console`, D7 and U2): verifying the libraries, as a job of the
//! server's one desk ([`Jobs`](crate::console::Jobs)).
//!
//! A verify is `fotela verify`'s [`VerifyRun`](fotela_core::VerifyRun): its
//! steps and its end are writer jobs, and the reading of originals runs
//! beside them, so writes are answered meanwhile. It only reads: every
//! writer job of it answers `Ok`, whatever went wrong, so that nothing it
//! meets stops the writer.

use crate::console::{Kind, MAX_FINDINGS, Ticket};
use crate::login::bad_request;
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::{Error, Instance, VerifyOptions, VerifyReport, Writer};
use std::sync::Arc;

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
