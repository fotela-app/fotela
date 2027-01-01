//! Recording what a person decided about groups, and what the list of them is checked against.

use crate::{GroupItem, IndexReader, Instance, Result};
use fotela_index::{self as index, DetailRow, Distinct, Verdict};
use fotela_protocol::ids::ulid_string;
use fotela_protocol::journal::field;
use fotela_protocol::{LibraryId, Op};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

/// One group to settle.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeepGroup {
    /// The caller's idempotency key (a ULID), that of the group's last operation.
    pub op_id: String,
    pub keep: Vec<String>,
    pub trash: Vec<String>,
    /// The one photo kept gains what those trashed had.
    pub merge: bool,
    /// The group's own `decided` as the caller was shown it.
    pub decided: u64,
}

/// What became of one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub op_id: String,
    pub kept: bool,
    /// The decision this group recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distinct_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Kept {
    fn done(op_id: String, distinct_id: Option<String>) -> Self {
        Kept {
            op_id,
            kept: true,
            distinct_id,
            why: None,
        }
    }

    fn refused(op_id: String, why: impl Into<String>) -> Self {
        Kept {
            op_id,
            kept: false,
            distinct_id: None,
            why: Some(why.into()),
        }
    }
}

/// What is to be done about one group.
enum Plan {
    /// Nothing is left to record; the decision it recorded before.
    Done(Option<String>),
    /// Its operations in order, and the decision among them.
    Record(Vec<GroupItem>, Option<String>),
    Refused(String),
}

impl Plan {
    fn refused(why: &str) -> Self {
        Plan::Refused(why.to_owned())
    }
}

/// What the earlier groups of a request are going to record, which the index does not say yet.
#[derive(Default)]
struct Earlier {
    op_ids: HashSet<String>,
    trashed: HashSet<String>,
    /// The photos of each decision, sorted.
    sets: Vec<Vec<String>>,
}

fn sorted(ids: &[String]) -> Vec<String> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids
}

/// The value all of them have, when there is one.
fn agreed<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// What `kept` gains from the photos that are trashed.
fn gains(kept: &DetailRow, others: &[DetailRow]) -> Vec<Op> {
    let mut ops = Vec::new();
    let own = || vec![kept.asset_id.clone()];
    let mut albums: HashSet<&String> = kept.albums.iter().collect();
    for album in others.iter().flat_map(|o| &o.albums) {
        if albums.insert(album) {
            ops.push(Op::AlbumAdd {
                album_id: album.clone(),
                assets: own(),
            });
        }
    }
    let mut tags: HashSet<String> = kept.tags.iter().map(|t| t.to_lowercase()).collect();
    for tag in others.iter().flat_map(|o| &o.tags) {
        if tags.insert(tag.to_lowercase()) {
            ops.push(Op::TagAdd {
                assets: own(),
                tag: tag.clone(),
            });
        }
    }
    if !kept.favorite && others.iter().any(|o| o.favorite) {
        ops.push(Op::FavoriteSet {
            assets: own(),
            value: true,
        });
    }
    let mut set = |name: &str, value: Value| {
        ops.push(Op::FieldSet {
            asset: kept.asset_id.clone(),
            name: name.to_owned(),
            value,
        });
    };
    if let Some(rating) = others.iter().filter_map(|o| o.rating).max()
        && rating > kept.rating.unwrap_or(0)
    {
        set(field::RATING, json!(rating));
    }
    if kept.title.is_none()
        && let Some(title) = agreed(others.iter().filter_map(|o| o.title.as_deref()))
    {
        set(field::TITLE, json!(title));
    }
    if kept.description.is_none()
        && let Some(description) = agreed(others.iter().filter_map(|o| o.description.as_deref()))
    {
        set(field::DESCRIPTION, json!(description));
    }
    let times = others
        .iter()
        .filter_map(|o| Some((o.captured_local.as_deref()?, o.captured_offset)));
    if kept.captured_local.is_none()
        && let Some((local, offset)) = agreed(times)
    {
        let value = match offset {
            Some(offset) => json!({ "local": local, "offset_min": offset }),
            None => json!({ "local": local }),
        };
        set(field::CAPTURED, value);
    }
    if kept.lat.zip(kept.lon).is_none()
        && let Some((lat, lon)) = agreed(others.iter().filter_map(|o| o.lat.zip(o.lon)))
    {
        set(field::GPS, json!({ "lat": lat, "lon": lon }));
    }
    ops
}

impl Instance {
    /// Settle groups of similar photos: those of `keep` stay, those of `trash` go to the trash. A
    /// group is recorded whole or refused, and one that is refused does not stop the others; the
    /// answers are in the order of the groups.
    ///
    /// An error is about the request as a whole. One that is no refusal
    /// ([`Error::is_refusal`](crate::Error::is_refusal)) is the journal or the index failing while
    /// recording, as with [`Instance::submit_group`].
    pub fn similar_keep(&self, slug: &str, groups: Vec<KeepGroup>, actor: &str) -> Result<Vec<Kept>> {
        self.changeable()?;
        let lib = self.library(slug)?.library_id.clone();
        // Nothing is recorded yet, so this refuses the groups and does not fail the request.
        let sets = match index::distinct_sets(self.index().conn(), &lib) {
            Ok(sets) => sets,
            Err(e) => {
                self.env
                    .warning(&format!("similar photos: the decisions could not be read: {e}"));
                let unread = |g: KeepGroup| Kept::refused(g.op_id, "this group could not be read");
                return Ok(groups.into_iter().map(unread).collect());
            }
        };
        let mut earlier = Earlier::default();
        let mut answers = Vec::with_capacity(groups.len());
        let mut items = Vec::new();
        // For each group that records something: its answer, and how many items are its own.
        let mut recording = Vec::new();
        for group in groups {
            let plan = self.plan_keep(&lib, &sets, &group, &mut earlier, actor);
            answers.push(match plan {
                Ok(Plan::Done(distinct_id)) => Kept::done(group.op_id, distinct_id),
                Ok(Plan::Record(own, distinct_id)) => {
                    recording.push((answers.len(), own.len()));
                    items.extend(own);
                    Kept::done(group.op_id, distinct_id)
                }
                Ok(Plan::Refused(why)) => Kept::refused(group.op_id, why),
                Err(e) => {
                    self.env
                        .warning(&format!("similar photos: a group could not be checked: {e}"));
                    Kept::refused(group.op_id, "this group could not be read")
                }
            });
        }
        if items.is_empty() {
            return Ok(answers);
        }
        let mut results = self.submit_group(slug, items)?.into_iter();
        for (at, count) in recording {
            let refused: Vec<String> = results.by_ref().take(count).filter_map(|r| r.err()).collect();
            if let Some(why) = refused.into_iter().next() {
                answers[at] = Kept::refused(std::mem::take(&mut answers[at].op_id), why);
            }
        }
        Ok(answers)
    }

    /// Check one group against the index and collect its operations: what the kept one gains, the
    /// decision, and the trashing last, so that a crash in between can cost the trashing and never
    /// the gains.
    fn plan_keep(
        &self,
        lib: &LibraryId,
        sets: &[Distinct],
        group: &KeepGroup,
        earlier: &mut Earlier,
        actor: &str,
    ) -> Result<Plan> {
        let conn = self.index().conn();
        let together = sorted(&group.keep);
        if let Some(seq) = index::find_op(conn, lib, &group.op_id)? {
            // Its decision is the record of that number, or the one just before the trashing.
            let decision = sets
                .iter()
                .find(|d| (d.seq == seq || d.seq + 1 == seq) && d.assets == together);
            return Ok(Plan::Done(decision.map(|d| d.distinct_id.clone())));
        }
        if earlier.op_ids.contains(&group.op_id) {
            return Ok(Plan::refused("an earlier group of this request has the same op_id"));
        }
        if group.keep.is_empty() {
            return Ok(Plan::refused("at least one photo has to be kept"));
        }
        let all: Vec<String> = group.keep.iter().chain(&group.trash).cloned().collect();
        if all.iter().collect::<HashSet<_>>().len() != all.len() {
            return Ok(Plan::refused("a photo is named twice"));
        }
        let mut rows = Vec::with_capacity(all.len());
        for id in &all {
            if earlier.trashed.contains(id) {
                return Ok(Plan::refused("an earlier group of this request trashes one of these photos"));
            }
            let Some(row) = index::asset_detail(conn, lib, id)? else {
                return Ok(Plan::refused("one of these photos is not in this library"));
            };
            if row.trashed_at.is_some() {
                return Ok(Plan::refused("one of these photos is in the trash"));
            }
            if row.waiting {
                return Ok(Plan::refused("one of these photos is waiting for review"));
            }
            rows.push(row);
        }
        if index::distinct_about(conn, lib, &all)? > group.decided {
            return Ok(Plan::refused("somebody has decided about these photos since"));
        }

        let (kept, trashed) = rows.split_at(group.keep.len());
        let mut ops = match kept {
            [one] if group.merge => gains(one, trashed),
            _ => Vec::new(),
        };
        let decided_before = sets.iter().any(|d| d.assets == together) || earlier.sets.contains(&together);
        let mut distinct_id = None;
        if group.keep.len() >= 2 && !decided_before {
            let id = ulid_string(self.env.new_id());
            ops.push(Op::AssetDistinct {
                distinct_id: id.clone(),
                assets: group.keep.clone(),
            });
            distinct_id = Some(id);
        }
        if !group.trash.is_empty() {
            ops.push(Op::AssetTrash {
                assets: group.trash.clone(),
            });
        }
        for op in &ops {
            if let Err(why) = index::validate_op(conn, lib, op)? {
                return Ok(Plan::Refused(why));
            }
        }
        if ops.is_empty() {
            return Ok(Plan::Done(None));
        }
        let mut items: Vec<GroupItem> = ops
            .into_iter()
            .map(|op| GroupItem {
                op,
                op_id: None,
                actor: actor.to_owned(),
            })
            .collect();
        if let Some(last) = items.last_mut() {
            last.op_id = Some(group.op_id.clone());
        }
        earlier.op_ids.insert(group.op_id.clone());
        earlier.trashed.extend(group.trash.iter().cloned());
        if distinct_id.is_some() {
            earlier.sets.push(together);
        }
        Ok(Plan::Record(items, distinct_id))
    }
}

impl IndexReader {
    /// For each group, given by its photos and its `decided`: whether every photo is still there,
    /// neither in the trash nor waiting, and nobody has decided about them since.
    pub fn similar_standing(&self, lib: &LibraryId, groups: &[(Vec<String>, u64)]) -> Result<Vec<bool>> {
        let listed = index::similar_photos(self.conn(), lib)?;
        let there: HashSet<&str> = listed.iter().map(|p| p.asset_id.as_str()).collect();
        groups
            .iter()
            .map(|(ids, decided)| {
                Ok(ids.iter().all(|id| there.contains(id.as_str())) && index::distinct_about(self.conn(), lib, ids)? <= *decided)
            })
            .collect()
    }

    /// For each of these photos: how many faces on it are assigned to a person with a name.
    pub fn similar_named_faces(&self, lib: &LibraryId, ids: &[String]) -> Result<Vec<u64>> {
        let named: HashSet<String> = index::persons(self.conn(), lib)?
            .into_iter()
            .filter(|p| !p.name.trim().is_empty())
            .map(|p| p.person_id)
            .collect();
        let faces = index::face_decisions_on(self.conn(), lib, ids)?.decisions;
        let on = |id: &String| {
            faces
                .iter()
                .filter(|f| f.face.asset == *id && f.verdict == Verdict::Assign && named.contains(&f.person_id))
                .count() as u64
        };
        Ok(ids.iter().map(on).collect())
    }
}
