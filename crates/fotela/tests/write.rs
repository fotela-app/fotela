//! `POST /api/v1/libraries/<slug>/ops`: what the page changes, recorded through
//! the real binary.

use crate::common;
use common::*;

const OP_ID: &str = "01JDXM00000000000000000000";
const OPS: &str = "/api/v1/libraries/family/ops";

fn imported() -> Cli {
    let cli = Cli::new();
    cli.import().ok();
    cli
}

fn body(op_id: &str, op: &str, args: &str) -> String {
    format!("{{\"op_id\":\"{op_id}\",\"op\":\"{op}\",\"args\":{args}}}")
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

#[track_caller]
fn has_the_security_headers(reply: &Reply) {
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        assert_eq!(reply.header(name), Some(value), "{name} on a {} answer", reply.status);
    }
    let csp = reply.header("content-security-policy");
    assert!(
        csp.is_some_and(|p| p.starts_with("default-src 'none';") && p.contains("frame-ancestors 'none'")),
        "content-security-policy on a {} answer: {csp:?}",
        reply.status
    );
}

#[test]
fn an_operation_posted_to_the_server_is_recorded_and_survives_a_rebuild() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let reply = server.post(
            OPS,
            &body(OP_ID, "favorite.set", &format!("{{\"assets\":[\"{asset}\"],\"value\":true}}")),
            &[],
        );
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        has_the_security_headers(&reply);
        let answer = reply.json();
        assert_eq!(answer["seq"], 1);
        assert_eq!(answer["op_id"], OP_ID);
        assert_eq!(answer["duplicate"], false);
    }
    assert_eq!(journal_seq(&cli), 1);
    let journal = cli.data().join("meta/family/journal");
    let lines: Vec<String> = cli
        .files("meta/family/journal")
        .iter()
        .flat_map(|f| {
            std::fs::read_to_string(journal.join(f))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|l| l.contains(OP_ID))
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("\"actor\":\"web\""), "{}", lines[0]);
    let dump = dump_survives_a_rebuild(&cli);
    assert!(dump.contains(&asset), "{dump}");
}

#[test]
fn a_retried_request_is_recorded_once() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &format!("{{\"assets\":[\"{asset}\"],\"value\":true}}"));
        let first = server.post(OPS, &request, &[]);
        let second = server.post(OPS, &request, &[]);
        assert_eq!((first.status, second.status), (200, 200));
        let (first, second) = (first.json(), second.json());
        assert_eq!(first["seq"], second["seq"]);
        assert_eq!(first["duplicate"], false);
        assert_eq!(second["duplicate"], true);
    }
    assert_eq!(journal_seq(&cli), 1);
    dump_survives_a_rebuild(&cli);
}

#[test]
fn a_request_from_another_origin_is_refused_and_nothing_is_recorded() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &format!("{{\"assets\":[\"{asset}\"],\"value\":true}}"));
        let reply = server.post(OPS, &request, &[("Origin", "http://evil.example")]);
        assert_eq!(reply.status, 403);
        assert_eq!(reply.json()["error"], "this server only takes changes from its own page");
        has_the_security_headers(&reply);
        // No Origin at all is not this server's page either.
        assert_eq!(server.post(OPS, &request, &[("Origin", "")]).status, 403);
    }
    assert_eq!(journal_seq(&cli), 0);
}

#[test]
fn a_request_without_the_custom_header_is_refused() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &format!("{{\"assets\":[\"{asset}\"],\"value\":true}}"));
        let reply = server.post(OPS, &request, &[("X-Fotela-Request", "")]);
        assert_eq!(reply.status, 403);
        has_the_security_headers(&reply);
        assert_eq!(server.post(OPS, &request, &[("X-Fotela-Request", "0")]).status, 403);
    }
    assert_eq!(journal_seq(&cli), 0);
}

#[test]
fn a_request_that_is_not_json_is_refused() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &format!("{{\"assets\":[\"{asset}\"],\"value\":true}}"));
        let reply = server.post(OPS, &request, &[("Content-Type", "text/plain")]);
        assert_eq!(reply.status, 415);
        assert_eq!(reply.json()["error"], "send application/json");
        has_the_security_headers(&reply);
        // Parameters are allowed.
        let reply = server.post(OPS, &request, &[("Content-Type", "application/json; charset=utf-8")]);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    }
    assert_eq!(journal_seq(&cli), 1);
}

#[test]
fn what_is_not_an_operation_is_answered_400_and_nothing_is_recorded() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let tag = format!("{{\"assets\":[\"{asset}\"],\"tag\":\"x\"}}");
        let cases = [
            (OPS.to_owned(), "not json".to_owned()),
            (OPS.to_owned(), body(OP_ID, "no.such.op", "{}")),
            (
                OPS.to_owned(),
                format!("{{\"op_id\":\"{OP_ID}\",\"op\":\"tag.add\",\"args\":{tag},\"actor\":\"someone\"}}"),
            ),
            (
                OPS.to_owned(),
                body(
                    OP_ID,
                    "field.set",
                    &format!("{{\"asset\":\"{asset}\",\"name\":\"colour\",\"value\":\"red\"}}"),
                ),
            ),
            (
                OPS.to_owned(),
                body(OP_ID, "tag.add", "{\"assets\":[\"01JNOTANASSET000000000000\"],\"tag\":\"x\"}"),
            ),
            (OPS.to_owned(), body("abc", "tag.add", &tag)),
            ("/api/v1/libraries/nolib/ops".to_owned(), body(OP_ID, "tag.add", &tag)),
            (OPS.to_owned(), rating(&asset, "0")),
            (OPS.to_owned(), rating(&asset, "6")),
            (OPS.to_owned(), rating(&asset, "2.5")),
            (OPS.to_owned(), rating(&asset, "\"4\"")),
        ];
        for (path, request) in &cases {
            let reply = server.post(path, request, &[]);
            assert_eq!(
                reply.status,
                400,
                "{path} {request}: {}",
                String::from_utf8_lossy(&reply.body)
            );
            assert!(reply.json()["error"].as_str().is_some_and(|e| !e.is_empty()), "{request}");
            has_the_security_headers(&reply);
        }
        let unknown = server.post(OPS, &cases[1].1, &[]).json();
        assert_eq!(unknown["error"], "unknown operation \"no.such.op\"");
    }
    assert_eq!(journal_seq(&cli), 0);
}

/// `field.set` of a rating, the value as written.
fn rating(asset: &str, value: &str) -> String {
    body(
        OP_ID,
        "field.set",
        &format!("{{\"asset\":\"{asset}\",\"name\":\"rating\",\"value\":{value}}}"),
    )
}

#[test]
fn a_rating_posted_as_the_page_does_is_answered_until_cleared_and_survives_a_rebuild() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let detail = |server: &Server| {
        let reply = server.get(&format!("/api/v1/assets/{asset}"));
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        reply.json()
    };
    {
        let server = Server::start(&cli);
        let send = |op_id: &str, op: &str, args: serde_json::Value| {
            let reply = server.post(OPS, &body(op_id, op, &args.to_string()), &[]);
            assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        };
        assert!(detail(&server).get("rating").is_none());
        send(
            "01JDXM00000000000000000001",
            "field.set",
            serde_json::json!({ "asset": asset, "name": "rating", "value": 4 }),
        );
        assert_eq!(detail(&server)["rating"], 4);
        send(
            "01JDXM00000000000000000002",
            "field.clear",
            serde_json::json!({ "asset": asset, "name": "rating" }),
        );
        let cleared = detail(&server);
        assert!(cleared.get("rating").is_none(), "{cleared}");
        send(
            "01JDXM00000000000000000003",
            "field.set",
            serde_json::json!({ "asset": asset, "name": "rating", "value": 2 }),
        );
        assert_eq!(detail(&server)["rating"], 2);
    }
    assert_eq!(journal_seq(&cli), 3);
    dump_survives_a_rebuild(&cli);
    assert_eq!(detail(&Server::start(&cli))["rating"], 2, "after a restart");
    std::fs::remove_file(cli.data().join("db/index.db")).unwrap();
    assert_eq!(detail(&Server::start(&cli))["rating"], 2, "with the index deleted");
}

#[test]
fn a_purge_is_refused_and_the_files_stay() {
    let cli = imported();
    let sidecar = cli.files("meta/family/assets")[0].clone();
    let sidecar: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cli.data().join("meta/family/assets").join(sidecar)).unwrap()).unwrap();
    let asset = sidecar["asset_id"].as_str().unwrap().to_owned();
    let hashes: Vec<&str> = sidecar["blobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["content_hash"].as_str().unwrap())
        .collect();
    let originals = cli.files("originals");
    {
        let server = Server::start(&cli);
        let trash = server.post(
            OPS,
            &body(OP_ID, "asset.trash", &format!("{{\"assets\":[\"{asset}\"]}}")),
            &[],
        );
        assert_eq!(trash.status, 200, "{}", String::from_utf8_lossy(&trash.body));
        let purge = server.post(
            OPS,
            &body(
                "01JDXM00000000000000000001",
                "asset.purge",
                &serde_json::json!({ "asset": asset, "content_hashes": hashes }).to_string(),
            ),
            &[],
        );
        assert_eq!(purge.status, 400);
        assert_eq!(
            purge.json()["error"],
            "asset.purge is not accepted here; purge from the command line"
        );
    }
    assert_eq!(cli.files("originals"), originals);
    assert_eq!(journal_seq(&cli), 1);
}

#[test]
fn a_hundred_requests_at_once_get_consecutive_sequence_numbers() {
    const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    {
        let server = Server::start(&cli);
        let mut seqs: Vec<u64> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..100usize)
                .map(|i| {
                    let (server, asset) = (&server, &asset);
                    scope.spawn(move || {
                        let op_id = format!("{}{}{}", &OP_ID[..24], CROCKFORD[i / 32] as char, CROCKFORD[i % 32] as char);
                        let args = format!("{{\"assets\":[\"{asset}\"],\"tag\":\"t{i}\"}}");
                        let reply = server.post(OPS, &body(&op_id, "tag.add", &args), &[]);
                        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
                        reply.json()["seq"].as_u64().unwrap()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        seqs.sort();
        assert_eq!(seqs, (1..=100).collect::<Vec<u64>>());
    }
    assert_eq!(journal_seq(&cli), 100);
    dump_survives_a_rebuild(&cli);
}

#[test]
fn while_the_server_runs_verify_and_status_say_it_is_in_use() {
    let cli = imported();
    let _server = Server::start(&cli);
    for command in ["verify", "status"] {
        let run = cli.run(&[command]);
        assert_eq!(run.code, 2, "{command}: {}", run.stderr);
        assert!(run.stderr.contains("fotela serve"), "{command}: {}", run.stderr);
    }
}

/// Every file under `meta/`, with its bytes: what a refused request must not change.
fn meta_files(cli: &Cli) -> Vec<(String, Vec<u8>)> {
    let root = cli.data().join("meta");
    cli.files("meta")
        .into_iter()
        .map(|f| {
            let bytes = std::fs::read(root.join(&f)).unwrap();
            (f, bytes)
        })
        .collect()
}

fn favorite(asset: &str) -> String {
    format!("{{\"assets\":[\"{asset}\"],\"value\":true}}")
}

/// `OP_ID` with its last character replaced: a distinct valid ULID.
fn op_id(n: usize) -> String {
    const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    format!("{}{}", &OP_ID[..25], CROCKFORD[n] as char)
}

#[test]
fn only_an_origin_that_is_exactly_this_servers_own_is_taken() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let before = meta_files(&cli);
    {
        let server = Server::start(&cli);
        let port = server.addr.rsplit(':').next().unwrap().to_owned();
        let request = body(OP_ID, "favorite.set", &favorite(&asset));
        let refused = [
            "null".to_owned(),
            format!("http://127.0.0.1:{}", port.parse::<u16>().unwrap().wrapping_add(1)),
            "http://127.0.0.1".to_owned(),
            format!("https://127.0.0.1:{port}"),
            format!("http://127.0.0.1:{port}/"),
            format!("http://localhost.evil.example:{port}"),
            format!("http://evil.example/http://127.0.0.1:{port}"),
            format!(" http://127.0.0.1:{port}x"),
        ];
        for origin in &refused {
            let reply = server.post(OPS, &request, &[("Origin", origin)]);
            assert_eq!(reply.status, 403, "Origin {origin:?} was taken");
            has_the_security_headers(&reply);
        }
    }
    assert_eq!(meta_files(&cli), before, "a refused request changed meta/");
    {
        let server = Server::start(&cli);
        let port = server.addr.rsplit(':').next().unwrap().to_owned();
        let taken = [format!("http://localhost:{port}"), format!("HTTP://LocalHost:{port}")];
        for (n, origin) in taken.iter().enumerate() {
            let reply = server.post(
                OPS,
                &body(&op_id(n), "favorite.set", &favorite(&asset)),
                &[("Origin", origin)],
            );
            assert_eq!(
                reply.status,
                200,
                "Origin {origin:?}: {}",
                String::from_utf8_lossy(&reply.body)
            );
        }
    }
    assert_eq!(journal_seq(&cli), 2);
}

#[test]
fn a_request_carrying_its_origin_or_custom_header_twice_is_refused() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let before = meta_files(&cli);
    {
        let server = Server::start(&cli);
        let own = format!("http://{}", server.addr);
        let request = body(OP_ID, "favorite.set", &favorite(&asset));
        let cases: [&[(&str, &str)]; 4] = [
            &[("Origin", &own), ("Origin", "http://evil.example")],
            &[("Origin", "http://evil.example"), ("Origin", &own)],
            &[("X-Fotela-Request", "1"), ("X-Fotela-Request", "1")],
            &[("Content-Type", "application/json"), ("Content-Type", "text/plain")],
        ];
        for extra in cases {
            let reply = server.post(OPS, &request, extra);
            assert!([403, 415].contains(&reply.status), "{extra:?} gave {}", reply.status);
            has_the_security_headers(&reply);
        }
    }
    assert_eq!(meta_files(&cli), before);
}

#[test]
fn a_body_a_cross_site_form_can_send_is_refused_before_it_is_read() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let before = meta_files(&cli);
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &favorite(&asset));
        for content_type in [
            "",
            "text/plain",
            "text/plain; charset=utf-8",
            "application/x-www-form-urlencoded",
            "multipart/form-data; boundary=x",
            "application/jsonp",
            "application/json-seq",
            "text/json",
        ] {
            let reply = server.post(OPS, &request, &[("Content-Type", content_type)]);
            assert_eq!(reply.status, 415, "Content-Type {content_type:?}");
            has_the_security_headers(&reply);
        }
    }
    assert_eq!(meta_files(&cli), before);
}

#[test]
fn no_other_site_is_granted_cross_origin_access_by_a_preflight() {
    let cli = imported();
    let server = Server::start(&cli);
    let preflight = [
        ("Origin", "http://evil.example"),
        ("Access-Control-Request-Method", "POST"),
        ("Access-Control-Request-Headers", "x-fotela-request, content-type"),
    ];
    for path in [OPS, "/api/v1/libraries/family/timeline", "/api/v1/libraries"] {
        let reply = server.change("OPTIONS", path, "", &preflight);
        assert_eq!(reply.status, 403, "OPTIONS {path}");
        has_the_security_headers(&reply);
        // Even from the page itself there is nothing to grant.
        let own = server.change("OPTIONS", path, "", &[]);
        assert!(
            !(200..300).contains(&own.status),
            "OPTIONS {path} from the page: {}",
            own.status
        );
        for reply in [&reply, &own] {
            assert!(
                !reply.headers.iter().any(|(n, _)| n.starts_with("access-control-")),
                "{:?}",
                reply.headers
            );
        }
    }
}

#[test]
fn other_methods_on_the_routes_change_nothing() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let before = meta_files(&cli);
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &favorite(&asset));
        let original = format!("/o/{asset}");
        for method in ["PUT", "DELETE", "PATCH", "get", "post"] {
            for path in [
                OPS,
                "/api/v1/libraries/family/timeline",
                "/api/v1/libraries",
                original.as_str(),
                "/",
            ] {
                let other_site = server.change(method, path, &request, &[("Origin", "http://evil.example")]);
                assert_eq!(other_site.status, 403, "{method} {path} from another site");
                has_the_security_headers(&other_site);
                let page = server.change(method, path, &request, &[]);
                assert!(!(200..300).contains(&page.status), "{method} {path}: {}", page.status);
            }
        }
        // A method override header is not looked at.
        for (method, overridden) in [("GET", "POST"), ("POST", "GET")] {
            for name in ["X-HTTP-Method-Override", "X-HTTP-Method", "X-Method-Override"] {
                let reply = server.change(
                    method,
                    OPS,
                    &request,
                    &[(name, overridden), ("Origin", "http://evil.example")],
                );
                assert!(!(200..300).contains(&reply.status), "{method} with {name}: {overridden}");
            }
        }
        let get = server.request(OPS, &[("X-HTTP-Method-Override", "POST")]);
        assert_eq!(get.status, 405);
    }
    assert_eq!(meta_files(&cli), before);
}

#[test]
fn a_change_addressed_by_another_host_name_is_refused_with_the_security_headers() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let before = meta_files(&cli);
    {
        let server = Server::start(&cli);
        let request = body(OP_ID, "favorite.set", &favorite(&asset));
        let reply = server.post(OPS, &request, &[("Host", "evil.example")]);
        assert_eq!(reply.status, 403);
        assert_eq!(reply.json()["error"], "this server only answers on localhost");
        has_the_security_headers(&reply);
        has_the_security_headers(&server.request("/", &[("Host", "evil.example")]));
    }
    assert_eq!(meta_files(&cli), before);
}

#[test]
fn a_body_that_is_not_an_operation_object_is_answered_400_and_nothing_is_recorded() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let before = meta_files(&cli);
    {
        let server = Server::start(&cli);
        let args = favorite(&asset);
        let cases = [
            String::new(),
            "[]".to_owned(),
            "\"favorite.set\"".to_owned(),
            "null".to_owned(),
            format!("{{\"op\":\"favorite.set\",\"args\":{args}}}"),
            format!("{{\"op_id\":7,\"op\":\"favorite.set\",\"args\":{args}}}"),
            format!("{{\"op_id\":\"{OP_ID}\",\"args\":{args}}}"),
            format!("{{\"op_id\":\"{OP_ID}\",\"op\":[\"favorite.set\"],\"args\":{args}}}"),
            format!("{{\"op_id\":\"{OP_ID}\",\"op\":\"favorite.set\"}}"),
            format!("{{\"op_id\":\"{OP_ID}\",\"op\":\"favorite.set\",\"args\":[{args}]}}"),
            body(OP_ID, "favorite.set", "{}"),
            body(OP_ID, "favorite.set", &format!("{{\"assets\":\"{asset}\",\"value\":true}}")),
            body(OP_ID, "tag.add", &format!("{{\"assets\":[\"{asset}\"],\"tag\":\"\"}}")),
            body(OP_ID, "asset.purge", "{}"),
            body(OP_ID, "ASSET.PURGE", &format!("{{\"asset\":\"{asset}\"}}")),
            body(OP_ID, "asset.purge ", &format!("{{\"asset\":\"{asset}\"}}")),
            format!("{{\"op_id\":\"{OP_ID}\",\"op\":\"favorite.set\",\"args\":{args}"),
            "\u{feff}{}".to_owned(),
        ];
        for request in &cases {
            let reply = server.post(OPS, request, &[]);
            assert_eq!(reply.status, 400, "{request}: {}", String::from_utf8_lossy(&reply.body));
            assert!(reply.json()["error"].as_str().is_some_and(|e| !e.is_empty()), "{request}");
            has_the_security_headers(&reply);
        }
        // Still serving.
        assert_eq!(server.get("/api/v1/libraries").status, 200);
    }
    assert_eq!(meta_files(&cli), before);
}

#[test]
fn odd_but_well_formed_operations_are_answered_and_the_server_keeps_running() {
    let cli = imported();
    let asset = cli.assets()[0].0.clone();
    let mut server = Server::start(&cli);
    let long = "x".repeat(1024 * 1024);
    let many = vec![format!("\"{asset}\""); 30_000].join(",");
    let cases = [
        (
            "tag.add",
            format!("{{\"assets\":[\"{asset}\",\"{asset}\"],\"tag\":\"twice\"}}"),
        ),
        ("tag.add", "{\"assets\":[],\"tag\":\"none\"}".to_owned()),
        ("tag.add", format!("{{\"assets\":[{many}],\"tag\":\"many\"}}")),
        ("tag.remove", format!("{{\"assets\":[\"{asset}\"],\"tag\":\"never added\"}}")),
        ("favorite.set", "{\"assets\":[],\"value\":true}".to_owned()),
        ("asset.restore", format!("{{\"assets\":[\"{asset}\"]}}")),
        ("asset.trash", format!("{{\"assets\":[\"{asset}\",\"{asset}\"]}}")),
        ("asset.trash", format!("{{\"assets\":[\"{asset}\"]}}")),
        ("asset.restore", format!("{{\"assets\":[\"{asset}\"]}}")),
        (
            "field.set",
            format!("{{\"asset\":\"{asset}\",\"name\":\"description\",\"value\":null}}"),
        ),
        (
            "field.set",
            format!("{{\"asset\":\"{asset}\",\"name\":\"description\",\"value\":7}}"),
        ),
        (
            "field.set",
            format!("{{\"asset\":\"{asset}\",\"name\":\"description\",\"value\":{{}}}}"),
        ),
        (
            "field.set",
            format!("{{\"asset\":\"{asset}\",\"name\":\"description\",\"value\":\"{long}\"}}"),
        ),
        ("field.clear", format!("{{\"asset\":\"{asset}\",\"name\":\"description\"}}")),
        ("album.create", "{\"album_id\":\"a\",\"title\":\"A\"}".to_owned()),
        ("album.create", "{\"album_id\":\"a\",\"title\":\"A again\"}".to_owned()),
        (
            "album.add",
            format!("{{\"album_id\":\"a\",\"assets\":[\"{asset}\",\"{asset}\"]}}"),
        ),
        ("album.add", format!("{{\"album_id\":\"nope\",\"assets\":[\"{asset}\"]}}")),
        ("album.delete", "{\"album_id\":\"a\"}".to_owned()),
        ("album.delete", "{\"album_id\":\"a\"}".to_owned()),
    ];
    for (n, (op, args)) in cases.iter().enumerate() {
        let reply = server.post(OPS, &body(&op_id(n), op, args), &[]);
        assert!(
            [200, 400].contains(&reply.status),
            "{op}: {} {}",
            reply.status,
            String::from_utf8_lossy(&reply.body[..reply.body.len().min(300)])
        );
    }
    // A fail-stop would have ended the process 200 ms after its answer.
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(server.child.try_wait().unwrap().is_none(), "the server exited");
    assert_eq!(server.get("/api/v1/libraries").status, 200);
    drop(server);
    cli.run(&["verify"]).ok();
    dump_survives_a_rebuild(&cli);
}

#[test]
fn a_second_server_on_the_same_directory_is_told_it_is_in_use() {
    let cli = imported();
    let _server = Server::start(&cli);
    let run = cli.run(&["serve", "--port", "0"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("in use"), "{}", run.stderr);
}

#[test]
fn a_server_that_rebuilds_its_index_at_start_still_announces_itself_as_json() {
    let cli = imported();
    for f in cli.files("db") {
        std::fs::remove_file(cli.data().join("db").join(f)).unwrap();
    }
    let server = Server::start(&cli);
    let asset = cli.assets()[0].0.clone();
    let reply = server.post(OPS, &body(OP_ID, "favorite.set", &favorite(&asset)), &[]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}
