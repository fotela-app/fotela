//! Whether similar photos are looked for, how fast, and whether in external libraries.
//!
//! The choice is the key `similar` of search's `settings.json`, which search keeps in memory and
//! writes whole, so it is read and changed only through search's settings.

use crate::search::{Speed, save_for};
use crate::serve::{App, Failure, only_keys};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// What an administrator chose. The default is off, at Low, without external libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SimilarSettings {
    pub(crate) on: bool,
    pub(crate) speed: Speed,
    /// External libraries are included.
    pub(crate) external: bool,
}

impl SimilarSettings {
    /// The choice in `value`; none when this build cannot read all of it.
    pub(crate) fn read(value: &Value) -> Option<SimilarSettings> {
        Some(SimilarSettings {
            on: value.get("on")?.as_bool()?,
            speed: Speed::named(value.get("speed")?.as_str()?)?,
            external: value.get("external")?.as_bool()?,
        })
    }

    /// Writes the choice into the settings `object`, keeping the keys inside `similar` that this
    /// build does not know.
    pub(crate) fn write(&self, object: &mut Map<String, Value>) {
        let mut similar = object.get("similar").and_then(Value::as_object).cloned().unwrap_or_default();
        similar.insert("on".into(), self.on.into());
        similar.insert("speed".into(), self.speed.name().into());
        similar.insert("external".into(), self.external.into());
        object.insert("similar".into(), similar.into());
    }
}

/// The choice as it is now; none while nobody has answered, which means off.
pub(crate) fn similar_settings(app: &App) -> Option<SimilarSettings> {
    app.search.settings().similar
}

/// What the administrator's routes answer with.
fn answer(app: &App) -> Value {
    let chosen = similar_settings(app);
    let shown = chosen.unwrap_or_default();
    let libraries = app.libraries.now();
    let each: Vec<Value> = libraries
        .iter()
        .map(|l| {
            json!({
                "slug": l.slug.as_str(),
                "name": l.name,
                "external": l.external_root.is_some(),
                "state": super::state::state_json(app, &l.library_id),
            })
        })
        .collect();
    json!({
        "asked": chosen.is_some(),
        "on": shown.on,
        "speed": shown.speed.name(),
        "external": shown.external,
        "has_external": libraries.iter().any(|l| l.external_root.is_some()),
        "libraries": each,
    })
}

/// `GET /api/admin/similar`.
pub(crate) async fn show(State(app): State<Arc<App>>) -> Result<Response, Failure> {
    let body = tokio::task::spawn_blocking(move || answer(&app))
        .await
        .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// What a request changes: at least one of the three.
#[derive(Debug, Clone, Copy)]
struct Change {
    on: Option<bool>,
    speed: Option<Speed>,
    external: Option<bool>,
}

impl Change {
    fn parse(body: &[u8]) -> Result<Change, String> {
        let shape = "the body is an object with \"on\", \"speed\" or \"external\"";
        let Ok(Value::Object(object)) = serde_json::from_slice(body) else {
            return Err(shape.into());
        };
        only_keys(&object, &["on", "speed", "external"])?;
        if object.is_empty() {
            return Err(shape.into());
        }
        let flag = |key: &str| {
            object
                .get(key)
                .map(|v| v.as_bool().ok_or_else(|| format!("\"{key}\" is not true or false")))
                .transpose()
        };
        let speed = object
            .get("speed")
            .map(|v| {
                let speed = v.as_str().and_then(Speed::named);
                speed.ok_or("\"speed\" is not paused, low, normal or full")
            })
            .transpose()?;
        Ok(Change {
            on: flag("on")?,
            speed,
            external: flag("external")?,
        })
    }

    /// The choice after this change; what was never chosen is the default.
    fn of(self, before: Option<SimilarSettings>) -> SimilarSettings {
        let before = before.unwrap_or_default();
        SimilarSettings {
            on: self.on.unwrap_or(before.on),
            speed: self.speed.unwrap_or(before.speed),
            external: self.external.unwrap_or(before.external),
        }
    }
}

/// `POST /api/admin/similar` `{"on"?, "speed"?, "external"?}`.
pub(crate) async fn change(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let change = Change::parse(&body).map_err(|why| Failure(StatusCode::BAD_REQUEST, why.into()))?;
    save_for(&app, move |s| s.similar = Some(change.of(s.similar))).await?;
    app.similar.changed();
    show(State(app)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_this_build_cannot_read_is_none() {
        for unread in [
            json!("low"),
            json!({ "on": true, "speed": "warp", "external": false }),
            json!({ "on": "yes", "speed": "low", "external": false }),
            json!({ "on": true, "speed": "low" }),
        ] {
            assert_eq!(SimilarSettings::read(&unread), None, "{unread}");
        }
    }

    #[test]
    fn a_choice_is_written_with_the_keys_of_a_later_build_kept() {
        let mut object = Map::from_iter([("similar".to_owned(), json!({ "speed": "warp", "later": 7 }))]);
        let chosen = Change::parse(br#"{"on": true}"#).unwrap().of(None);
        chosen.write(&mut object);
        assert_eq!(
            object["similar"],
            json!({ "on": true, "speed": "low", "external": false, "later": 7 })
        );
        assert_eq!(SimilarSettings::read(&object["similar"]), Some(chosen));
    }
}
