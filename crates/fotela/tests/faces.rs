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
    for bad in [
        r#"{"enabled": "yes"}"#,
        // The model is the server's, not a library's.
        r#"{"enabled": false, "model": "sface"}"#,
        r#"{"enable": true}"#,
        "{}",
    ] {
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
fn faces_are_found_in_the_background_and_naming_one_gives_the_person_their_other_photo() {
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

    // Her 2018 photograph is hers without a question.
    let hers = |order: &str| {
        get_ok(
            &server,
            &format!("/api/v1/libraries/family/assets?person={person}{order}"),
            &who.reader,
        )
    };
    let wait_for_hers = |wanted: &[&str]| {
        let started = Instant::now();
        loop {
            let page = hers("");
            let mut ids: Vec<&str> = page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap())
                .collect();
            ids.sort();
            let mut wanted = wanted.to_vec();
            wanted.sort();
            if ids == wanted {
                return page;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "{page}");
            std::thread::sleep(Duration::from_millis(25));
        }
    };
    let page = wait_for_hers(&[&w2004, &w2018]);
    let theirs = |id: &str| page["items"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap()["person_faces"].clone();
    assert_eq!(theirs(&w2004), json!([{"box": first[0]["box"], "named": true}]));
    assert_eq!(theirs(&w2018)[0]["named"], false);
    let suggested = theirs(&w2018)[0].clone();
    let unsure = hers("&order=unsure");
    assert_eq!(
        unsure["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &i["id"])
            .collect::<Vec<_>>(),
        [&json!(w2018), &json!(w2004)],
        "the one fotela matched comes before the one somebody named"
    );
    let first_page = hers("&order=unsure&limit=1");
    let next = format!("&order=unsure&limit=1&after={}", first_page["next"].as_str().unwrap());
    assert_eq!(hers(&next)["items"][0]["id"], w2004.as_str());
    let refused = |query: &str| {
        server
            .request(&format!("/api/v1/libraries/family/{query}"), &with(&who.reader))
            .status
    };
    assert_eq!(refused(&format!("assets?person={person}&order=best")), 400);
    assert_eq!(refused("assets?favorite=1&order=unsure"), 400);
    assert_eq!(refused(&format!("assets/ids?person={person}&order=unsure")), 400);
    let queue = wait_for_queue(&server, &who.reader, |q| q["current"] == true);
    assert_eq!(queue["suggestions"], json!([]), "{queue}");
    assert_eq!(queue["counts"]["suggestions"], 0);
    let shown = faces_of(&server, &who.reader, &w2018);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (&shown[0]["state"], &shown[0]["name"], &shown[0]["matched"]),
        (&json!("suggested"), &json!("Sunita"), &json!(true))
    );
    // Named by nobody, it is not the cover.
    let people = get_ok(&server, "/api/v1/libraries/family/people", &who.reader);
    assert_eq!(
        (&people["people"][0]["faces"], &people["people"][0]["cover"]["asset"]),
        (&json!(2), &json!(w2004))
    );

    // Not her: gone at once, and still once the faces are compared again; taken back, it is hers again.
    let it = json!({"person_id": person, "faces": [{"asset": w2018, "box": suggested["box"]}]});
    assert_eq!(send_op(&server, &who.owner, "face.reject", it.clone()).status, 200);
    assert_eq!(hers("")["items"].as_array().unwrap().len(), 1);
    assert_eq!(faces_of(&server, &who.reader, &w2018)[0]["state"], "unknown");
    wait_for_queue(&server, &who.owner, |q| q["current"] == true);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(hers("")["items"].as_array().unwrap().len(), 1);
    assert_eq!(send_op(&server, &who.owner, "face.clear", it).status, 200);
    assert_eq!(hers("")["items"].as_array().unwrap().len(), 2, "at once");
    let queue = wait_for_queue(&server, &who.owner, |q| q["current"] == true);
    assert_eq!(queue["groups"], json!([]), "no three faces of one unknown person");
    assert_eq!(queue["unmatched"], json!([]));

    // Skipped: saved, asked in the skipped list from then on, and not hers; still suggested in its detail.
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
    let shown = faces_of(&server, &who.reader, &w2018);
    assert_eq!(
        (&shown[0]["state"], shown[0].get("matched")),
        (&json!("suggested"), None),
        "{shown:?}"
    );
    assert_eq!(hers("")["items"].as_array().unwrap().len(), 1);
    // Taken back, it is hers.
    assert_eq!(skip(false).status, 200);
    wait_for_hers(&[&w2004, &w2018]);
    let queue = get_ok(&server, "/api/v1/libraries/family/faces/queue", &who.reader);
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
    // Its skip ended with the answer: taken back, the face is hers as matched, and not among the
    // skipped (which is why the page skips it again when it takes back an answer given there).
    let clear = json!({"person_id": person, "faces": her_2018});
    assert_eq!(send_op(&server, &who.owner, "face.clear", clear).status, 200);
    let queue = wait_for_queue(&server, &who.owner, |q| q["current"] == true);
    wait_for_hers(&[&w2004, &w2018]);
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
        let changed = server.post("/api/admin/faces/model", r#"{"model": "edgeface"}"#, &with(&who.admin));
        assert_eq!(changed.status, 200, "{}", text(&changed));
        assert_eq!(changed.json()["model"], "edgeface", "{}", text(&changed));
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
    // Her face on it is hers, as matched.
    let page = wait_for_hers(&[&w2004, &w2018, &uploaded]);
    assert_eq!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["person_faces"][0]["named"] == false)
            .count(),
        1,
        "{page}"
    );

    // Off: the detail has no faces, and the names stay.
    let off = server.post(
        "/api/admin/libraries/family/faces",
        r#"{"enabled": false}"#,
        &with(&who.admin),
    );
    assert_eq!(off.status, 200, "{}", text(&off));
    // What fotela matched goes with it; what somebody said stays.
    wait_for_hers(&[&w2004, &w2018]);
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

/// A folder with the helper, the detector and SFace, as a release has them, and `EdgeFace`'s file
/// where a download puts it in the data directory of `cli`. `None`: NOT TESTED, one is not here.
fn released_with_a_download(cli: &Cli) -> Option<tempfile::TempDir> {
    use fotela_media::faces::{DETECTOR_FILE, FaceModel};
    let helper = working_helper()?;
    if !helper.has(FaceModel::EdgeFace) {
        let said = std::env::var("FOTELA_TEST_FACES").unwrap_or_default();
        assert!(!said.contains("included=works"), "FOTELA_TEST_FACES says EdgeFace is here");
        eprintln!("EdgeFace: NOT TESTED (its file is not here)");
        return None;
    }
    let put = |from: PathBuf, to: PathBuf| {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::hard_link(&from, &to)
            .or_else(|_| std::fs::copy(&from, &to).map(|_| ()))
            .unwrap();
    };
    let dir = tempfile::tempdir().unwrap();
    let program = helper.program();
    put(program.to_owned(), dir.path().join(program.file_name().unwrap()));
    let models = dir.path().join(helper.models().file_name().unwrap());
    for file in [DETECTOR_FILE, FaceModel::SFace.file()] {
        put(helper.models().join(file), models.join(file));
    }
    let file = FaceModel::EdgeFace.file();
    put(helper.models().join(file), cli.data().join("db/face-models").join(file));
    Some(dir)
}

/// A library with one face named Sunita and, once it is matched, her other photo: her id, both photos.
fn sunita_matched(cli: &Cli, env: &[(&str, &OsStr)]) -> (&'static str, String, String) {
    let (server, _log) = Server::start_captured(cli, &[], env);
    let who = accounts(&server);
    let w2004 = named(&server, &who.owner, "williams-2004.jpg");
    let w2018 = named(&server, &who.owner, "williams-2018.jpg");
    let on = server.post("/api/admin/libraries/family/faces", r#"{"enabled": true}"#, &with(&who.admin));
    assert_eq!(on.status, 200, "{}", text(&on));
    wait_for_finding(&server, &who.owner, "sface");
    let person = "01JSUNITA0000000000000000";
    let create = json!({"person_id": person, "name": "Sunita"});
    assert_eq!(send_op(&server, &who.owner, "person.create", create).status, 200);
    let face = json!({"asset": w2004, "box": faces_of(&server, &who.owner, &w2004)[0]["box"]});
    let assign = json!({"person_id": person, "faces": [face]});
    assert_eq!(send_op(&server, &who.owner, "face.assign", assign).status, 200);
    wait_for_two(&server, &who.owner);
    (person, w2004, w2018)
}

/// How many photos the one person has.
fn photos_of_her(server: &Server, owner: &str) -> u64 {
    let people = get_ok(server, "/api/v1/libraries/family/people", owner);
    people["people"][0]["faces"].as_u64().unwrap()
}

fn wait_for_two(server: &Server, owner: &str) {
    let started = Instant::now();
    while photos_of_her(server, owner) != 2 {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "{}",
            photos_of_her(server, owner)
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn matches_are_there_at_once_after_a_restart_come_back_in_a_rebuilt_index_and_go_with_their_person() {
    if working_helper().is_none() {
        return;
    }
    let cli = world();
    let folder = helper_folder();
    let env: [(&str, &OsStr); 1] = [(DIR_ENV, folder.as_os_str())];
    let (person, _, w2018) = sunita_matched(&cli, &env);

    // At once, before any face is compared again: they are in the index.
    let (server, _log) = Server::start_captured(&cli, &[], &env);
    let owner = server.login("olga", "olga-password-1");
    assert_eq!(photos_of_her(&server, &owner), 2);
    drop(server);

    // With no helper nothing is compared, and nobody leaves.
    let empty = tempfile::tempdir().unwrap();
    let (server, _log) = Server::start_captured(&cli, &[], &[(DIR_ENV, empty.path().as_os_str())]);
    let owner = server.login("olga", "olga-password-1");
    let started = Instant::now();
    let reason = loop {
        let now = get_ok(&server, "/api/v1/libraries/family/faces", &owner);
        let reason = &now["models"][0]["reason"];
        if !reason.is_null() {
            break reason.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(60), "{now}");
        std::thread::sleep(Duration::from_millis(25));
    };
    // Long enough for the worker's next round to have taken them, if it did.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(photos_of_her(&server, &owner), 2, "{reason}");
    drop(server);

    cli.run(&["rebuild"]).ok();
    let (server, _log) = Server::start_captured(&cli, &[], &env);
    let owner = server.login("olga", "olga-password-1");
    wait_for_two(&server, &owner);
    let gone = json!({"person_id": person});
    assert_eq!(send_op(&server, &owner, "person.delete", gone).status, 200);
    assert_eq!(faces_of(&server, &owner, &w2018)[0]["state"], "unknown");
}

#[cfg(unix)]
#[test]
fn a_server_that_is_look_only_matches_faces_again_after_its_index_was_rebuilt() {
    if working_helper().is_none() {
        return;
    }
    let cli = world();
    let folder = helper_folder();
    let env: [(&str, &OsStr); 1] = [(DIR_ENV, folder.as_os_str())];
    let (person, w2004, _) = sunita_matched(&cli, &env);
    cli.run(&["rebuild"]).ok();
    let config = cli.data().join("config.toml");
    let kept = std::fs::read_to_string(&config).unwrap_or_default();
    let socket = cli.dir.path().join("op.sock");
    std::fs::write(
        &config,
        format!("{kept}\n[operator]\nsocket = {socket:?}\nlook_only = true\n"),
    )
    .unwrap();
    let (server, _log) = Server::start_captured(&cli, &[], &env);
    let owner = server.login("olga", "olga-password-1");
    wait_for_two(&server, &owner);
    let face = json!({"asset": w2004, "box": faces_of(&server, &owner, &w2004)[0]["box"]});
    let no = json!({"person_id": person, "faces": [face]});
    assert_eq!(send_op(&server, &owner, "face.reject", no).status, 503);
}

#[test]
fn a_downloaded_model_is_used_after_a_restart_by_the_server_and_the_command_line_and_deleting_it_keeps_names() {
    let cli = world();
    let Some(folder) = released_with_a_download(&cli) else {
        return;
    };
    let env: [(&str, &OsStr); 1] = [(DIR_ENV, folder.path().as_os_str())];
    // What a restart during another download left.
    let part = cli.data().join("db/face-models/edgeface_base.onnx.part");
    std::fs::write(&part, b"half").unwrap();
    // The model was chosen before: recorded as the page's route records it.
    cli.run(&["debug", "op", "--library", "family", "faces.model", r#"{"model":"edgeface"}"#])
        .ok();
    let status = cli.run_with(&["faces", "status", "--library", "family", "--json"], &env);
    let status = status.ok().json();
    assert!(
        status["version"].as_str().is_some_and(|v| v.starts_with("edgeface-")),
        "{status}"
    );
    let (server, log) = Server::start_captured(&cli, &[], &env);
    let who = accounts(&server);
    let started = Instant::now();
    let state = loop {
        let state = get_ok(&server, "/api/admin/faces", &who.admin);
        if state["checking"] == false {
            break state;
        }
        assert!(started.elapsed() < Duration::from_secs(120), "{state}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(!part.exists());
    let edgeface = &state["models"][1];
    assert_eq!(
        (&edgeface["available"], &edgeface["ships"], &edgeface["removable"]),
        (&json!(true), &json!(false), &json!(false)),
        "{state}"
    );
    let choose = |model: &str| {
        server.post(
            "/api/admin/faces/model",
            &json!({ "model": model }).to_string(),
            &with(&who.admin),
        )
    };
    let on = server.post("/api/admin/libraries/family/faces", r#"{"enabled": true}"#, &with(&who.admin));
    assert_eq!(on.status, 200, "{}", text(&on));
    wait_for_finding(&server, &who.owner, "edgeface");
    let w2004 = named(&server, &who.owner, "williams-2004.jpg");
    let person = "01JSUNITA0000000000000000";
    let made = send_op(
        &server,
        &who.owner,
        "person.create",
        json!({ "person_id": person, "name": "Sunita" }),
    );
    assert_eq!(made.status, 200, "{}", text(&made));
    let face = json!({ "asset": w2004, "box": faces_of(&server, &who.owner, &w2004)[0]["box"] });
    let named_her = send_op(
        &server,
        &who.owner,
        "face.assign",
        json!({ "person_id": person, "faces": [face] }),
    );
    assert_eq!(named_her.status, 200, "{}", text(&named_her));

    let refused = server.post("/api/admin/faces/models/remove", r#"{"model":"edgeface"}"#, &with(&who.admin));
    assert_eq!(refused.status, 400, "in use: {}", text(&refused));
    assert_eq!(choose("sface").status, 200);
    let removed = server.post("/api/admin/faces/models/remove", r#"{"model":"edgeface"}"#, &with(&who.admin));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert!(!cli.data().join("db/face-models/edgeface_base.onnx").exists());
    wait_for_finding(&server, &who.owner, "sface");
    let faces = faces_of(&server, &who.owner, &w2004);
    assert_eq!(
        (&faces[0]["state"], &faces[0]["person_id"]),
        (&json!("assigned"), &json!(person))
    );
    let people = get_ok(&server, "/api/v1/libraries/family/people", &who.owner);
    assert_eq!(
        (&people["people"][0]["name"], &people["people"][0]["faces"]),
        (&json!("Sunita"), &json!(2)),
        "the photo somebody named her on, and the one matched to her"
    );
    drop(server);
    let said = String::from_utf8_lossy(&log.finish()).into_owned();
    assert!(said.contains("faces: edgeface was deleted"), "{said}");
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

// ---- A person in photos can be a family member (OpenSpec change `family-and-friends`) -----------

/// An account of the given grant on `family` (none: no grant); its cookie and its id.
fn account_with(server: &Server, admin: &str, login: &str, level: Option<&str>) -> (String, String) {
    let password = format!("{login}-password-1");
    let body = json!({ "login": login, "name": login, "role": "member", "password": password });
    let created = server.post("/api/v1/accounts", &body.to_string(), &with(admin));
    assert_eq!(created.status, 201, "{login}: {}", text(&created));
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    if let Some(level) = level {
        let grant = json!({ "grants": [{ "library": "family", "level": level }] });
        let granted = server.post(&format!("/api/v1/accounts/{id}"), &grant.to_string(), &with(admin));
        assert_eq!(granted.status, 200, "{login}: {}", text(&granted));
    }
    (server.login(login, &password), id)
}

/// A member without an account, made by whoever holds `cookie`; its id.
#[track_caller]
fn new_member(server: &Server, cookie: &str, name: &str) -> String {
    let reply = server.post("/api/v1/family/members", &json!({ "name": name }).to_string(), &with(cookie));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["member"]["member_id"].as_str().unwrap().to_owned()
}

/// The member the account of `cookie` has, made by a fact with "me" when there is none.
#[track_caller]
fn own_member(server: &Server, cookie: &str) -> String {
    let other = new_member(server, cookie, "Placeholder");
    let body = json!({ "kind": "friend", "a": "me", "b": other });
    let said = server.post("/api/v1/family/relations", &body.to_string(), &with(cookie));
    assert_eq!(said.status, 200, "{}", text(&said));
    let me = said.json()["me"].as_str().unwrap().to_owned();
    let gone = server.post(&format!("/api/v1/family/members/{other}/remove"), "{}", &with(cookie));
    assert_eq!(gone.status, 200, "{}", text(&gone));
    me
}

fn op_in(server: &Server, cookie: &str, slug: &str, name: &str, args: Value) -> Reply {
    server.post(&format!("/api/v1/libraries/{slug}/ops"), &op(name, args), &with(cookie))
}

#[track_caller]
fn done_in(server: &Server, cookie: &str, slug: &str, name: &str, args: Value) {
    let reply = op_in(server, cookie, slug, name, args);
    assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
}

/// The people of `slug` as `cookie` reads them, the one with `person_id`.
#[track_caller]
fn person_in(server: &Server, cookie: &str, slug: &str, person_id: &str) -> Option<Value> {
    let people = get_ok(server, &format!("/api/v1/libraries/{slug}/people"), cookie);
    people["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["person_id"] == person_id)
        .cloned()
}

/// A served `family` with faces on and no helper, the four accounts of `accounts` and a second library, `pets`.
fn kin() -> (Cli, Server, Accounts) {
    let cli = world();
    turned_on_without_a_helper(&cli);
    let empty = tempfile::tempdir().unwrap();
    let (server, _log) = Server::start_captured(&cli, &[], &[(DIR_ENV, empty.path().as_os_str())]);
    std::mem::forget(empty);
    let who = accounts(&server);
    let made = server.post("/api/admin/libraries", r#"{"slug": "pets"}"#, &with(&who.admin));
    assert_eq!(made.status, 201, "{}", text(&made));
    (cli, server, who)
}

#[test]
fn the_same_human_in_two_libraries_is_one_member_and_merging_deleting_and_rebuilding_keep_the_links() {
    let (cli, server, who) = kin();
    let member = new_member(&server, &who.admin, "Sunita");
    let (here, there, other) = (
        "01JKINPERSON000000000000A1",
        "01JKINPERSON000000000000B1",
        "01JKINPERSON000000000000A2",
    );
    done_in(
        &server,
        &who.owner,
        "family",
        "person.create",
        json!({"person_id": here, "name": "Sunita W"}),
    );
    done_in(
        &server,
        &who.owner,
        "family",
        "person.create",
        json!({"person_id": other, "name": "Someone"}),
    );
    done_in(
        &server,
        &who.admin,
        "pets",
        "person.create",
        json!({"person_id": there, "name": "Sunita"}),
    );
    assert!(
        person_in(&server, &who.owner, "family", here)
            .unwrap()
            .get("member")
            .is_none()
    );

    // A reader sends a link: refused, and nothing is written.
    let refused = op_in(
        &server,
        &who.reader,
        "family",
        "person.link",
        json!({"person_id": here, "member_id": member}),
    );
    assert_eq!(refused.status, 403, "{}", text(&refused));
    assert!(
        person_in(&server, &who.owner, "family", here)
            .unwrap()
            .get("member")
            .is_none()
    );
    // A member that does not exist is refused too.
    let ghost = op_in(
        &server,
        &who.owner,
        "family",
        "person.link",
        json!({"person_id": here, "member_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ"}),
    );
    assert_eq!(
        (ghost.status, text(&ghost).contains("no such member")),
        (400, true),
        "{}",
        text(&ghost)
    );

    // The same human in both libraries.
    done_in(
        &server,
        &who.owner,
        "family",
        "person.link",
        json!({"person_id": here, "member_id": member}),
    );
    done_in(
        &server,
        &who.admin,
        "pets",
        "person.link",
        json!({"person_id": there, "member_id": member}),
    );
    let expected = json!({"member_id": member, "name": "Sunita", "has_account": false});
    for (cookie, slug, person) in [(&who.reader, "family", here), (&who.admin, "pets", there)] {
        assert_eq!(person_in(&server, cookie, slug, person).unwrap()["member"], expected);
    }

    // Merging a linked person into one without a link: the survivor has the link.
    done_in(
        &server,
        &who.owner,
        "family",
        "person.merge",
        json!({"person_id": here, "into": other}),
    );
    assert!(person_in(&server, &who.owner, "family", here).is_none());
    assert_eq!(person_in(&server, &who.owner, "family", other).unwrap()["member"], expected);
    // Taking the link back, and linking again.
    done_in(&server, &who.owner, "family", "person.unlink", json!({"person_id": other}));
    assert!(
        person_in(&server, &who.owner, "family", other)
            .unwrap()
            .get("member")
            .is_none()
    );
    done_in(
        &server,
        &who.owner,
        "family",
        "person.link",
        json!({"person_id": other, "member_id": member}),
    );

    // Deleting a linked person leaves the member, and the other library's link.
    done_in(&server, &who.owner, "family", "person.delete", json!({"person_id": other}));
    assert!(person_in(&server, &who.owner, "family", other).is_none());
    let family = get_ok(&server, "/api/v1/family", &who.admin);
    assert!(
        family["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["member_id"] == member.as_str())
    );
    assert_eq!(person_in(&server, &who.admin, "pets", there).unwrap()["member"], expected);

    // The index is a cache: lost, it is made again from the journal with every link.
    done_in(
        &server,
        &who.owner,
        "family",
        "person.create",
        json!({"person_id": here, "name": "Again"}),
    );
    done_in(
        &server,
        &who.owner,
        "family",
        "person.link",
        json!({"person_id": here, "member_id": member}),
    );
    drop(server);
    cli.run(&["rebuild"]).ok();
    let empty = tempfile::tempdir().unwrap();
    let (server, _log) = Server::start_captured(&cli, &[], &[(DIR_ENV, empty.path().as_os_str())]);
    let admin = server.login("anna", "anna-password-1");
    assert_eq!(person_in(&server, &admin, "pets", there).unwrap()["member"], expected);
    assert_eq!(person_in(&server, &admin, "family", here).unwrap()["member"], expected);
    assert!(person_in(&server, &admin, "family", other).is_none());
}

#[test]
fn a_person_whose_member_keeps_their_name_is_renamed_only_by_that_member_or_an_administrator() {
    let (_cli, server, who) = kin();
    let (wes, _) = account_with(&server, &who.admin, "wes", Some("writer"));
    let mine = own_member(&server, &who.owner);
    let person = "01JKINPERSON000000000000R1";
    done_in(
        &server,
        &who.owner,
        "family",
        "person.create",
        json!({"person_id": person, "name": "Olga"}),
    );
    done_in(
        &server,
        &who.owner,
        "family",
        "person.link",
        json!({"person_id": person, "member_id": mine}),
    );
    let name = |cookie: &str| person_in(&server, cookie, "family", person).unwrap()["name"].clone();

    // Not yet reserved: any writer renames.
    done_in(
        &server,
        &wes,
        "family",
        "person.rename",
        json!({"person_id": person, "name": "Olga O"}),
    );
    let reserved = server.post(
        &format!("/api/v1/family/members/{mine}"),
        &json!({"rename_self": true}).to_string(),
        &with(&who.owner),
    );
    assert_eq!(reserved.status, 200, "{}", text(&reserved));

    let refused = op_in(
        &server,
        &wes,
        "family",
        "person.rename",
        json!({"person_id": person, "name": "Someone else"}),
    );
    assert_eq!(refused.status, 403, "{}", text(&refused));
    assert_eq!(name(&wes), "Olga O");
    // The same refusal inside a batch.
    let batch = server.post(
        "/api/v1/libraries/family/ops/batch",
        &op("person.rename", json!({"person_id": person, "name": "Someone else"})),
        &with(&wes),
    );
    assert_ne!(batch.status, 200, "{}", text(&batch));
    assert_eq!(name(&wes), "Olga O");

    // Still naming faces: accepted.
    let asset = named(&server, &who.owner, "williams-2004.jpg");
    let face = json!({"asset": asset, "box": [3000, 2500, 1500, 2500]});
    done_in(
        &server,
        &wes,
        "family",
        "face.assign",
        json!({"person_id": person, "faces": [face]}),
    );

    // Themselves and an administrator rename.
    done_in(
        &server,
        &who.owner,
        "family",
        "person.rename",
        json!({"person_id": person, "name": "Olga Own"}),
    );
    assert_eq!(name(&wes), "Olga Own");
    done_in(
        &server,
        &who.admin,
        "family",
        "person.rename",
        json!({"person_id": person, "name": "Olga Admin"}),
    );
    assert_eq!(name(&wes), "Olga Admin");
}

#[test]
fn a_members_picture_is_served_to_whoever_reads_the_member_and_the_photo_it_is_cut_from_is_not() {
    let (_cli, server, who) = kin();
    let (zed, zed_id) = account_with(&server, &who.admin, "zed", None);
    let (stranger, _) = account_with(&server, &who.admin, "quin", None);
    let member = new_member(&server, &who.admin, "Neil");
    let asset = named(&server, &who.owner, "apollo11.jpg");
    let boxed = [3000, 2500, 1500, 2500];
    let libraries = get_ok(&server, "/api/v1/libraries", &who.admin);
    let library_id = libraries["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["slug"] == "family")
        .unwrap()["library_id"]
        .clone();
    let person = "01JKINPERSON000000000000P1";
    done_in(
        &server,
        &who.owner,
        "family",
        "person.create",
        json!({"person_id": person, "name": "Neil"}),
    );
    done_in(
        &server,
        &who.owner,
        "family",
        "person.link",
        json!({"person_id": person, "member_id": member}),
    );
    let set = json!({"picture": {"library_id": library_id, "asset_id": asset, "box": boxed}});
    let path = format!("/api/v1/members/{member}/picture");
    let shown = server.post(
        &format!("/api/v1/family/members/{member}"),
        &set.to_string(),
        &with(&who.admin),
    );
    assert_eq!(shown.status, 200, "{}", text(&shown));

    // The face is not yet assigned to the person: no picture.
    assert_eq!(server.request(&path, &with(&who.admin)).status, 404);
    let face = json!({"asset": asset, "box": boxed});
    done_in(
        &server,
        &who.owner,
        "family",
        "face.assign",
        json!({"person_id": person, "faces": [face]}),
    );

    // zed is a friend of the member and has no grant on the library.
    let mine = own_member(&server, &zed);
    let fact = json!({"kind": "friend", "a": mine, "b": member});
    let said = server.post("/api/v1/family/relations", &fact.to_string(), &with(&zed));
    assert_eq!(said.status, 200, "{}", text(&said));
    assert!(!zed_id.is_empty());

    for cookie in [&zed, &who.admin, &who.reader] {
        let picture = server.request(&path, &with(cookie));
        assert_eq!(picture.status, 200, "{}", text(&picture));
        assert_eq!(picture.header("content-type"), Some("image/jpeg"));
        assert_eq!(picture.header("cache-control"), Some("private, no-store"));
        assert!(picture.body.starts_with(&[0xFF, 0xD8]), "a JPEG");
        let (w, h) = jpeg_size(&picture.body);
        assert_eq!((w, h), (160, 160));
    }
    let big = server.request(&format!("{path}?size=320"), &with(&zed));
    assert_eq!(jpeg_size(&big.body), (320, 320));
    assert_eq!(server.request(&format!("{path}?size=50"), &with(&zed)).status, 400);

    // Nothing else of the library comes with it: the photo and its face route answer 404.
    for url in [
        format!("/api/v1/assets/{asset}"),
        format!("/t/{asset}/face?box=3000,2500,1500,2500&size=128"),
    ] {
        assert_eq!(server.request(&url, &with(&zed)).status, 404, "{url}");
    }
    assert_eq!(server.request("/api/v1/libraries/family/people", &with(&zed)).status, 404);

    // Someone who may not read the member, and someone who is not logged in.
    assert_eq!(server.request(&path, &with(&stranger)).status, 404);
    assert_eq!(server.request(&path, &[]).status, 401);
    // A member without a picture.
    let none = new_member(&server, &who.admin, "Buzz");
    assert_eq!(
        server
            .request(&format!("/api/v1/members/{none}/picture"), &with(&who.admin))
            .status,
        404
    );

    // Once the face is no longer the person's, or the person no longer the member's, there is no picture.
    done_in(&server, &who.owner, "family", "person.unlink", json!({"person_id": person}));
    for cookie in [&zed, &who.admin] {
        assert_eq!(server.request(&path, &with(cookie)).status, 404);
    }
}
