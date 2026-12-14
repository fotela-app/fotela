//! Faces asked of the real `fotela serve` (the face-clustering change): who
//! may see and change them, the administrator's switch, and, with the real
//! helper, faces found in the background, a suggestion after one answer, and a
//! person's photos.
//!
//! The tests that need the helper follow `FOTELA_TEST_FACES` as the others
//! do: without it, a helper that does not work prints NOT TESTED; with
//! `included=works` or `sface=works`, it fails them.

use crate::common;

use common::*;
use fotela_media::faces::{DIR_ENV, FaceHelper, KNOWN_FACES, helper_in};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JFACE{:019}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn op(name: &str, args: Value) -> String {
    json!({ "op_id": fresh_op_id(), "op": name, "args": args }).to_string()
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    if cookie.is_empty() { vec![] } else { vec![("Cookie", cookie)] }
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[track_caller]
fn get_ok(server: &Server, path: &str, cookie: &str) -> Value {
    let reply = server.request(path, &with(cookie));
    assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
    reply.json()
}

#[track_caller]
fn send_op(server: &Server, cookie: &str, name: &str, args: Value) -> Reply {
    server.post("/api/v1/libraries/family/ops", &op(name, args), &with(cookie))
}

/// The folder the server looks for the helper in: `FOTELA_FACES_DIR`, else beside the program.
fn helper_folder() -> PathBuf {
    match std::env::var_os(DIR_ENV).filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_BIN_EXE_fotela")).parent().unwrap().to_owned(),
    }
}

/// The helper the server will find, if it works; else `None` (NOT TESTED),
/// unless the environment said it would work.
fn working_helper() -> Option<FaceHelper> {
    let said = std::env::var("FOTELA_TEST_FACES").unwrap_or_default();
    let promised = said.split(',').any(|pair| matches!(pair, "included=works" | "sface=works"));
    let helper = helper_in(Some(helper_folder().as_os_str()), None).unwrap();
    match helper.works() {
        Ok(_) => Some(helper),
        Err(why) => {
            assert!(!promised, "FOTELA_TEST_FACES says SFace works: {why}");
            eprintln!("fotela-faces: NOT TESTED ({why})");
            None
        }
    }
}

/// `family` with the usual files and the four known photographs in `faces/`.
fn world() -> Cli {
    let cli = Cli::new();
    for known in &KNOWN_FACES {
        cli.write(&format!("faces/{}", known.file), known.jpeg);
    }
    cli.import().ok();
    cli
}

/// Faces turned on for `family` with a record of the journal, as the
/// administrator's route records it: for the tests that run with no helper,
/// which that route refuses.
fn turned_on_without_a_helper(cli: &Cli) {
    let inst = fotela_core::Instance::open(&cli.data(), fotela_core::Env::default()).unwrap();
    inst.submit("family", fotela_protocol::Op::FacesEnable { value: true }, None, "cli")
        .unwrap();
}

/// The id of the asset imported from `name`, dated or not.
fn named(server: &Server, cookie: &str, name: &str) -> String {
    let mut found = Vec::new();
    for timeline in ["timeline?limit=100", "timeline?undated=1&limit=100"] {
        let page = get_ok(server, &format!("/api/v1/libraries/family/{timeline}"), cookie);
        found.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i["name"] == name)
                .map(|i| i["id"].as_str().unwrap().to_owned()),
        );
    }
    assert_eq!(found.len(), 1, "{name}");
    found.pop().unwrap()
}

struct Accounts {
    admin: String,
    owner: String,
    reader: String,
    /// An album of `family` is shown to them; they have no grant on it.
    shown: String,
}

fn accounts(server: &Server) -> Accounts {
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let make = |login: &str, level: Option<&str>| -> (String, String) {
        let password = format!("{login}-password-1");
        let body = json!({ "login": login, "name": login, "role": "member", "password": password });
        let created = server.post("/api/v1/accounts", &body.to_string(), &with(&admin));
        assert_eq!(created.status, 201, "{login}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        if let Some(level) = level {
            let grant = json!({ "grants": [{ "library": "family", "level": level }] });
            let granted = server.post(&format!("/api/v1/accounts/{id}"), &grant.to_string(), &with(&admin));
            assert_eq!(granted.status, 200, "{login}: {}", text(&granted));
        }
        (server.login(login, &password), id)
    };
    let (owner, _) = make("olga", Some("owner"));
    let (reader, _) = make("rita", Some("reader"));
    let (shown, shown_id) = make("sam", None);
    Accounts {
        admin,
        owner,
        reader,
        shown,
    }
    .with_album(server, &shown_id)
}

impl Accounts {
    /// An album holding the Williams photographs, shown to `shown`.
    fn with_album(self, server: &Server, shown_id: &str) -> Accounts {
        let ids = [
            named(server, &self.owner, "williams-2004.jpg"),
            named(server, &self.owner, "williams-2018.jpg"),
        ];
        for (name, args) in [
            ("album.create", json!({ "album_id": "crew", "title": "Crew" })),
            ("album.add", json!({ "album_id": "crew", "assets": ids })),
            ("album.share", json!({ "album_id": "crew", "shared": true })),
            (
                "album.grant",
                json!({ "album_id": "crew", "account_id": shown_id, "level": "reader" }),
            ),
        ] {
            let reply = send_op(server, &self.owner, name, args);
            assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
        }
        self
    }
}

/// Every face route, with `{asset}` for an asset and a box on it.
fn face_routes(asset: &str) -> Vec<String> {
    vec![
        "/api/v1/libraries/family/faces".into(),
        "/api/v1/libraries/family/people".into(),
        "/api/v1/libraries/family/faces/queue".into(),
        "/api/v1/libraries/family/assets?person=01JNOBODY00000000000000000".into(),
        "/api/v1/libraries/family/assets/ids?person=01JNOBODY00000000000000000".into(),
        format!("/t/{asset}/face?box=1000,1000,2000,2000&size=128"),
    ]
}

#[test]
fn an_account_an_album_is_only_shown_to_finds_no_face_route_and_no_faces_in_the_detail() {
    let cli = world();
    turned_on_without_a_helper(&cli);
    let empty = tempfile::tempdir().unwrap();
    let (server, _log) = Server::start_captured(&cli, &[], &[(DIR_ENV, empty.path().as_os_str())]);
    let who = accounts(&server);
    let asset = named(&server, &who.owner, "williams-2004.jpg");

    // One face named, so that the owner's detail has something to show.
    let person = "01JSUNITA0000000000000000";
    assert_eq!(
        send_op(
            &server,
            &who.owner,
            "person.create",
            json!({"person_id": person, "name": "Sunita"})
        )
        .status,
        200
    );
    let face = json!({"asset": asset, "box": [3000, 2500, 1500, 2500]});
    assert_eq!(
        send_op(
            &server,
            &who.owner,
            "face.assign",
            json!({"person_id": person, "faces": [face]})
        )
        .status,
        200
    );

    // The shown album's asset is there for them, without faces.
    let detail = get_ok(&server, &format!("/api/v1/assets/{asset}"), &who.shown);
    assert_eq!(detail["id"], asset);
    assert!(detail.get("faces").is_none(), "{detail}");
    for path in face_routes(&asset) {
        let reply = server.request(&path, &with(&who.shown));
        assert_eq!(reply.status, 404, "{path}: {}", text(&reply));
    }

    // A reader sees them all, and the face that was named.
    let detail = get_ok(&server, &format!("/api/v1/assets/{asset}"), &who.reader);
    assert_eq!(
        detail["faces"],
        json!([{"box": [3000, 2500, 1500, 2500], "person_id": person, "name": "Sunita", "state": "assigned"}])
    );
    for path in face_routes(&asset) {
        let reply = server.request(&path, &with(&who.reader));
        // No such person: a 404 that says so; the crop is there.
        let expected = if path.contains("person=") { 404 } else { 200 };
        assert_eq!(reply.status, expected, "{path}: {}", text(&reply));
    }
    let ids = get_ok(
        &server,
        &format!("/api/v1/libraries/family/assets/ids?person={person}"),
        &who.reader,
    );
    assert_eq!(ids["ids"], json!([asset]));
    let page = get_ok(
        &server,
        &format!("/api/v1/libraries/family/assets?person={person}"),
        &who.reader,
    );
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let people = get_ok(&server, "/api/v1/libraries/family/people", &who.reader);
    assert_eq!(
        people,
        json!({"people": [{"person_id": person, "name": "Sunita", "faces": 1,
                           "cover": {"asset": asset, "box": [3000, 2500, 1500, 2500]}}], "more": false})
    );

    // A face is a square JPEG of the size asked.
    let crop = server.request(
        &format!("/t/{asset}/face?box=3000,2500,1500,2500&size=128"),
        &with(&who.reader),
    );
    assert_eq!(crop.header("content-type"), Some("image/jpeg"));
    assert_eq!(jpeg_size(&crop.body), (128, 128));
    for bad in [
        "box=0,0,0,10&size=128",
        "box=1,2,3&size=128",
        "box=9000,0,2000,100&size=128",
        "box=0,0,100,100&size=95",
    ] {
        let reply = server.request(&format!("/t/{asset}/face?{bad}"), &with(&who.reader));
        assert_eq!(reply.status, 400, "{bad}: {}", text(&reply));
    }
}

#[test]
fn a_reader_cannot_change_faces_and_only_an_administrator_turns_them_on() {
    let cli = world();
    let empty = tempfile::tempdir().unwrap();
    let (server, _log) = Server::start_captured(&cli, &[], &[(DIR_ENV, empty.path().as_os_str())]);
    let who = accounts(&server);
    let person = json!({"person_id": "01JREADER0000000000000000", "name": "Nobody"});
    let reply = send_op(&server, &who.reader, "person.create", person);
    assert_eq!(reply.status, 403, "{}", text(&reply));
    for cookie in [&who.reader, &who.owner, &who.shown] {
        let reply = server.post("/api/admin/libraries/family/faces", r#"{"enabled": true}"#, &with(cookie));
        assert!([403, 404].contains(&reply.status), "{}", text(&reply));
    }

    // The ops route refuses the administrator's two operations, from anyone.
    for cookie in [&who.owner, &who.admin] {
        for (name, args) in [
            ("faces.enable", json!({"value": true})),
            ("faces.model", json!({"model": "edgeface"})),
        ] {
            let reply = send_op(&server, cookie, name, args);
            assert_eq!(reply.status, 400, "{name}: {}", text(&reply));
            assert!(text(&reply).contains("an administrator turns faces on"), "{}", text(&reply));
        }
    }

    // No helper here: no model can be used, each says why, and turning faces on is refused.
    let state = get_ok(&server, "/api/v1/libraries/family/faces", &who.owner);
    assert_eq!(state["enabled"], false);
    assert_eq!(state["model"], "sface");
    for model in state["models"].as_array().unwrap() {
        assert_eq!(model["available"], false, "{model}");
        assert!(model["reason"].as_str().is_some_and(|r| r.ends_with('.')), "{model}");
    }
    assert_eq!(state["models"][1]["personal_use_only"], true);
    assert_eq!(state["progress"], json!({"done": 0, "total": 0, "running": false}));
    let reply = server.post("/api/admin/libraries/family/faces", r#"{"enabled": true}"#, &with(&who.admin));
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert!(
        text(&reply).contains("faces cannot be turned on: the face helper"),
        "{}",
        text(&reply)
    );
    for bad in [r#"{"enabled": "yes"}"#, r#"{"model": "arcface"}"#, r#"{"enable": true}"#] {
        let reply = server.post("/api/admin/libraries/family/faces", bad, &with(&who.admin));
        assert_eq!(reply.status, 400, "{bad}: {}", text(&reply));
    }
    // Nothing was recorded.
    assert_eq!(
        get_ok(&server, "/api/v1/libraries/family/faces", &who.admin)["enabled"],
        false
    );
    let features = get_ok(&server, "/api/v1", "")["features"].clone();
    assert!(features.as_array().unwrap().contains(&json!("faces")), "{features}");
}

/// Asks `…/faces` until finding faces has ended for the model asked, with every photo looked at.
#[track_caller]
fn wait_for_finding(server: &Server, cookie: &str, model: &str) -> Value {
    let started = Instant::now();
    loop {
        let state = get_ok(server, "/api/v1/libraries/family/faces", cookie);
        let progress = &state["progress"];
        if state["model"] == model
            && progress["running"] == false
            && progress["total"].as_u64() > Some(0)
            && progress["done"] == progress["total"]
        {
            return state;
        }
        assert!(started.elapsed() < Duration::from_secs(300), "still finding faces: {state}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Asks the queue until `until` holds of it.
#[track_caller]
fn wait_for_queue(server: &Server, cookie: &str, until: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        let queue = get_ok(server, "/api/v1/libraries/family/faces/queue", cookie);
        if until(&queue) {
            return queue;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "the queue: {queue}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The faces of an asset's detail.
fn faces_of(server: &Server, cookie: &str, asset: &str) -> Vec<Value> {
    let detail = get_ok(server, &format!("/api/v1/assets/{asset}"), cookie);
    detail["faces"].as_array().cloned().unwrap_or_default()
}

#[test]
fn faces_are_found_in_the_background_and_one_answer_suggests_the_same_person_on_another_photo() {
    let Some(helper) = working_helper() else { return };
    let cli = world();
    let folder = helper_folder();
    let env: [(&str, &OsStr); 1] = [(DIR_ENV, folder.as_os_str())];
    let (server, log) = Server::start_captured(&cli, &[], &env);
    let who = accounts(&server);
    let w2004 = named(&server, &who.owner, "williams-2004.jpg");
    let w2018 = named(&server, &who.owner, "williams-2018.jpg");
    let crew = named(&server, &who.owner, "apollo11.jpg");

    // Off: no face in the detail, nothing found.
    assert!(
        get_ok(&server, &format!("/api/v1/assets/{w2004}"), &who.owner)
            .get("faces")
            .is_none()
    );
    let on = server.post("/api/admin/libraries/family/faces", r#"{"enabled": true}"#, &with(&who.admin));
    assert_eq!(on.status, 200, "{}", text(&on));
    assert_eq!(on.json()["enabled"], true);

    // Every image is looked at: the ten synthetic photos, the screenshot,
    // the HEIC-named still and the four photographs; not the video.
    let state = wait_for_finding(&server, &who.owner, "sface");
    assert_eq!(state["progress"]["total"], 16, "{state}");
    assert_eq!(state["counts"]["people"], 0);
    let crew_faces = faces_of(&server, &who.owner, &crew);
    assert_eq!(crew_faces.len(), 3, "{crew_faces:?}");
    assert!(crew_faces.iter().all(|f| f["state"] == "unknown"), "{crew_faces:?}");

    // Sunita Williams in 2004 is named, by the page's two requests.
    let first = faces_of(&server, &who.owner, &w2004);
    assert_eq!(first.len(), 1, "{first:?}");
    let person = "01JSUNITA0000000000000000";
    let create = send_op(
        &server,
        &who.owner,
        "person.create",
        json!({"person_id": person, "name": "Sunita"}),
    );
    assert_eq!(create.status, 200, "{}", text(&create));
    let face = json!({"asset": w2004, "box": first[0]["box"]});
    let assign = send_op(
        &server,
        &who.owner,
        "face.assign",
        json!({"person_id": person, "faces": [face]}),
    );
    assert_eq!(assign.status, 200, "{}", text(&assign));
    assert_eq!(faces_of(&server, &who.owner, &w2004)[0]["state"], "assigned");

    // Her 2018 photograph is suggested, in the queue and in its detail.
    let queue = wait_for_queue(&server, &who.reader, |q| !q["suggestions"].as_array().unwrap().is_empty());
    let suggestion = &queue["suggestions"][0];
    assert_eq!(suggestion["person_id"], person);
    assert_eq!(suggestion["name"], "Sunita");
    assert_eq!(suggestion["faces"].as_array().unwrap().len(), 1, "{queue}");
    let suggested = &suggestion["faces"][0];
    assert_eq!(suggested["asset"], w2018);
    assert!(suggested["similarity"].as_f64().unwrap() > 0.5, "{suggested}");
    let shown = faces_of(&server, &who.reader, &w2018);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (&shown[0]["state"], &shown[0]["name"]),
        (&json!("suggested"), &json!("Sunita"))
    );
    assert_eq!(queue["groups"], json!([]), "no three faces of one unknown person");
    assert_eq!(queue["unmatched"], json!([]));

    // Skipped: saved, and asked in the skipped list from then on; still suggested in its detail.
    let her_2018 = json!([{"asset": w2018, "box": suggested["box"]}]);
    let skip = |value: bool| send_op(&server, &who.owner, "face.skip", json!({"faces": her_2018, "value": value}));
    assert_eq!(skip(true).status, 200);
    let queue = get_ok(&server, "/api/v1/libraries/family/faces/queue", &who.reader);
    assert_eq!(queue["suggestions"], json!([]), "{queue}");
    assert_eq!(queue["skipped"]["suggestions"][0]["faces"][0]["asset"], w2018, "{queue}");
    assert_eq!(
        (&queue["counts"]["suggestions"], &queue["counts"]["skipped"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(faces_of(&server, &who.reader, &w2018)[0]["state"], "suggested");
    // Taken back, it is asked where it was.
    assert_eq!(skip(false).status, 200);
    let queue = get_ok(&server, "/api/v1/libraries/family/faces/queue", &who.reader);
    assert_eq!(queue["suggestions"][0]["faces"][0]["asset"], w2018, "{queue}");
    assert_eq!(queue["skipped"], json!({"suggestions": [], "groups": []}));
    assert_eq!(skip(true).status, 200);

    // Yes, right after another answer: the face leaves the queue at once, before the proposal is
    // made again, which is no sooner than `SOON` after the one the first answer brought. It was
    // skipped: the answer ends the skip.
    let again = json!({"person_id": person, "name": "Sunita"});
    assert_eq!(send_op(&server, &who.owner, "person.rename", again).status, 200);
    let yes = json!({"person_id": person, "faces": [{"asset": w2018, "box": suggested["box"]}]});
    assert_eq!(send_op(&server, &who.owner, "face.assign", yes).status, 200);
    let queue = get_ok(&server, "/api/v1/libraries/family/faces/queue", &who.owner);
    assert_eq!(queue["suggestions"], json!([]), "{queue}");
    // Every count reads 0 at once, in the queue and in the library's face state alike.
    let zero = json!({"people": 1, "suggestions": 0, "groups": 0, "few": 0, "skipped": 0, "unmatched": 0});
    assert_eq!(queue["counts"], zero, "{queue}");
    let state = get_ok(&server, "/api/v1/libraries/family/faces", &who.owner);
    assert_eq!(state["counts"], zero, "{state}");
    // The proposal is made again from the answer, and the queue says when it has been.
    let started = Instant::now();
    loop {
        let queue = get_ok(&server, "/api/v1/libraries/family/faces/queue", &who.owner);
        if queue["current"] == true {
            break;
        }
        assert_eq!(queue["current"], false, "{queue}");
        assert!(started.elapsed() < Duration::from_secs(10), "{queue}");
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("the answer was in the proposal {:?} after it was recorded", started.elapsed());
    // Its skip ended with the answer: taken back, the face is asked in the list of questions, not
    // among the skipped (which is why the page skips it again when it takes back an answer given
    // there).
    let clear = json!({"person_id": person, "faces": her_2018});
    assert_eq!(send_op(&server, &who.owner, "face.clear", clear).status, 200);
    let queue = wait_for_queue(&server, &who.owner, |q| {
        q["current"] == true && q["counts"]["suggestions"] == 1
    });
    assert_eq!(queue["counts"]["skipped"], 0, "{queue}");
    let yes = json!({"person_id": person, "faces": her_2018});
    assert_eq!(send_op(&server, &who.owner, "face.assign", yes).status, 200);

    // Her photographs, and the people list.
    let ids = get_ok(
        &server,
        &format!("/api/v1/libraries/family/assets/ids?person={person}"),
        &who.reader,
    );
    let mut listed: Vec<&str> = ids["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap()).collect();
    listed.sort();
    let mut hers = [w2004.as_str(), w2018.as_str()];
    hers.sort();
    assert_eq!(listed, hers);
    let people = get_ok(&server, "/api/v1/libraries/family/people", &who.reader);
    assert_eq!(people["people"][0]["faces"], 2, "{people}");
    let cover = &people["people"][0]["cover"];
    let crop = server.request(
        &format!(
            "/t/{}/face?box={}&size=160",
            cover["asset"].as_str().unwrap(),
            boxed(&cover["box"])
        ),
        &with(&who.reader),
    );
    assert_eq!(crop.status, 200);
    assert_eq!(jpeg_size(&crop.body), (160, 160));

    // In the trash, a photograph is no longer hers to list.
    assert_eq!(
        send_op(&server, &who.owner, "asset.trash", json!({"assets": [w2018]})).status,
        200
    );
    let ids = get_ok(
        &server,
        &format!("/api/v1/libraries/family/assets/ids?person={person}"),
        &who.reader,
    );
    assert_eq!(ids["ids"], json!([w2004]));
    assert_eq!(
        get_ok(&server, "/api/v1/libraries/family/people", &who.reader)["people"][0]["faces"],
        1
    );
    assert_eq!(
        send_op(&server, &who.owner, "asset.restore", json!({"assets": [w2018]})).status,
        200
    );
    // The photos listed again with nothing new to look at: finding, which stays on until the
    // proposal is made from every face found, does not stay on.
    let started = Instant::now();
    std::thread::sleep(Duration::from_millis(100));
    loop {
        let progress = get_ok(&server, "/api/v1/libraries/family/faces", &who.owner)["progress"].clone();
        if progress["running"] == false {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "finding stays on: {progress}");
        std::thread::sleep(Duration::from_millis(50));
    }

    // Another model: faces are found again under it, and the answers land on what it finds.
    let edgeface = helper
        .works()
        .unwrap()
        .version(fotela_media::faces::FaceModel::EdgeFace)
        .is_some();
    if edgeface {
        let changed = server.post(
            "/api/admin/libraries/family/faces",
            r#"{"model": "edgeface"}"#,
            &with(&who.admin),
        );
        assert_eq!(changed.status, 200, "{}", text(&changed));
        wait_for_finding(&server, &who.owner, "edgeface");
        for asset in [&w2004, &w2018] {
            let faces = faces_of(&server, &who.owner, asset);
            assert_eq!(faces.len(), 1, "{faces:?}");
            assert_eq!(
                (&faces[0]["state"], &faces[0]["person_id"]),
                (&json!("assigned"), &json!(person))
            );
        }
        let queue = wait_for_queue(&server, &who.owner, |q| q["unmatched"] == json!([]));
        assert_eq!(queue["suggestions"], json!([]), "{queue}");
    } else {
        let said = std::env::var("FOTELA_TEST_FACES").unwrap_or_default();
        assert!(
            !said
                .split(',')
                .any(|pair| matches!(pair, "included=works" | "edgeface=works")),
            "FOTELA_TEST_FACES says EdgeFace works, but the helper does not offer it"
        );
        eprintln!("EdgeFace: NOT TESTED (it is not offered by this helper)");
    }

    // A photo that comes by upload, which tells the faces nothing, is looked at all the same.
    let mut again = KNOWN_FACES[1].jpeg.to_vec();
    again.extend_from_slice(b"sent again");
    let mut headers = with(&who.owner);
    headers.push(("Fotela-Name", "again.jpg"));
    let sent = server.post_bytes("/api/v1/libraries/family/uploads", &again, &headers);
    assert_eq!(sent.status, 201, "{}", text(&sent));
    let uploaded = sent.json()["asset_id"].as_str().unwrap().to_owned();
    let started = Instant::now();
    loop {
        let progress = get_ok(&server, "/api/v1/libraries/family/faces", &who.owner)["progress"].clone();
        if progress == json!({"done": 17, "total": 17, "running": false}) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the upload is not looked at: {progress}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    // Finding is not done until the questions are made from every face found: her face on it is asked about.
    let queue = get_ok(&server, "/api/v1/libraries/family/faces/queue", &who.owner);
    assert_eq!(queue["suggestions"][0]["faces"][0]["asset"], uploaded.as_str(), "{queue}");

    // Off: the detail has no faces, and the names stay.
    let off = server.post(
        "/api/admin/libraries/family/faces",
        r#"{"enabled": false}"#,
        &with(&who.admin),
    );
    assert_eq!(off.status, 200, "{}", text(&off));
    assert!(
        get_ok(&server, &format!("/api/v1/assets/{w2004}"), &who.owner)
            .get("faces")
            .is_none()
    );
    assert_eq!(
        get_ok(&server, "/api/v1/libraries/family/people", &who.owner)["people"][0]["name"],
        "Sunita"
    );
    drop(server);
    let said = String::from_utf8_lossy(&log.finish()).into_owned();
    assert!(said.contains("faces: sface-"), "{said}");
}

fn boxed(b: &Value) -> String {
    b.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap().to_string())
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn the_command_line_finds_faces_says_how_far_it_came_and_clears_them() {
    let cli = world();
    let status = cli.run(&["faces", "status", "--library", "family", "--json"]).ok().json();
    assert_eq!(status["enabled"], false);
    assert_eq!(status["model"], "sface");
    assert_eq!(status["total"], 16);
    assert_eq!(cli.run(&["faces", "status", "--library", "nosuch"]).code, 2);
    let Some(_) = working_helper() else {
        let empty = tempfile::tempdir().unwrap();
        let run = cli.run_with(
            &["faces", "detect", "--library", "family"],
            &[(DIR_ENV, empty.path().as_os_str())],
        );
        assert_eq!(run.code, 2, "{}", run.stderr);
        return;
    };
    let folder = helper_folder();
    let env: [(&str, &OsStr); 1] = [(DIR_ENV, folder.as_os_str())];
    let detected = cli
        .run_with(&["faces", "detect", "--library", "family", "--json"], &env)
        .ok()
        .json();
    // Of the usual files only the four photographs decode; the rest are
    // tried again at the next run.
    let looked_at = detected["looked_at"].as_u64().unwrap();
    assert_eq!(looked_at + detected["unreadable"].as_u64().unwrap(), 16, "{detected}");
    assert_eq!(detected["done"], 16, "{detected}");
    assert_eq!(detected["faces"], 6, "the six faces of the four photographs: {detected}");
    let again = cli
        .run_with(&["faces", "detect", "--library", "family", "--json"], &env)
        .ok()
        .json();
    assert_eq!(again["looked_at"], 0, "kept: {again}");
    let status = cli
        .run_with(&["faces", "status", "--library", "family", "--json"], &env)
        .ok()
        .json();
    assert_eq!(
        (status["looked_at"].as_u64(), status["total"].as_u64()),
        (Some(looked_at), Some(16)),
        "{status}"
    );
    let cleared = cli.run(&["faces", "clear", "--library", "family", "--json"]).ok().json();
    assert_eq!(cleared["removed"].as_u64(), Some(looked_at), "{cleared}");
    let status = cli
        .run_with(&["faces", "status", "--library", "family", "--json"], &env)
        .ok()
        .json();
    assert_eq!(status["looked_at"], 0, "{status}");
}

/// install.sh links `fotela` into a folder on `PATH`; macOS then reports the
/// link as the executable, and the face helper and its models beside the real
/// file must still be found, by `faces status` as by `serve`.
#[cfg(unix)]
#[test]
fn a_fotela_started_through_a_symbolic_link_finds_the_face_helper_beside_the_real_file() {
    let real = std::path::Path::new(env!("CARGO_BIN_EXE_fotela"));
    if let Err(why) = helper_in(None, Some(real)).unwrap().works() {
        eprintln!("fotela-faces beside the fotela binary: NOT TESTED ({why})");
        return;
    }
    let cli = world();
    let link = cli.data().with_file_name("linked-fotela");
    std::os::unix::fs::symlink(real, &link).unwrap();
    let out = std::process::Command::new(&link)
        .args(["--json", "faces", "status", "--library", "family"])
        .env("FOTELA_DATA", cli.data())
        .env_remove(DIR_ENV)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status["model"], "sface", "{status}");
    assert!(status["version"].is_string(), "{status}");
}
