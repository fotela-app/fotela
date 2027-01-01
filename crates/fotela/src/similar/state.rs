//! How far the work is in a library, and what it waits for.

use super::settings::{SimilarSettings, similar_settings};
use super::{Count, Limited, Published, Waiting};
use crate::search::Speed;
use crate::serve::{App, Failure};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::similar::{Group, Kind, SimilarPhoto};
use fotela_protocol::LibraryId;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// A library's state, as its own route and the administrator's answer with it. Reads the index.
pub(crate) fn state_json(app: &App, lib: &LibraryId) -> Value {
    let libraries = app.libraries.now();
    let external = libraries.iter().any(|l| l.library_id == *lib && l.external_root.is_some());
    let published = app.similar.published(lib);
    described(similar_settings(app), published.as_deref(), external, kept_count(app, lib))
}

/// The groups that were kept whole, as the kept list counts them.
fn kept_count(app: &App, lib: &LibraryId) -> u64 {
    match app.viewer.reader().and_then(|reader| reader.kept_groups(lib)) {
        Ok(groups) => groups.len() as u64,
        // How far the work is can be told all the same.
        Err(e) => {
            app.log(
                &format!("similar: the kept groups cannot be counted: {e}"),
                "similar: the kept groups cannot be counted",
            );
            0
        }
    }
}

/// The answer for a library. `external`: it is an external library.
fn described(settings: Option<SimilarSettings>, published: Option<&Published>, external: bool, kept: u64) -> Value {
    let mut body = Map::new();
    body.insert("kept".into(), kept.into());
    if let Some(settings) = settings {
        body.insert("speed".into(), settings.speed.name().into());
    }
    let left_out = |s: &SimilarSettings| external && !s.external;
    let Some(settings) = settings.filter(|s| s.on && !left_out(s)) else {
        // What is still published is from before the change, and is not told.
        body.insert("state".into(), "off".into());
        if settings.is_some_and(|s| s.on && left_out(&s)) {
            body.insert("external_left_out".into(), true.into());
        }
        return body.into();
    };
    let Some(p) = published else {
        body.insert("state".into(), "looking".into());
        return body.into();
    };

    let state = match (p.left, p.waiting) {
        (false, _) => "done",
        (true, _) if settings.speed == Speed::Paused => "paused",
        (true, Some(_)) => "waiting",
        (true, None) => "looking",
    };
    body.insert("state".into(), state.into());

    let (step, Count { done, total }) = match p.fingerprints.done < p.fingerprints.total {
        true => ("fingerprints", p.fingerprints),
        false => ("comparing", p.compared),
    };
    let progress = json!({ "done": done, "total": total, "passed_over": p.passed_over });
    body.insert("progress".into(), progress);
    if state == "looking" {
        body.insert("step".into(), step.into());
        if let Some(per_photo) = p.per_photo {
            let photos = total.saturating_sub(done) + p.ahead;
            let seconds = (per_photo.as_secs_f64() * photos as f64).ceil() as u64;
            body.insert("seconds_left".into(), seconds.into());
        }
    }

    if p.without_vector > 0 {
        body.insert("without_vector".into(), p.without_vector.into());
    }
    if let Some(waiting) = p.waiting.filter(|_| state == "waiting") {
        body.insert("waiting".into(), waiting_json(waiting));
    }
    if let Some(limited) = p.limited.and_then(|why| limited_json(why, p.without_vector)) {
        body.insert("limited".into(), limited);
    }
    body.insert("found".into(), found(&p.photos, &p.groups, external));
    if let Some(at) = p.last_looked {
        body.insert("last_looked".into(), at.to_string().into());
    }
    body.into()
}

fn waiting_json(waiting: Waiting) -> Value {
    let reason = match waiting {
        Waiting::SearchIndexing(photos) => return json!({ "reason": "search_indexing", "photos": photos }),
        Waiting::Faces => "faces",
        Waiting::Backup => "backup",
        Waiting::LookOnly => "look_only",
        Waiting::DiskFull => "disk_full",
    };
    json!({ "reason": reason })
}

/// Why only plain copies are looked for; nothing when that is so of no photo.
fn limited_json(why: Limited, without_vector: u64) -> Option<Value> {
    let reason = match why {
        Limited::SearchOff => "search_off",
        Limited::SearchPaused => "search_paused",
        Limited::SearchWaiting => "search_waiting",
        Limited::SearchPassedOver => "search_passed_over",
        // Said of the model, so of every photo.
        Limited::ModelUnmeasured => return Some(json!({ "reason": "model_unmeasured" })),
    };
    (without_vector > 0).then(|| json!({ "reason": reason, "photos": without_vector }))
}

/// The groups that wait for a person, and what goes when each recommendation is taken.
fn found(photos: &[SimilarPhoto], groups: &[Group], external: bool) -> Value {
    let (mut copies, mut shots, mut raw_pairs, mut bytes) = (0u64, 0u64, 0u64, 0u64);
    for group in groups {
        raw_pairs += group.cluster.raw_pairs.len() as u64;
        if group.cluster.kind == Kind::Shots {
            shots += 1;
            continue;
        }
        copies += 1;
        // The files of an external library stay where they are.
        if external {
            continue;
        }
        let kept = group.choices.recommended;
        let goes = |other: usize| {
            let matches = &group.cluster.matches;
            matches
                .iter()
                .any(|m| (m.a, m.b) == (kept, other) || (m.a, m.b) == (other, kept))
        };
        bytes += group
            .cluster
            .photos
            .iter()
            .filter(|&&i| goes(i))
            .map(|&i| photos[i].bytes)
            .sum::<u64>();
    }
    json!({ "copies": copies, "shots": shots, "raw_pairs": raw_pairs, "bytes": bytes })
}

/// `GET /api/v1/libraries/{slug}/similar/state`.
pub(crate) async fn state(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let lib = app
        .auth
        .library(&slug)
        .map(|l| l.library_id)
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such library".into()))?;
    let body = tokio::task::spawn_blocking(move || state_json(&app, &lib))
        .await
        .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    use fotela_core::similar::{Choices, Cluster, How, Match, Reason};
    use fotela_media::similar::lineup::Whole;
    use fotela_protocol::{ContentHash, Timestamp};
    use std::time::Duration;

    fn on(speed: Speed) -> Option<SimilarSettings> {
        Some(SimilarSettings {
            on: true,
            speed,
            external: false,
        })
    }

    fn count(done: u64, total: u64) -> Count {
        Count { done, total }
    }

    /// Half of the fingerprints are made.
    fn going() -> Published {
        Published {
            fingerprints: count(40, 100),
            compared: count(0, 100),
            left: true,
            ..Published::default()
        }
    }

    /// Nothing is left to do.
    fn finished() -> Published {
        Published {
            fingerprints: count(100, 100),
            compared: count(100, 100),
            ..Published::default()
        }
    }

    fn told(published: &Published) -> Value {
        described(on(Speed::Full), Some(published), false, 0)
    }

    #[test]
    fn it_is_off_until_somebody_turns_it_on() {
        let never = described(None, None, false, 2);
        assert_eq!(never, json!({ "state": "off", "kept": 2 }));
        let turned_off = Some(SimilarSettings::default());
        // What the thread published before the change is not told.
        let off = described(turned_off, Some(&going()), false, 0);
        assert_eq!(off, json!({ "state": "off", "kept": 0, "speed": "low" }));
    }

    #[test]
    fn an_external_library_left_out_is_off_and_said_to_be_left_out() {
        let off = described(on(Speed::Low), Some(&going()), true, 0);
        let expected = json!({ "state": "off", "kept": 0, "speed": "low", "external_left_out": true });
        assert_eq!(off, expected);
        let included = on(Speed::Low).map(|s| SimilarSettings { external: true, ..s });
        assert_eq!(described(included, None, true, 0)["state"], "looking");
    }

    #[test]
    fn it_is_paused_while_something_is_left_at_that_speed() {
        let paused = described(on(Speed::Paused), Some(&going()), false, 0);
        assert_eq!(paused["state"], "paused");
        assert_eq!(paused["progress"], json!({ "done": 40, "total": 100, "passed_over": 0 }));
        assert!(paused.get("step").is_none() && paused.get("seconds_left").is_none());
        assert_eq!(described(on(Speed::Paused), Some(&finished()), false, 0)["state"], "done");
    }

    #[test]
    fn it_is_waiting_while_something_keeps_what_is_left_from_being_done() {
        let waiting = Published {
            waiting: Some(Waiting::Faces),
            per_photo: Some(Duration::from_secs(1)),
            ..going()
        };
        let told_of = told(&waiting);
        assert_eq!(told_of["state"], "waiting");
        assert!(told_of.get("step").is_none() && told_of.get("seconds_left").is_none());
        let nothing_left = Published {
            waiting: Some(Waiting::Faces),
            ..finished()
        };
        assert!(told(&nothing_left).get("waiting").is_none());
        assert_eq!(told(&nothing_left)["state"], "done");
    }

    #[test]
    fn it_is_looking_while_something_is_left_and_says_which_step() {
        assert_eq!(
            described(on(Speed::Low), None, false, 0),
            json!({ "state": "looking", "kept": 0, "speed": "low" })
        );
        let first = told(&going());
        assert_eq!((&first["state"], &first["step"]), (&json!("looking"), &json!("fingerprints")));
        assert_eq!(first["progress"]["done"], 40);
        let second = told(&Published {
            fingerprints: count(100, 100),
            compared: count(7, 100),
            left: true,
            ..Published::default()
        });
        assert_eq!(second["step"], "comparing");
        assert_eq!(second["progress"]["done"], 7);
        // Both steps are done and the groups are still to be made again.
        let grouping = told(&Published {
            left: true,
            ..finished()
        });
        assert_eq!(
            (&grouping["state"], &grouping["step"]),
            (&json!("looking"), &json!("comparing"))
        );
    }

    #[test]
    fn it_is_done_when_nothing_is_left() {
        let done = told(&Published {
            last_looked: Some(Timestamp::from_unix_seconds(1_800_000_000)),
            ..finished()
        });
        assert_eq!(
            done,
            json!({
                "state": "done",
                "kept": 0,
                "speed": "full",
                "progress": { "done": 100, "total": 100, "passed_over": 0 },
                "found": { "copies": 0, "shots": 0, "raw_pairs": 0, "bytes": 0 },
                "last_looked": Timestamp::from_unix_seconds(1_800_000_000).to_string(),
            })
        );
    }

    fn waits_for(waiting: Waiting) -> Value {
        let told_of = told(&Published {
            waiting: Some(waiting),
            ..going()
        });
        assert_eq!(told_of["state"], "waiting");
        told_of["waiting"].clone()
    }

    #[test]
    fn it_says_how_many_photos_search_is_still_to_index() {
        assert_eq!(
            waits_for(Waiting::SearchIndexing(4200)),
            json!({ "reason": "search_indexing", "photos": 4200 })
        );
    }

    #[test]
    fn it_says_that_it_waits_for_faces() {
        assert_eq!(waits_for(Waiting::Faces), json!({ "reason": "faces" }));
    }

    #[test]
    fn it_says_that_it_waits_for_a_backup() {
        assert_eq!(waits_for(Waiting::Backup), json!({ "reason": "backup" }));
    }

    #[test]
    fn it_says_that_nothing_is_looked_at_while_look_only() {
        assert_eq!(waits_for(Waiting::LookOnly), json!({ "reason": "look_only" }));
    }

    #[test]
    fn it_says_that_the_disk_is_too_full() {
        assert_eq!(waits_for(Waiting::DiskFull), json!({ "reason": "disk_full" }));
    }

    fn limited_by(why: Limited, without_vector: u64) -> Value {
        let told_of = told(&Published {
            limited: Some(why),
            without_vector,
            ..finished()
        });
        told_of.get("limited").cloned().unwrap_or_default()
    }

    /// The reason is said with its photos, and not at all when there are none.
    #[track_caller]
    fn said_of_photos(why: Limited, reason: &str) {
        assert_eq!(limited_by(why, 12), json!({ "reason": reason, "photos": 12 }));
        assert_eq!(limited_by(why, 0), Value::Null);
    }

    #[test]
    fn the_state_says_when_only_plain_copies_are_found() {
        let told_of = told(&Published {
            limited: Some(Limited::SearchOff),
            without_vector: 4200,
            ..finished()
        });
        assert_eq!(told_of["without_vector"], 4200);
        assert_eq!(told_of["limited"]["reason"], "search_off");
        assert!(told(&finished()).get("without_vector").is_none());
    }

    #[test]
    fn search_that_is_off_is_said_to_limit_what_is_found() {
        said_of_photos(Limited::SearchOff, "search_off");
    }

    #[test]
    fn search_that_is_paused_is_said_to_limit_what_is_found() {
        said_of_photos(Limited::SearchPaused, "search_paused");
    }

    #[test]
    fn search_that_cannot_be_reached_is_said_to_limit_what_is_found() {
        said_of_photos(Limited::SearchWaiting, "search_waiting");
    }

    #[test]
    fn photos_search_passed_over_are_said_to_limit_what_is_found() {
        said_of_photos(Limited::SearchPassedOver, "search_passed_over");
    }

    #[test]
    fn a_model_that_was_never_measured_is_said_even_when_every_photo_has_a_vector() {
        let expected = json!({ "reason": "model_unmeasured" });
        assert_eq!(limited_by(Limited::ModelUnmeasured, 0), expected);
        assert_eq!(limited_by(Limited::ModelUnmeasured, 12), expected);
    }

    #[test]
    fn the_time_left_is_left_out_until_it_can_be_told() {
        assert!(told(&going()).get("seconds_left").is_none());
        let timed = Published {
            per_photo: Some(Duration::from_millis(25)),
            ..going()
        };
        // 60 photos at 25 ms are 1.5 s.
        assert_eq!(told(&timed)["seconds_left"], 2);
    }

    #[test]
    fn a_change_of_speed_changes_the_time_left() {
        let at = |millis| {
            told(&Published {
                per_photo: Some(Duration::from_millis(millis)),
                ..going()
            })["seconds_left"]
                .clone()
        };
        assert_eq!((at(500), at(2000)), (json!(30), json!(120)));
    }

    #[test]
    fn the_libraries_before_it_count_in_the_time_left() {
        let told_of = told(&Published {
            per_photo: Some(Duration::from_secs(1)),
            ahead: 1000,
            ..going()
        });
        assert_eq!(told_of["seconds_left"], 1060);
    }

    #[test]
    fn photos_that_cannot_be_read_do_not_keep_it_from_being_done() {
        let told_of = told(&Published {
            passed_over: 3,
            ..finished()
        });
        assert_eq!(told_of["state"], "done");
        assert_eq!(told_of["progress"]["passed_over"], 3);
    }

    #[test]
    fn photos_without_a_vector_on_its_way_do_not_keep_it_from_being_done() {
        let told_of = told(&Published {
            without_vector: 9,
            limited: Some(Limited::SearchPaused),
            ..finished()
        });
        assert_eq!(told_of["state"], "done");
        assert_eq!(told_of["without_vector"], 9);
    }

    fn photo(bytes: u64) -> SimilarPhoto {
        SimilarPhoto {
            asset_id: String::new(),
            content_hash: ContentHash::parse(&blake3::hash(&bytes.to_le_bytes()).to_hex()).unwrap(),
            orientation: None,
            mime: "image/jpeg".into(),
            bytes,
            size: None,
            taken: None,
            camera: None,
            name: None,
            has_position: false,
            has_video: false,
            imported_at: String::new(),
        }
    }

    /// A group of `photos` that recommends `recommended`, matching as `matches` says.
    fn group(kind: Kind, photos: &[usize], recommended: usize, matches: &[(usize, usize)]) -> Group {
        let matches = matches.iter().map(|&(a, b)| Match {
            a,
            b,
            how: How::Fingerprint,
            whole: Whole::Neither,
        });
        Group {
            id: String::new(),
            cluster: Cluster {
                kind,
                photos: photos.to_vec(),
                matches: matches.collect(),
                raw_pairs: Vec::new(),
            },
            choices: Choices {
                recommended,
                largest: recommended,
                smallest: recommended,
                best: recommended,
                reason: Reason::MostDetail,
            },
            uncertain: Vec::new(),
            kept_with: Vec::new(),
            decided: 0,
        }
    }

    #[test]
    fn the_space_to_be_freed_is_that_of_the_copies_that_match_the_recommended_one_directly() {
        // 2 hangs on the first group through 1, and stays.
        let mut copies = group(Kind::Copies, &[0, 1, 2], 0, &[(0, 1), (1, 2)]);
        copies.cluster.raw_pairs = vec![(1, 0)];
        let other = group(Kind::Copies, &[3, 4], 4, &[(3, 4)]);
        let shots = group(Kind::Shots, &[5, 6], 5, &[]);
        let published = Published {
            photos: Arc::new([1, 10, 100, 1000, 10_000, 5, 7].into_iter().map(photo).collect()),
            groups: Arc::new(vec![copies, other, shots]),
            ..finished()
        };
        assert_eq!(
            told(&published)["found"],
            json!({ "copies": 2, "shots": 1, "raw_pairs": 1, "bytes": 1010 })
        );
        let included = on(Speed::Full).map(|s| SimilarSettings { external: true, ..s });
        let external = described(included, Some(&published), true, 0);
        assert_eq!(external["found"]["bytes"], 0);
    }
}
