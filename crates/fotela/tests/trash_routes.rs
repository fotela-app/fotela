//! Reading the trash over HTTP: the list, the thumbnails of what is in it, and who may see either.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};

fn password(login: &str) -> String {
    format!("{login}'s long password")
}

/// Create an account with grants as the administrator does; returns its device token.
fn member(server: &Server, anna: &str, login: &str, grants: Value) -> String {
    let body = json!({ "login": login, "name": login, "role": "member", "password": password(login) });
    let created = server.post("/api/v1/accounts", &body.to_string(), &[("Cookie", anna)]);
    assert_eq!(created.status, 201, "{}", String::from_utf8_lossy(&created.body));
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let granted = server.post(
        &format!("/api/v1/accounts/{id}"),
        &json!({ "grants": grants }).to_string(),
        &[("Cookie", anna)],
    );
    assert_eq!(granted.status, 200, "{}", String::from_utf8_lossy(&granted.body));
    server.device_login(login, &password(login), "phone").0
}

struct World {
    // Kept for as long as the server runs.
    _cli: Cli,
    server: Server,
    anna: String,
    ben: String,
    cleo: String,
}

impl World {
    fn new() -> Self {
        let cli = Cli::new();
        for (name, label) in [("a.jpg", "first"), ("b.jpg", "second")] {
            let spec = JpegSpec {
                date_time_original: Some("2022:05:06 07:08:09"),
                payload: label.as_bytes(),
                ..Default::default()
            };
            cli.write(&format!("real/{name}"), &photo_jpeg(&spec, 64, 32));
        }
        cli.import().ok();
        let server = Server::start(&cli);
        let anna = server.setup("anna", "Anna", &password("anna"));
        let ben = member(&server, &anna, "ben", json!([{ "library": "family", "level": "reader" }]));
        let cleo = member(&server, &anna, "cleo", json!([]));
        World {
            _cli: cli,
            server,
            anna,
            ben: format!("Bearer {ben}"),
            cleo: format!("Bearer {cleo}"),
        }
    }

    fn get(&self, path: &str, who: &str) -> Reply {
        self.server.request(path, &[("Authorization", who)])
    }

    fn id_of(&self, name: &str) -> String {
        let mut found = Vec::new();
        for undated in [0, 1] {
            let path = format!("/api/v1/libraries/family/timeline?limit=100&undated={undated}");
            let timeline = self.server.request(&path, &[("Cookie", &self.anna)]).json();
            for item in timeline["items"].as_array().unwrap() {
                if item["name"] == name {
                    found.push(item["id"].as_str().unwrap().to_owned());
                }
            }
        }
        assert_eq!(found.len(), 1, "{name}");
        found.remove(0)
    }

    fn trash(&self, ids: &[&str], op_id: &str) {
        let body = json!({ "op_id": op_id, "op": "asset.trash", "args": { "assets": ids } });
        let reply = self
            .server
            .post("/api/v1/libraries/family/ops", &body.to_string(), &[("Cookie", &self.anna)]);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    }
}

#[test]
fn a_reader_lists_the_trash_and_sees_a_thumbnail_of_what_is_in_it() {
    let w = World::new();
    let shot = w.id_of("a.jpg");
    let before = w.get(&format!("/t/{shot}/256"), &w.ben);
    assert_eq!(before.status, 200);
    let etag = before.header("etag").unwrap().to_owned();
    let version = before
        .header("etag")
        .unwrap()
        .trim_matches('"')
        .rsplit_once('-')
        .unwrap()
        .0
        .to_owned();

    w.trash(&[&shot], "01JDXN00000000000000000701");
    let listed = w.get("/api/v1/libraries/family/trash", &w.ben);
    assert_eq!(listed.status, 200, "{}", String::from_utf8_lossy(&listed.body));
    assert_eq!(listed.header("cache-control"), Some("no-store"));
    let body = listed.json();
    assert_eq!(body["more"], false);
    assert!(body.get("next").is_none());
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{body}");
    assert_eq!(items[0]["id"], shot.as_str());
    assert_eq!(items[0]["name"], "a.jpg");
    let (at, until) = (
        items[0]["trashed_at"].as_str().unwrap(),
        items[0]["kept_until"].as_str().unwrap(),
    );
    let seconds = |t: &str| fotela_protocol::Timestamp::parse(t).unwrap().unix_seconds();
    assert_eq!(seconds(until) - seconds(at), 30 * 86_400);

    let libraries = w.get("/api/v1/libraries", &w.ben).json();
    assert_eq!(libraries["libraries"][0]["trashed"], 1);

    for path in [
        format!("/t/{shot}/256?trash=1"),
        // Whatever `v` says, a thing that may be purged is revalidated.
        format!("/t/{shot}/256?trash=1&v={version}"),
    ] {
        let thumb = w.get(&path, &w.ben);
        assert_eq!(thumb.status, 200, "{path}");
        assert_eq!(thumb.header("cache-control"), Some("private, no-cache"), "{path}");
        assert_eq!(thumb.header("etag"), Some(etag.as_str()), "{path}");
    }
}

#[test]
fn the_trash_comes_in_pages_that_together_list_every_asset_once() {
    let w = World::new();
    let ids: Vec<String> = ["a.jpg", "b.jpg"].iter().map(|n| w.id_of(n)).collect();
    w.trash(&[&ids[0]], "01JDXN00000000000000000702");
    w.trash(&[&ids[1]], "01JDXN00000000000000000703");
    let mut seen = Vec::new();
    let mut path = "/api/v1/libraries/family/trash?limit=1".to_owned();
    loop {
        let page = w.get(&path, &w.ben).json();
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{page}");
        seen.push(items[0]["id"].as_str().unwrap().to_owned());
        if page["more"] == false {
            assert!(page.get("next").is_none());
            break;
        }
        path = format!(
            "/api/v1/libraries/family/trash?limit=1&after={}",
            page["next"].as_str().unwrap()
        );
    }
    seen.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(seen, expected);
    assert_eq!(w.get("/api/v1/libraries/family/trash?after=nonsense", &w.ben).status, 400);
}

#[test]
fn a_member_without_a_grant_gets_the_answer_for_what_does_not_exist_from_the_trash_and_its_thumbnails() {
    let w = World::new();
    let shot = w.id_of("a.jpg");
    w.trash(&[&shot], "01JDXN00000000000000000704");
    let refused = w.get("/api/v1/libraries/nowhere/trash", &w.cleo);
    assert_eq!(refused.status, 404);
    let list = w.get("/api/v1/libraries/family/trash", &w.cleo);
    assert_eq!((list.status, &list.body), (refused.status, &refused.body));
    let absent = w.get("/t/NOSUCHASSET/256?trash=1", &w.cleo);
    assert_eq!(absent.status, 404);
    let thumb = w.get(&format!("/t/{shot}/256?trash=1"), &w.cleo);
    assert_eq!((thumb.status, &thumb.body), (absent.status, &absent.body));
}

#[test]
fn what_is_in_the_trash_has_no_thumbnail_or_original_without_asking_and_a_timeline_asset_has_none_with_trash_asked() {
    let w = World::new();
    let shot = w.id_of("a.jpg");
    let kept = w.id_of("b.jpg");
    w.trash(&[&shot], "01JDXN00000000000000000705");
    assert_eq!(w.get(&format!("/t/{shot}/256"), &w.ben).status, 404);
    assert_eq!(w.get(&format!("/t/{shot}/256?trash=0"), &w.ben).status, 404);
    assert_eq!(w.get(&format!("/o/{shot}"), &w.ben).status, 404);
    assert_eq!(w.get(&format!("/t/{shot}/256?trash=1"), &w.ben).status, 200);
    assert_eq!(w.get(&format!("/t/{kept}/256?trash=1"), &w.ben).status, 404);
}
