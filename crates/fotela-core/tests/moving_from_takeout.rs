//! Moving in from a Google Takeout: what the Takeout source and `fotela_core::bring` do together,
//! on made-up exports.

use crate::common;

use common::*;
use fotela_core::Instance;
use fotela_core::bring::{BringReport, Progress, bring};
use fotela_core::takeout::{self, TIME_ZONE_UNKNOWN};
use fotela_protocol::Op;
use fotela_sources::takeout::Takeout;
use serde_json::{Value, json};

const YEAR: &str = "Takeout/Google Photos/Photos from 2019";
const SUMMER: &str = "Takeout/Google Photos/Summer";

/// A photo's JSON as Google writes it, taken and uploaded a year apart, with more fields.
fn photo_json(sb: &Sandbox, dir: &str, name: &str, more: &str) {
    let text = format!(
        r#"{{"title":"{name}","photoTakenTime":{{"timestamp":"1562241600"}},"creationTime":{{"timestamp":"1600000000"}}{more}}}"#
    );
    sb.write(&format!("{dir}/{name}.json"), text.as_bytes());
}

/// The album file of a folder.
fn album_file(sb: &Sandbox, dir: &str, title: &str, description: &str) {
    let named = json!({"title": title, "description": description, "access": "protected"});
    sb.write(&format!("{dir}/metadata.json"), named.to_string().as_bytes());
}

fn always(_: Progress) -> bool {
    true
}

fn run(sb: &Sandbox, inst: &Instance) -> BringReport {
    bring(inst, &mut Takeout::new(&sb.src()), "family", true, &mut always).unwrap()
}

fn person(inst: &Instance, op: &str, args: Value) {
    inst.submit("family", Op::parse(op, &args).unwrap().unwrap(), None, "user:test")
        .unwrap();
}

/// The rows of one table in the canonical dump.
fn rows(inst: &Instance, table: &str) -> Vec<Value> {
    let dump = inst.dump().unwrap();
    let head = format!("# {table} (");
    dump.lines()
        .skip_while(|l| !l.starts_with(&head))
        .skip(1)
        .take_while(|l| !l.starts_with("# "))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Whether the library holds a file with these bytes.
fn holds(inst: &Instance, bytes: &[u8]) -> bool {
    let hash = blake3::hash(bytes).to_hex().to_string();
    rows(inst, "blob").iter().any(|r| r[1] == hash.as_str())
}

/// The asset that holds the file with these bytes.
fn asset_of(inst: &Instance, bytes: &[u8]) -> String {
    let hash = blake3::hash(bytes).to_hex().to_string();
    let row = rows(inst, "blob").into_iter().find(|r| r[1] == hash.as_str());
    row.expect("in the library")[2].as_str().unwrap().to_owned()
}

fn asset(inst: &Instance, id: &str) -> Value {
    rows(inst, "asset").into_iter().find(|r| r[0] == id).unwrap()
}

/// Each album's title with the assets in it.
fn albums(inst: &Instance) -> Vec<(String, Vec<String>)> {
    let members = rows(inst, "album_asset");
    rows(inst, "album")
        .iter()
        .map(|album| {
            let inside = members.iter().filter(|m| m[0] == album[0]);
            let ids = inside.map(|m| m[1].as_str().unwrap().to_owned()).collect();
            (album[2].as_str().unwrap().to_owned(), ids)
        })
        .collect()
}

#[test]
fn photos_that_a_plain_import_brought_get_what_the_takeout_knows_and_no_twin() {
    let sb = Sandbox::new();
    let liked = r#","favorited":true,"description":"the beach""#;
    sb.write(&format!("{SUMMER}/a.png"), &screenshot(1));
    photo_json(&sb, SUMMER, "a.png", liked);
    album_file(&sb, SUMMER, "Summer", "");
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let assets = sb.asset_ids();

    let report = run(&sb, &inst);
    assert_eq!(report.stopped, None);
    assert_eq!(sb.asset_ids(), assets);
    assert_eq!((report.files.new, report.files.already_there), (0, 1), "{:?}", report.files);
    let a = asset_of(&inst, &screenshot(1));
    assert_eq!(albums(&inst), [("Summer".to_owned(), vec![a.clone()])]);
    let row = asset(&inst, &a);
    assert_eq!((&row[16], &row[17]), (&json!("the beach"), &json!(1)));
}

#[test]
fn a_picture_in_a_year_folder_and_in_an_album_is_one_asset_and_the_year_is_no_album() {
    let sb = Sandbox::new();
    for dir in [YEAR, SUMMER] {
        sb.write(&format!("{dir}/a.png"), &screenshot(1));
        photo_json(&sb, dir, "a.png", "");
    }
    album_file(&sb, SUMMER, "Summer", "");
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert_eq!(sb.asset_ids().len(), 1);
    assert_eq!((report.files.new, report.files.another_copy), (1, 1), "{:?}", report.files);
    assert_eq!(report.albums.new, ["Summer"]);
    assert_eq!(albums(&inst), [("Summer".to_owned(), vec![asset_of(&inst, &screenshot(1))])]);
    assert_eq!(report.notes, ["1 folder is no album: Google made it for a day or a year"]);
}

#[test]
fn a_folder_google_filled_from_automatic_uploads_is_no_album_and_the_note_counts_it() {
    let sb = Sandbox::new();
    let dir = "Takeout/Google Photos/Saturday";
    sb.write(&format!("{dir}/a.png"), &screenshot(1));
    photo_json(&sb, dir, "a.png", "");
    album_file(
        &sb,
        dir,
        "Saturday",
        "Album for automatically uploaded content from cameras and mobile devices",
    );
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert!(holds(&inst, &screenshot(1)));
    assert!(report.albums.new.is_empty() && albums(&inst).is_empty());
    assert_eq!(report.notes, ["1 folder is no album: Google made it for a day or a year"]);
}

#[test]
fn a_photo_in_google_s_bin_is_left_out_and_counted() {
    let sb = Sandbox::new();
    sb.write(&format!("{YEAR}/a.png"), &screenshot(1));
    photo_json(&sb, YEAR, "a.png", "");
    sb.write(&format!("{YEAR}/b.png"), &screenshot(2));
    photo_json(&sb, YEAR, "b.png", r#","trashed":true"#);
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert!(holds(&inst, &screenshot(1)) && !holds(&inst, &screenshot(2)));
    assert_eq!(sb.asset_ids().len(), 1);
    let left_out: Vec<(&str, u64)> = report.files.left_out.iter().map(|l| (l.reason.as_str(), l.files)).collect();
    assert_eq!(left_out, [("in Google's bin", 1)]);
}

#[test]
fn what_takeout_recorded_and_a_person_undid_does_not_come_back_by_moving_in() {
    let sb = Sandbox::new();
    sb.write(&format!("{SUMMER}/a.png"), &screenshot(1));
    photo_json(&sb, SUMMER, "a.png", r#","description":"the beach""#);
    album_file(&sb, SUMMER, "Summer", "");
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let filled = takeout::run(&inst, "family", &sb.src(), true).unwrap();
    assert_eq!((filled.captured.recorded, filled.description.recorded), (1, 1));

    let a = asset_of(&inst, &screenshot(1));
    person(&inst, "tag.remove", json!({"assets": [a], "tag": TIME_ZONE_UNKNOWN}));
    // The tag only comes with a time, so without this it could not come back anyway.
    person(&inst, "field.clear", json!({"asset": a, "name": "captured"}));
    person(&inst, "field.clear", json!({"asset": a, "name": "description"}));

    let report = run(&sb, &inst);
    let d = &report.decided;
    assert_eq!((d.captured.before, d.description.before), (1, 1), "{d:?}");
    assert!(rows(&inst, "asset_tag").is_empty());
    let row = asset(&inst, &a);
    assert_eq!((&row[4], &row[16]), (&Value::Null, &Value::Null));
    assert_eq!(report.albums.new, ["Summer"]);
    assert_eq!(albums(&inst), [("Summer".to_owned(), vec![a])]);
}

#[test]
fn an_album_deleted_in_fotela_stays_deleted_also_after_the_index_is_built_again() {
    let sb = Sandbox::new();
    sb.write(&format!("{SUMMER}/a.png"), &screenshot(1));
    photo_json(&sb, SUMMER, "a.png", "");
    album_file(&sb, SUMMER, "Summer", "");
    let mut inst = sb.open();
    run(&sb, &inst);
    let id = rows(&inst, "album")[0][0].clone();
    person(&inst, "album.delete", json!({"album_id": id}));
    inst.rebuild_index().unwrap();

    let report = run(&sb, &inst);
    assert!(rows(&inst, "album").is_empty());
    assert!(report.albums.new.is_empty());
    assert_eq!(report.albums.stay_deleted, 1);
}

#[test]
fn an_edited_copy_is_left_out_when_its_original_of_another_format_is_there() {
    let sb = Sandbox::new();
    sb.write(&format!("{YEAR}/a.png"), &screenshot(1));
    photo_json(&sb, YEAR, "a.png", "");
    sb.write(&format!("{YEAR}/a-edited.jpg"), &photo(2));
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert!(holds(&inst, &screenshot(1)) && !holds(&inst, &photo(2)));
    assert_eq!(sb.asset_ids().len(), 1);
    let left_out: Vec<(&str, u64)> = report.files.left_out.iter().map(|l| (l.reason.as_str(), l.files)).collect();
    assert_eq!(left_out, [("an edited copy; the original comes along", 1)]);
}

#[test]
fn an_edited_copy_without_its_original_is_imported() {
    let sb = Sandbox::new();
    sb.write(&format!("{YEAR}/d-edited.jpg"), &photo(1));
    photo_json(&sb, YEAR, "d.jpg", "");
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert!(holds(&inst, &photo(1)));
    assert_eq!(report.files.new, 1);
    assert!(report.files.left_out.is_empty());
}

#[test]
fn an_export_in_two_parts_gives_a_photo_the_json_and_the_album_of_the_other_part() {
    let sb = Sandbox::new();
    let second = "Takeout 2/Google Photos/Summer";
    sb.write(&format!("{SUMMER}/a.png"), &screenshot(1));
    photo_json(&sb, second, "a.png", r#","favorited":true,"description":"the beach""#);
    album_file(&sb, second, "Summer", "");
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert_eq!(report.stopped, None);
    let a = asset_of(&inst, &screenshot(1));
    assert_eq!(albums(&inst), [("Summer".to_owned(), vec![a.clone()])]);
    let row = asset(&inst, &a);
    assert_eq!((&row[16], &row[17]), (&json!("the beach"), &json!(1)));
}

#[test]
fn a_picture_and_its_short_video_of_one_name_become_one_live_photo() {
    let sb = Sandbox::new();
    sb.write(&format!("{YEAR}/live.jpg"), &photo(4));
    photo_json(&sb, YEAR, "live.jpg", "");
    sb.write(&format!("{YEAR}/live.mov"), &live_video(4));
    let inst = sb.open();

    let report = run(&sb, &inst);
    assert_eq!(report.files.new, 2, "{:?}", report.files);
    assert_eq!(sb.asset_ids().len(), 1);
    assert_eq!(asset_of(&inst, &photo(4)), asset_of(&inst, &live_video(4)));
    let sidecar = sb.data().join("meta/family/assets").join(&sb.sidecars()[0]);
    let sidecar: Value = serde_json::from_slice(&std::fs::read(sidecar).unwrap()).unwrap();
    let half = sidecar["blobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["role"] == "live_video");
    let hash = blake3::hash(&live_video(4)).to_hex().to_string();
    assert!(half.unwrap().to_string().contains(&hash), "{sidecar}");
}
