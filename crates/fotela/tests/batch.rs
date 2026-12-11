//! `POST /api/v1/libraries/<slug>/batch`: one operation on many assets, recorded through the
//! real binary.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;

const OPS: &str = "/api/v1/libraries/family/ops";
const BATCH: &str = "/api/v1/libraries/family/batch";
const GONE: &str = "01JDXM0000000000000000ZZZZ";

fn imported() -> Cli {
    let cli = Cli::new();
    cli.import().ok();
    cli
}

fn body(op_id: &str, op: &str, args: Value) -> String {
    json!({ "op_id": op_id, "op": op, "args": args }).to_string()
}

fn op_id(n: u32) -> String {
    format!("01JDXM0000000000000000{n:04}")
}

fn journal_seq(cli: &Cli) -> u64 {
    cli.run(&["status", "--json"]).ok().json()["libraries"][0]["journal_seq"]
        .as_u64()
        .unwrap()
}

/// The dump, which must not change when the index is rebuilt from the truth.
#[track_caller]
fn dump_survives_a_rebuild(cli: &Cli) -> String {
    let before = cli.run(&["debug", "dump"]).ok().stdout;
    cli.run(&["rebuild"]).ok();
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, before);
    before
}

fn ids(cli: &Cli, n: usize) -> Vec<String> {
    let all: Vec<String> = cli.assets().into_iter().map(|(id, _)| id).collect();
    assert!(all.len() >= n, "{all:?}");
    all[..n].to_vec()
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[test]
fn a_batch_records_one_operation_and_names_what_is_gone() {
    let cli = imported();
    let three = ids(&cli, 3);
    let mut assets: Vec<String> = three.clone();
    assets.push(GONE.to_owned());
    {
        let server = Server::start(&cli);
        let reply = server.post(
            BATCH,
            &body(&op_id(1), "favorite.set", json!({ "assets": assets, "value": true })),
            &[],
        );
        assert_eq!(reply.status, 200, "{}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let answer = reply.json();
        assert_eq!(answer["left_out"], json!([GONE]));
        assert_eq!(answer["seq"], 1);
        assert_eq!(answer["duplicate"], false);
        for id in &three {
            let asset = server.get(&format!("/api/v1/assets/{id}")).json();
            assert_eq!(asset["favorite"], true, "{id}");
        }
    }
    assert_eq!(journal_seq(&cli), 1);
    dump_survives_a_rebuild(&cli);
}

#[test]
fn a_batch_sent_again_records_nothing_more() {
    let cli = imported();
    let assets = ids(&cli, 3);
    {
        let server = Server::start(&cli);
        let request = body(&op_id(1), "favorite.set", json!({ "assets": assets, "value": true }));
        let first = server.post(BATCH, &request, &[]);
        let second = server.post(BATCH, &request, &[]);
        assert_eq!((first.status, second.status), (200, 200));
        let (first, second) = (first.json(), second.json());
        assert_eq!(first["duplicate"], false);
        assert_eq!(second["duplicate"], true);
        assert_eq!(first["seq"], second["seq"]);
    }
    assert_eq!(journal_seq(&cli), 1);
    dump_survives_a_rebuild(&cli);
}

#[test]
fn a_batch_whose_assets_are_all_gone_records_nothing() {
    let cli = imported();
    {
        let server = Server::start(&cli);
        let reply = server.post(
            BATCH,
            &body(&op_id(1), "favorite.set", json!({ "assets": [GONE], "value": true })),
            &[],
        );
        assert_eq!(reply.status, 200, "{}", text(&reply));
        let answer = reply.json();
        assert!(answer.get("seq").is_none(), "{answer}");
        assert_eq!(answer["left_out"], json!([GONE]));
    }
    assert_eq!(journal_seq(&cli), 0);
}

#[test]
fn what_is_not_a_list_operation_is_refused_by_the_batch_route() {
    let cli = imported();
    let asset = ids(&cli, 1)[0].clone();
    let many: Vec<String> = (0..1001).map(|n| format!("01JDXM{n:020}")).collect();
    {
        let server = Server::start(&cli);
        let refused = [
            body(
                &op_id(1),
                "field.set",
                json!({ "asset": asset, "name": "title", "value": "T" }),
            ),
            body(&op_id(2), "album.create", json!({ "album_id": "A1", "title": "One" })),
            body(&op_id(3), "asset.purge", json!({ "assets": [asset] })),
            body(&op_id(4), "nonsense", json!({ "assets": [asset] })),
            body(&op_id(5), "favorite.set", json!({ "assets": [], "value": true })),
            body(&op_id(6), "favorite.set", json!({ "assets": many, "value": true })),
            body("x", "favorite.set", json!({ "assets": [asset], "value": true })),
        ];
        for request in refused {
            let reply = server.post(BATCH, &request, &[]);
            let shown: String = request.chars().take(80).collect();
            assert_eq!(reply.status, 400, "{shown}: {}", text(&reply));
        }
    }
    assert_eq!(journal_seq(&cli), 0);
}

#[test]
fn a_batch_into_an_album_the_library_does_not_have_is_refused() {
    let cli = imported();
    let assets = ids(&cli, 2);
    {
        let server = Server::start(&cli);
        let reply = server.post(
            BATCH,
            &body(&op_id(1), "album.add", json!({ "album_id": "nosuch", "assets": assets })),
            &[],
        );
        assert_eq!(reply.status, 400, "{}", text(&reply));
    }
    assert_eq!(journal_seq(&cli), 0);
}

#[test]
fn the_operations_route_still_refuses_a_missing_asset() {
    let cli = imported();
    let mut assets = ids(&cli, 3);
    assets.push(GONE.to_owned());
    {
        let server = Server::start(&cli);
        let reply = server.post(
            OPS,
            &body(&op_id(1), "favorite.set", json!({ "assets": assets, "value": true })),
            &[],
        );
        assert_eq!(reply.status, 400, "{}", text(&reply));
    }
    assert_eq!(journal_seq(&cli), 0);
}

fn picture(n: u32) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some(&format!(
            "2021:{:02}:{:02} 10:{:02}:{:02}",
            1 + n % 12,
            1 + n % 28,
            n / 60 % 60,
            n % 60
        )),
        payload: format!("five thousand {n}").as_bytes(),
        ..Default::default()
    })
}

#[test]
fn five_thousand_assets_are_changed_in_five_chunks_once_however_often_one_is_sent() {
    let cli = Cli::new();
    for n in 0..5000 {
        cli.write(&format!("bulk/b{}/bulk_{n}.jpg", n % 7), &picture(n));
    }
    let src = cli.src();
    let imported = cli.run_with(
        &["import", src.to_str().unwrap(), "--library", "family"],
        &[("FOTELA_DEBUG_TUNING", OsStr::new("batch_files=256,durable=0"))],
    );
    imported.ok();
    let before = journal_seq(&cli);
    {
        let server = Server::start(&cli);
        let mut bulk: Vec<String> = Vec::new();
        let mut after = String::new();
        loop {
            let page = server
                .get(&format!("/api/v1/libraries/family/timeline?limit=500{after}"))
                .json();
            for item in page["items"].as_array().unwrap() {
                if item["name"].as_str().unwrap().starts_with("bulk_") {
                    bulk.push(item["id"].as_str().unwrap().to_owned());
                }
            }
            match page["next"].as_str() {
                Some(next) => after = format!("&after={next}"),
                None => break,
            }
        }
        assert_eq!(bulk.len(), 5000);
        let chunks: Vec<String> = bulk
            .chunks(1000)
            .enumerate()
            .map(|(i, c)| {
                body(
                    &op_id(i as u32 + 1),
                    "tag.add",
                    json!({ "assets": c, "tag": "five thousand" }),
                )
            })
            .collect();
        assert_eq!(chunks.len(), 5);
        let mut during = 0;
        std::thread::scope(|scope| {
            let sender = scope.spawn(|| {
                for (i, chunk) in chunks.iter().enumerate() {
                    let reply = server.post(BATCH, chunk, &[]);
                    assert_eq!(reply.status, 200, "chunk {i}: {}", text(&reply));
                    if i == 2 {
                        let again = server.post(BATCH, chunk, &[]);
                        assert_eq!(again.status, 200, "{}", text(&again));
                        assert_eq!(again.json()["duplicate"], true);
                    }
                }
            });
            while !sender.is_finished() {
                let reply = server.get("/api/v1/libraries/family/timeline");
                assert_eq!(reply.status, 200, "{}", text(&reply));
                during += 1;
            }
            sender.join().unwrap();
        });
        assert!(during > 0);
        let tagged = server.get("/api/v1/libraries/family/assets/ids?tag=five%20thousand");
        assert_eq!(tagged.status, 200, "{}", text(&tagged));
        let mut got: Vec<String> = tagged.json()["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        got.sort();
        bulk.sort();
        assert_eq!(got, bulk);
    }
    assert_eq!(journal_seq(&cli), before + 5);
}
