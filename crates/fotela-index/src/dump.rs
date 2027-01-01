//! Canonical dump (design doc §8.2): the definition of "logically the same
//! index". Two indexes are equivalent exactly when their dumps are equal.

use crate::Result;
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use std::fmt::Write;

/// Every table, rows in natural-key order.
///
/// * Internal row ids never appear: a tag is identified by its folded name.
/// * Tags no asset carries are left out: a live index may keep such a row
///   after a purge, a rebuilt one never has it.
const TABLES: &[(&str, &str)] = &[
    (
        "library",
        "SELECT library_id, slug, name, applied_seq, faces, face_model FROM library ORDER BY library_id",
    ),
    (
        "asset",
        "SELECT asset_id, library_id, sidecar_key, imported_at, captured_local, captured_offset, sort_ts,
                width, height, orientation, duration_ms, lat, lon, camera_make, camera_model,
                title, description, favorite, trashed_at, content_identifier, rotation,
                rating, lens_model, focal_length_mm, focal_length_35mm, f_number, exposure_time, iso,
                exposure_bias_ev, waiting, guest_link, guest_id, guest_name
         FROM asset ORDER BY asset_id",
    ),
    (
        "blob",
        "SELECT library_id, content_hash, asset_id, role, locator, size, mime, original_name
         FROM blob ORDER BY library_id, content_hash",
    ),
    (
        "asset_field",
        "SELECT asset_id, name, source, value, model FROM asset_field ORDER BY asset_id, name, source",
    ),
    (
        "asset_alias",
        "SELECT alias_id, library_id, asset_id, sidecar_key FROM asset_alias ORDER BY alias_id",
    ),
    (
        "asset_tag",
        "SELECT at.asset_id, t.fold, t.name, at.source FROM asset_tag at JOIN tag t USING (tag_id)
         ORDER BY at.asset_id, t.fold",
    ),
    (
        "album",
        "SELECT album_id, library_id, title, shared, shared_at, changed_at, changed_by FROM album ORDER BY album_id",
    ),
    (
        "album_asset",
        "SELECT album_id, asset_id FROM album_asset ORDER BY album_id, asset_id",
    ),
    (
        "album_grant",
        "SELECT album_id, kind, grantee, level, granted_at FROM album_grant ORDER BY album_id, kind, grantee",
    ),
    (
        "album_left",
        "SELECT album_id, account_id FROM album_left ORDER BY album_id, account_id",
    ),
    (
        "album_collect",
        "SELECT link_id, library_id, album_id, ends, on_, review, guests_see, removed, changed_at, changed_by
         FROM album_collect ORDER BY link_id",
    ),
    (
        "person",
        "SELECT person_id, library_id, name, changed_at, changed_by, member_id FROM person ORDER BY person_id",
    ),
    ("person_alias", "SELECT from_id, to_id FROM person_alias ORDER BY from_id"),
    (
        "face_decision",
        "SELECT asset_id, x, y, w, h, person_id, verdict FROM face_decision ORDER BY asset_id, x, y, w, h, person_id",
    ),
    (
        "face_ignored",
        "SELECT asset_id, x, y, w, h FROM face_ignored ORDER BY asset_id, x, y, w, h",
    ),
    (
        "face_skipped",
        "SELECT asset_id, x, y, w, h FROM face_skipped ORDER BY asset_id, x, y, w, h",
    ),
    (
        "distinct_set",
        "SELECT library_id, distinct_id, seq, at, actor FROM distinct_set ORDER BY library_id, distinct_id",
    ),
    (
        "distinct_asset",
        "SELECT library_id, distinct_id, asset_id FROM distinct_asset ORDER BY library_id, distinct_id, asset_id",
    ),
    (
        "brought_asset",
        "SELECT asset_id, actor, what, detail FROM brought_asset ORDER BY asset_id, actor, what, detail",
    ),
    (
        "brought_album",
        "SELECT library_id, actor, album_id FROM brought_album ORDER BY library_id, actor, album_id",
    ),
    (
        "purged",
        "SELECT library_id, content_hash, times FROM purged ORDER BY library_id, content_hash",
    ),
    (
        "applied_op",
        "SELECT library_id, op_id, seq FROM applied_op ORDER BY library_id, op_id",
    ),
];

pub fn dump(conn: &Connection) -> Result<String> {
    let mut out = String::new();
    for (table, sql) in TABLES {
        let mut stmt = conn.prepare(sql)?;
        let columns = stmt.column_count();
        let mut rows = stmt.query([])?;
        let mut count = 0usize;
        let mut body = String::new();
        while let Some(row) = rows.next()? {
            let mut cells = Vec::with_capacity(columns);
            for i in 0..columns {
                cells.push(match row.get_ref(i)? {
                    ValueRef::Null => serde_json::Value::Null,
                    ValueRef::Integer(n) => n.into(),
                    ValueRef::Real(f) => f.into(),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
                    ValueRef::Blob(b) => format!("<{} bytes>", b.len()).into(),
                });
            }
            writeln!(body, "{}", serde_json::Value::Array(cells)).expect("write to string");
            count += 1;
        }
        writeln!(out, "# {table} ({count})").expect("write to string");
        out.push_str(&body);
    }
    Ok(out)
}
