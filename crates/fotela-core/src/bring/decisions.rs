//! What to record on the photos of a library, given what a source says about them: only what
//! fotela lacks, and never a second time what this source recorded before. Nothing here writes.

use crate::Result;
use crate::takeout::{TIME_ZONE_UNKNOWN, parse_wall, utc_month, utc_wall};
use fotela_protocol::journal::field::{CAPTURED, DESCRIPTION, GPS, RATING};
use fotela_protocol::{LibraryId, Op};
use fotela_sources::{AlbumRef, Given, When};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The longest tag the journal takes, in bytes.
const MAX_TAG: usize = 256;

/// The actor a source's operations are recorded under. `takeout` keeps the name `fotela takeout` has.
pub(crate) fn actor(id: &str) -> String {
    if id == "takeout" {
        id.to_owned()
    } else {
        format!("migrate:{id}")
    }
}

/// The id of a source's album in a library: the same for the same three, and a valid id.
pub(crate) fn album_id(source: &str, lib: &LibraryId, key: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    // Each with its length first, so that no two threes run together.
    for part in [source, lib.as_str(), key] {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    format!("m-{}", &hasher.finalize().to_hex()[..32])
}

/// What several places of a source say about one photo, put together.
pub(crate) fn together(all: Vec<Given>) -> Given {
    let mut out = Given::default();
    for given in all {
        out.taken = out.taken.or(given.taken);
        out.description = out.description.or(given.description.filter(|d| !d.trim().is_empty()));
        out.place = out.place.or(given.place);
        out.favorite |= given.favorite;
        out.rating = out.rating.or(given.rating);
        for tag in given.tags {
            if !out.tags.contains(&tag) {
                out.tags.push(tag);
            }
        }
        for name in given.names {
            if !out.names.contains(&name) {
                out.names.push(name);
            }
        }
        for album in given.albums {
            if !out.albums.iter().any(|a| a.key == album.key) {
                out.albums.push(album);
            }
        }
    }
    out
}

/// How many of one kind of value were recorded, and why the others were not.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Counts {
    /// Recorded, or would be.
    pub recorded: u64,
    /// fotela has a value, or the photo is in the album already.
    pub already_had: u64,
    /// An earlier run recorded it, and a person has since undone it.
    pub before: u64,
    /// No value fotela can take: an empty or too long tag, a rating of 9.
    pub refused: u64,
}

/// The counts of every kind of value.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Decided {
    pub captured: Counts,
    pub description: Counts,
    pub place: Counts,
    pub favorite: Counts,
    pub rating: Counts,
    pub tags: Counts,
    pub names: Counts,
    pub in_albums: Counts,
}

/// What to record on the photos of one part of a run, and in what order.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub ops: Vec<Op>,
    /// Albums this plan creates: id and title.
    pub new_albums: Vec<(String, String)>,
    /// Albums an earlier run made and a person deleted: they stay deleted.
    pub deleted_albums: BTreeSet<String>,
    /// For the time zone hints: (difference in minutes, month) of every usable sample.
    pub samples: Vec<(i32, i64)>,
    /// Photos given a moment in UTC, by month.
    pub tagged: BTreeMap<i64, u64>,
}

/// A value fotela cannot take.
struct Refused;

/// A capture time fotela can take.
struct Time {
    value: Value,
    /// The tags that go with it.
    tags: Vec<String>,
    /// The month, for a moment in UTC.
    month: Option<i64>,
}

/// What a source gives for one photo, as far as that can be said without looking at the photo.
struct Offered {
    captured: Option<std::result::Result<Time, Refused>>,
    description: Option<std::result::Result<Value, Refused>>,
    place: Option<std::result::Result<Value, Refused>>,
    favorite: Option<std::result::Result<(), Refused>>,
    rating: Option<std::result::Result<Value, Refused>>,
    /// The tag as it is recorded; one spelling of each, also across `tags` and `names`.
    tags: Vec<std::result::Result<String, Refused>>,
    names: Vec<std::result::Result<String, Refused>>,
    /// With the title trimmed; each key once.
    albums: Vec<std::result::Result<AlbumRef, Refused>>,
}

fn field_value(name: &str, value: Value) -> std::result::Result<Value, Refused> {
    match fotela_index::parse_field_value(name, &value) {
        Some(_) => Ok(value),
        None => Err(Refused),
    }
}

/// `tag` trimmed, if the journal takes it.
fn valid_tag(tag: &str) -> Option<&str> {
    let tag = tag.trim();
    (!tag.is_empty() && tag.len() <= MAX_TAG).then_some(tag)
}

fn time(when: When, doubt: Option<&str>) -> std::result::Result<Time, Refused> {
    let (value, mut tags, month) = match when {
        When::Local(local) => (json!({ "local": local }), Vec::new(), None),
        When::Moment(seconds) => {
            let (Some(wall), Some(month)) = (utc_wall(seconds), utc_month(seconds)) else {
                return Err(Refused);
            };
            let value = json!({ "local": wall, "offset_min": 0 });
            (value, vec![TIME_ZONE_UNKNOWN.to_owned()], Some(month))
        }
    };
    tags.extend(doubt.and_then(valid_tag).map(str::to_owned));
    Ok(Time {
        value: field_value(CAPTURED, value)?,
        tags,
        month,
    })
}

fn offered(given: &Given) -> Offered {
    let mut seen = BTreeSet::new();
    let mut tags_of = |all: &[String], prefix: &str| {
        let mut out = Vec::new();
        for text in all {
            let text = text.trim();
            let tag = format!("{prefix}{text}");
            if text.is_empty() || valid_tag(&tag).is_none() {
                out.push(Err(Refused));
            } else if seen.insert(tag.to_lowercase()) {
                out.push(Ok(tag));
            }
        }
        out
    };
    let tags = tags_of(&given.tags, "");
    let names = tags_of(&given.names, "people/");

    let mut keys = BTreeSet::new();
    let mut albums = Vec::new();
    for album in &given.albums {
        let title = album.title.trim();
        if title.is_empty() {
            albums.push(Err(Refused));
        } else if keys.insert(album.key.as_str()) {
            albums.push(Ok(AlbumRef {
                key: album.key.clone(),
                title: title.to_owned(),
            }));
        }
    }

    Offered {
        captured: given.taken.as_ref().map(|t| time(t.when, t.doubt.as_deref())),
        description: given
            .description
            .as_ref()
            .filter(|d| !d.trim().is_empty())
            .map(|d| field_value(DESCRIPTION, Value::String(d.clone()))),
        place: given.place.map(|p| field_value(GPS, json!({ "lat": p.lat, "lon": p.lon }))),
        favorite: given.favorite.then_some(Ok(())),
        rating: given.rating.map(|r| field_value(RATING, Value::from(r))),
        tags,
        names,
        albums,
    }
}

/// Count one value, and hand it back when it is to be recorded. `has`: fotela has it.
/// `brought`: this source recorded it before.
fn decide<T>(offered: Option<std::result::Result<T, Refused>>, has: bool, brought: bool, counts: &mut Counts) -> Option<T> {
    let offered = offered?;
    if has {
        counts.already_had += 1;
    } else if brought {
        counts.before += 1;
    } else if let Ok(value) = offered {
        counts.recorded += 1;
        return Some(value);
    } else {
        counts.refused += 1;
    }
    None
}

/// Assets collected under one tag or album, in the order first met.
struct Grouped<T> {
    at: BTreeMap<String, usize>,
    list: Vec<(T, Vec<String>)>,
}

impl<T> Grouped<T> {
    fn new() -> Self {
        Self {
            at: BTreeMap::new(),
            list: Vec::new(),
        }
    }

    fn add(&mut self, key: String, first: impl FnOnce() -> T, asset: &str) {
        let at = *self.at.entry(key).or_insert_with(|| {
            self.list.push((first(), Vec::new()));
            self.list.len() - 1
        });
        let assets = &mut self.list[at].1;
        // The assets come one after another, so a repeat is the last one.
        if assets.last().is_none_or(|last| last != asset) {
            assets.push(asset.to_owned());
        }
    }
}

/// `wanted`: assets of `lib` that are not in the trash, each once, with what the source says of it.
pub(crate) fn plan(
    conn: &Connection,
    lib: &LibraryId,
    source: &str,
    wanted: &[(String, Given)],
    decided: &mut Decided,
) -> Result<Plan> {
    let actor = actor(source);
    let mut out = Plan::default();
    let mut tags: Grouped<String> = Grouped::new();
    let mut fields: Vec<Op> = Vec::new();
    let mut favorites: Vec<String> = Vec::new();
    // Id, and the title when this plan creates the album.
    let mut albums: Grouped<(String, Option<String>)> = Grouped::new();

    for (asset, given) in wanted {
        let Some(values) = fotela_index::asset_values(conn, asset)? else {
            continue;
        };
        let brought = fotela_index::brought_on(conn, asset, &actor)?;
        let offered = offered(given);
        let mut set = |name: &str, value: Value| {
            fields.push(Op::FieldSet {
                asset: asset.clone(),
                name: name.to_owned(),
                value,
            });
        };

        // Month samples, whether or not the time is recorded.
        if let Some(When::Moment(t)) = given.taken.as_ref().map(|taken| taken.when)
            && let Some(exif) = &values.exif_captured_local
            && let (Some(local), Some(month)) = (parse_wall(exif), utc_month(t))
        {
            let diff = local - t;
            if diff % 900 == 0 && (diff / 60).abs() <= 14 * 60 {
                out.samples.push(((diff / 60) as i32, month));
            }
        }

        if let Some(time) = decide(
            offered.captured,
            values.captured_local.is_some(),
            brought.fields.contains(CAPTURED),
            &mut decided.captured,
        ) {
            // Also when brought before: a run may have been cut off between the tags and the time.
            for tag in time.tags {
                let fold = tag.to_lowercase();
                if !values.tags.contains(&fold) {
                    tags.add(fold, || tag, asset);
                }
            }
            if let Some(month) = time.month {
                *out.tagged.entry(month).or_default() += 1;
            }
            set(CAPTURED, time.value);
        }
        if let Some(value) = decide(
            offered.description,
            values.description.is_some(),
            brought.fields.contains(DESCRIPTION),
            &mut decided.description,
        ) {
            set(DESCRIPTION, value);
        }
        if let Some(value) = decide(
            offered.place,
            values.has_place,
            brought.fields.contains(GPS),
            &mut decided.place,
        ) {
            set(GPS, value);
        }
        if let Some(value) = decide(
            offered.rating,
            values.rating.is_some(),
            brought.fields.contains(RATING),
            &mut decided.rating,
        ) {
            set(RATING, value);
        }
        if decide(offered.favorite, values.favorite, brought.favorite, &mut decided.favorite).is_some() {
            favorites.push(asset.clone());
        }

        for (all, counts) in [(offered.tags, &mut decided.tags), (offered.names, &mut decided.names)] {
            for tag in all {
                let Ok(tag) = tag else {
                    counts.refused += 1;
                    continue;
                };
                let fold = tag.to_lowercase();
                let has = values.tags.contains(&fold);
                let before = brought.tags.contains(&fold);
                if let Some(tag) = decide(Some(Ok(tag)), has, before, counts) {
                    tags.add(fold, || tag, asset);
                }
            }
        }

        for album in offered.albums {
            let counts = &mut decided.in_albums;
            let Ok(album) = album else {
                counts.refused += 1;
                continue;
            };
            let id = album_id(source, lib, &album.key);
            let there = fotela_index::has_album(conn, lib, &id)?;
            if !there && fotela_index::brought_album(conn, lib, &actor, &id)? {
                counts.before += 1;
                out.deleted_albums.insert(id);
                continue;
            }
            let has = fotela_index::in_album(conn, &id, asset)?;
            let before = brought.albums.contains(&id);
            if decide(Some(Ok(())), has, before, counts).is_some() {
                let title = (!there).then_some(album.title);
                albums.add(id.clone(), || (id, title), asset);
            }
        }
    }

    // In this order a group cut off anywhere leaves nothing half said.
    out.ops
        .extend(tags.list.into_iter().map(|(tag, assets)| Op::TagAdd { assets, tag }));
    out.ops.append(&mut fields);
    if !favorites.is_empty() {
        out.ops.push(Op::FavoriteSet {
            assets: favorites,
            value: true,
        });
    }
    let mut existing: Vec<Op> = Vec::new();
    for ((album_id, title), assets) in albums.list {
        match title {
            Some(title) => {
                out.new_albums.push((album_id.clone(), title.clone()));
                out.ops.push(Op::AlbumCreate {
                    album_id: album_id.clone(),
                    title,
                });
                out.ops.push(Op::AlbumAdd { album_id, assets });
            }
            None => existing.push(Op::AlbumAdd { album_id, assets }),
        }
    }
    out.ops.append(&mut existing);
    Ok(out)
}

/// For a check: what would be recorded on photos the library does not have yet. Only the counts and
/// the albums, for there is no asset to name. What is inside the files is not known: a time or a
/// place counts as recorded that the file turns out to have.
pub(crate) fn plan_new(
    conn: &Connection,
    lib: &LibraryId,
    source: &str,
    photos: Vec<Given>,
    decided: &mut Decided,
) -> Result<Plan> {
    let actor = actor(source);
    let mut out = Plan::default();
    for mut given in photos {
        let mut coming = Vec::new();
        for album in given.albums {
            let id = album_id(source, lib, &album.key);
            let title = album.title.trim();
            if !title.is_empty() && !fotela_index::has_album(conn, lib, &id)? {
                if fotela_index::brought_album(conn, lib, &actor, &id)? {
                    decided.in_albums.before += 1;
                    out.deleted_albums.insert(id);
                    continue;
                }
                out.new_albums.push((id, title.to_owned()));
            }
            coming.push(album);
        }
        given.albums = coming;
        count_new(&given, decided);
    }
    Ok(out)
}

/// The counts for a photo the library does not have yet: everything the source gives would be recorded.
fn count_new(given: &Given, decided: &mut Decided) {
    let offered = offered(given);
    decide(offered.captured, false, false, &mut decided.captured);
    decide(offered.description, false, false, &mut decided.description);
    decide(offered.place, false, false, &mut decided.place);
    decide(offered.rating, false, false, &mut decided.rating);
    decide(offered.favorite, false, false, &mut decided.favorite);
    for tag in offered.tags {
        decide(Some(tag), false, false, &mut decided.tags);
    }
    for name in offered.names {
        decide(Some(name), false, false, &mut decided.names);
    }
    for album in offered.albums {
        decide(Some(album), false, false, &mut decided.in_albums);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_index::{Index, apply_record};
    use fotela_protocol::{Gps, LocalDateTime, Record, Timestamp, journal::valid_id};
    use fotela_sources::Taken;
    use rusqlite::params;

    const SOURCE: &str = "example";

    fn lib() -> LibraryId {
        LibraryId::from_u128(7)
    }

    /// A library with the bare assets P1 and P2.
    fn fixture() -> Index {
        let ix = Index::create_in_memory().unwrap();
        let c = ix.conn();
        c.execute(
            "INSERT INTO library (library_id, slug, name) VALUES (?1, 'family', 'Family')",
            [lib().as_str()],
        )
        .unwrap();
        for id in ["P1", "P2"] {
            c.execute(
                "INSERT INTO asset (asset_id, library_id, sidecar_key, imported_at, sort_ts)
                 VALUES (?1, ?2, ?1 || '.json', '2026-01-01T00:00:00Z', 1000)",
                params![id, lib().as_str()],
            )
            .unwrap();
        }
        ix
    }

    struct Journal<'a>(&'a Index, u64);

    impl Journal<'_> {
        fn record(&mut self, actor: &str, op: &str, args: Value) {
            self.1 += 1;
            let record = Record {
                v: 1,
                seq: self.1,
                ts: Timestamp::from_unix_seconds(1_795_593_600 + self.1 as i64),
                actor: actor.to_owned(),
                op_id: format!("op{}", self.1),
                op: op.to_owned(),
                args,
            };
            let applied = apply_record(self.0.conn(), &lib(), &record).unwrap();
            assert!(!applied.invalid && !applied.unknown_op, "{record:?}");
        }

        fn apply(&mut self, actor: &str, ops: &[Op]) {
            for op in ops {
                self.record(actor, op.name(), op.args());
            }
        }
    }

    fn planned(ix: &Index, source: &str, wanted: &[(String, Given)]) -> (Plan, Decided) {
        let mut decided = Decided::default();
        let plan = plan(ix.conn(), &lib(), source, wanted, &mut decided).unwrap();
        (plan, decided)
    }

    fn said(ops: &[Op]) -> Vec<(&'static str, Value)> {
        ops.iter().map(|op| (op.name(), op.args())).collect()
    }

    fn one(asset: &str, given: Given) -> Vec<(String, Given)> {
        vec![(asset.to_owned(), given)]
    }

    fn album(key: &str, title: &str) -> AlbumRef {
        AlbumRef {
            key: key.to_owned(),
            title: title.to_owned(),
        }
    }

    fn moment(seconds: i64, doubt: Option<&str>) -> Option<Taken> {
        Some(Taken {
            when: When::Moment(seconds),
            doubt: doubt.map(str::to_owned),
        })
    }

    /// 2020-09-13T12:26:40 UTC.
    const SECONDS: i64 = 1_600_000_000;

    fn everything() -> Given {
        Given {
            taken: moment(SECONDS, Some("date is a guess")),
            description: Some("words".to_owned()),
            place: Some(Gps {
                lat: 1.5,
                lon: 2.5,
                alt: Some(3.0),
            }),
            favorite: true,
            rating: Some(4),
            tags: vec![" Beach ".to_owned(), "beach".to_owned()],
            albums: vec![album("s", " Summer ")],
            names: vec![" Ann ".to_owned()],
        }
    }

    /// Every kind of value counted once, as `counts`.
    fn all_of(counts: Counts) -> Decided {
        Decided {
            captured: counts.clone(),
            description: counts.clone(),
            place: counts.clone(),
            favorite: counts.clone(),
            rating: counts.clone(),
            tags: counts.clone(),
            names: counts.clone(),
            in_albums: counts,
        }
    }

    #[test]
    fn a_bare_asset_gets_every_value_tags_first_and_albums_last() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        let there = album_id(SOURCE, &lib(), "t");
        j.record(&actor(SOURCE), "album.create", json!({"album_id": there, "title": "There"}));
        let mut first = everything();
        first.albums.insert(0, album("t", "There"));
        let wanted = vec![("P1".to_owned(), first), ("P2".to_owned(), everything())];
        let (plan, decided) = planned(&ix, SOURCE, &wanted);

        let new = album_id(SOURCE, &lib(), "s");
        let both = json!(["P1", "P2"]);
        let time = json!({"local": "2020-09-13T12:26:40", "offset_min": 0});
        let mut expected: Vec<(&str, Value)> = [TIME_ZONE_UNKNOWN, "date is a guess", "Beach", "people/Ann"]
            .map(|tag| ("tag.add", json!({"assets": both, "tag": tag})))
            .to_vec();
        for asset in ["P1", "P2"] {
            for (name, value) in [
                ("captured", time.clone()),
                ("description", json!("words")),
                ("gps", json!({"lat": 1.5, "lon": 2.5})),
                ("rating", json!(4)),
            ] {
                expected.push(("field.set", json!({"asset": asset, "name": name, "value": value})));
            }
        }
        expected.extend([
            ("favorite.set", json!({"assets": both, "value": true})),
            ("album.create", json!({"album_id": new, "title": "Summer"})),
            ("album.add", json!({"album_id": new, "assets": both})),
            ("album.add", json!({"album_id": there, "assets": ["P1"]})),
        ]);
        assert_eq!(said(&plan.ops), expected);
        assert_eq!(plan.new_albums, [(new, "Summer".to_owned())]);
        assert!(plan.deleted_albums.is_empty());
        assert_eq!(plan.tagged, BTreeMap::from([(2020 * 12 + 8, 2)]));
        let two = Counts {
            recorded: 2,
            ..Counts::default()
        };
        let mut counted = all_of(two);
        counted.in_albums.recorded = 3;
        assert_eq!(decided, counted);
    }

    #[test]
    fn an_asset_that_has_every_value_gets_no_operation() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        let id = album_id(SOURCE, &lib(), "s");
        for (name, value) in [
            ("captured", json!({"local": "2001-02-03T04:05:06"})),
            ("description", json!("mine")),
            ("gps", json!({"lat": 0.0, "lon": 0.0})),
            ("rating", json!(1)),
        ] {
            j.record("user:a", "field.set", json!({"asset": "P1", "name": name, "value": value}));
        }
        j.record("user:a", "favorite.set", json!({"assets": ["P1"], "value": true}));
        for tag in ["BEACH", "people/ann"] {
            j.record("user:a", "tag.add", json!({"assets": ["P1"], "tag": tag}));
        }
        j.record("user:a", "album.create", json!({"album_id": id, "title": "S"}));
        j.record("user:a", "album.add", json!({"album_id": id, "assets": ["P1"]}));

        let (plan, decided) = planned(&ix, SOURCE, &one("P1", everything()));
        assert_eq!(said(&plan.ops), []);
        let had = Counts {
            already_had: 1,
            ..Counts::default()
        };
        assert_eq!(decided, all_of(had));
    }

    #[test]
    fn what_a_source_recorded_and_a_person_undid_is_not_recorded_again() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        let wanted = one("P1", everything());
        let (first, _) = planned(&ix, SOURCE, &wanted);
        j.apply(&actor(SOURCE), &first.ops);
        assert_eq!(said(&planned(&ix, SOURCE, &wanted).0.ops), []);

        let id = album_id(SOURCE, &lib(), "s");
        for tag in ["beach", "people/ann", TIME_ZONE_UNKNOWN, "date is a guess"] {
            j.record("user:a", "tag.remove", json!({"assets": ["P1"], "tag": tag}));
        }
        j.record("user:a", "favorite.set", json!({"assets": ["P1"], "value": false}));
        for name in ["captured", "description", "gps", "rating"] {
            j.record("user:a", "field.clear", json!({"asset": "P1", "name": name}));
        }
        j.record("user:a", "album.remove", json!({"album_id": id, "assets": ["P1"]}));

        let before = all_of(Counts {
            before: 1,
            ..Counts::default()
        });
        let (plan, decided) = planned(&ix, SOURCE, &wanted);
        assert_eq!(said(&plan.ops), []);
        assert_eq!(decided, before);
        assert!(plan.deleted_albums.is_empty());

        j.record("user:a", "album.delete", json!({"album_id": id}));
        let (plan, decided) = planned(&ix, SOURCE, &wanted);
        assert_eq!(said(&plan.ops), []);
        assert_eq!(decided, before);
        assert_eq!(plan.deleted_albums, BTreeSet::from([id]));
    }

    #[test]
    fn another_source_is_not_stopped_by_what_the_first_recorded_and_a_person_undid() {
        let ix = fixture();
        let mut j = Journal(&ix, 0);
        let wanted = one("P1", everything());
        let (first, _) = planned(&ix, SOURCE, &wanted);
        j.apply(&actor(SOURCE), &first.ops);
        let id = album_id(SOURCE, &lib(), "s");
        for tag in ["beach", "people/ann", TIME_ZONE_UNKNOWN, "date is a guess"] {
            j.record("user:a", "tag.remove", json!({"assets": ["P1"], "tag": tag}));
        }
        j.record("user:a", "favorite.set", json!({"assets": ["P1"], "value": false}));
        for name in ["captured", "description", "gps", "rating"] {
            j.record("user:a", "field.clear", json!({"asset": "P1", "name": name}));
        }
        j.record("user:a", "album.delete", json!({"album_id": id}));

        let (other, decided) = planned(&ix, "another", &wanted);
        // Four tags, four fields, the favourite, the album and the photo in it.
        assert_eq!(other.ops.len(), 4 + 4 + 1 + 2);
        assert!(other.deleted_albums.is_empty());
        assert_eq!(
            decided,
            all_of(Counts {
                recorded: 1,
                ..Counts::default()
            })
        );
    }

    #[test]
    fn a_moment_is_recorded_in_utc_with_its_tag_and_a_local_time_without_either() {
        let ix = fixture();
        let local = Given {
            taken: Some(Taken {
                when: When::Local(LocalDateTime::parse("2001-02-03T04:05:06").unwrap()),
                doubt: None,
            }),
            ..Given::default()
        };
        let (plan, _) = planned(&ix, SOURCE, &one("P1", local));
        assert_eq!(
            said(&plan.ops),
            [(
                "field.set",
                json!({"asset": "P1", "name": "captured", "value": {"local": "2001-02-03T04:05:06"}})
            )]
        );
        assert!(plan.tagged.is_empty());

        let doubted = Given {
            taken: moment(SECONDS, Some("date is a guess")),
            ..Given::default()
        };
        let wanted = one("P1", doubted);
        let (plan, _) = planned(&ix, SOURCE, &wanted);
        let tags: Vec<&str> = plan
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::TagAdd { tag, .. } => Some(tag.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(tags, [TIME_ZONE_UNKNOWN, "date is a guess"]);
        assert_eq!(plan.ops.len(), 3);

        // Cut off after its tags.
        Journal(&ix, 0).apply(&actor(SOURCE), &plan.ops[..2]);
        let (again, _) = planned(&ix, SOURCE, &wanted);
        assert_eq!(said(&again.ops), said(&plan.ops[2..]));

        // A time is there already.
        let mut j = Journal(&ix, 10);
        j.record(
            "user:a",
            "field.set",
            json!({"asset": "P2", "name": "captured", "value": {"local": "2001-02-03T04:05:06"}}),
        );
        let (plan, _) = planned(&ix, SOURCE, &one("P2", wanted[0].1.clone()));
        assert_eq!(said(&plan.ops), []);
    }

    #[test]
    fn a_moment_beside_an_exif_time_is_a_sample_of_the_time_zone() {
        let ix = fixture();
        for (id, exif) in [("P1", "2020-09-13T14:26:40"), ("P2", "2020-09-13T14:27:00")] {
            ix.conn()
                .execute(
                    "INSERT INTO asset_field (asset_id, name, source, value) VALUES (?1, 'captured', ?2, ?3)",
                    params![id, fotela_index::source::EXIF, json!({"local": exif}).to_string()],
                )
                .unwrap();
        }
        let given = Given {
            taken: moment(SECONDS, None),
            ..Given::default()
        };
        let wanted = vec![("P1".to_owned(), given.clone()), ("P2".to_owned(), given)];
        let (plan, _) = planned(&ix, SOURCE, &wanted);
        assert_eq!(plan.samples, [(120, 2020 * 12 + 8)]);
    }

    #[test]
    fn what_several_places_say_is_put_together() {
        let all = together(vec![
            Given {
                description: Some("  ".to_owned()),
                tags: vec!["a".to_owned()],
                names: vec!["Ann".to_owned()],
                albums: vec![album("s", "Summer")],
                ..Given::default()
            },
            Given {
                description: Some("first".to_owned()),
                favorite: true,
                rating: Some(2),
                tags: vec!["b".to_owned(), "a".to_owned()],
                names: vec!["Ann".to_owned(), "Bo".to_owned()],
                albums: vec![album("s", "Other"), album("w", "Winter")],
                ..Given::default()
            },
            Given {
                description: Some("second".to_owned()),
                rating: Some(5),
                ..Given::default()
            },
        ]);
        assert_eq!(
            all,
            Given {
                description: Some("first".to_owned()),
                favorite: true,
                rating: Some(2),
                tags: vec!["a".to_owned(), "b".to_owned()],
                names: vec!["Ann".to_owned(), "Bo".to_owned()],
                albums: vec![album("s", "Summer"), album("w", "Winter")],
                ..Given::default()
            }
        );
    }

    #[test]
    fn an_album_id_differs_with_the_source_the_library_and_the_key() {
        let id = album_id("ab", &lib(), "c");
        assert_eq!(id, album_id("ab", &lib(), "c"));
        assert!(valid_id(&id));
        for other in [
            album_id("a", &lib(), "bc"),
            album_id("x", &lib(), "c"),
            album_id("ab", &LibraryId::from_u128(8), "c"),
            album_id("ab", &lib(), "d"),
        ] {
            assert_ne!(id, other);
        }
        assert_eq!(actor("takeout"), "takeout");
        assert_eq!(actor(SOURCE), "migrate:example");
    }

    #[test]
    fn a_value_fotela_cannot_take_is_refused_and_not_recorded() {
        let ix = fixture();
        let given = Given {
            taken: moment(i64::MAX, Some("date is a guess")),
            rating: Some(9),
            tags: vec!["  ".to_owned(), "x".repeat(257)],
            names: vec![String::new(), "x".repeat(250)],
            albums: vec![album("s", "  ")],
            ..Given::default()
        };
        let (plan, decided) = planned(&ix, SOURCE, &one("P1", given.clone()));
        assert_eq!(said(&plan.ops), []);
        assert!(plan.tagged.is_empty());
        let refused = |n| Counts {
            refused: n,
            ..Counts::default()
        };
        assert_eq!(
            decided,
            Decided {
                captured: refused(1),
                rating: refused(1),
                tags: refused(2),
                names: refused(2),
                in_albums: refused(1),
                ..Decided::default()
            }
        );
        let mut new = Decided::default();
        count_new(&given, &mut new);
        assert_eq!(new, decided);

        let mut mixed = given;
        mixed.tags.push("Beach".to_owned());
        mixed.albums.push(album("w", "Winter"));
        let (_, decided) = planned(&ix, SOURCE, &one("P1", mixed.clone()));
        assert_eq!((decided.tags.recorded, decided.in_albums.recorded), (1, 1));
        let mut new = Decided::default();
        count_new(&mixed, &mut new);
        assert_eq!(new, decided);
    }
}
