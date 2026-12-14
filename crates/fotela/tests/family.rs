//! What the `family` specification promises of the routes (OpenSpec change `family-and-friends`),
//! asked of the real binary from the outside: members with and without an account, facts said
//! once, who may change what, and who reads which part of the family.

use crate::common;
use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;

const ANNA: &str = "anna's long password";
const BEN: &str = "ben's long password";
const CLEO: &str = "cleo's long password";
const DAN: &str = "dan's long password";

/// Cheap hashes, and nobody delayed or locked out.
const QUIET: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                     login_delay_after=1000,login_lock_after=1000";

/// An id no member has.
const GHOST: &str = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";

/// A data directory with the administrator `anna` and the members `ben`, `cleo` and `dan`.
fn household() -> Cli {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
        .ok();
    cli
}

fn served(cli: &Cli) -> Server {
    Server::start_listening(
        cli,
        &["--listen", "127.0.0.1:0"],
        &[("FOTELA_DEBUG_TUNING", OsStr::new(QUIET))],
    )
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    vec![("Cookie", cookie)]
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn family_file(cli: &Cli) -> Vec<u8> {
    std::fs::read(cli.data().join("meta/system/family.json")).unwrap_or_default()
}

/// Make a member account through the administrator's route; its account id.
fn account(server: &Server, anna: &str, login: &str, password: &str) -> String {
    let body = json!({ "login": login, "name": login, "role": "member", "password": password });
    let made = server.post("/api/v1/accounts", &body.to_string(), &with(anna));
    assert_eq!(made.status, 201, "making {login}: {}", text(&made));
    made.json()["account"]["account_id"].as_str().unwrap().to_owned()
}

/// A server with anna and the cookies of ben, cleo and dan.
fn four() -> (Cli, Server, String, String, String, String) {
    let cli = household();
    let server = served(&cli);
    let anna = server.login("anna", ANNA);
    for (login, password) in [("ben", BEN), ("cleo", CLEO), ("dan", DAN)] {
        account(&server, &anna, login, password);
    }
    let (ben, cleo, dan) = (server.login("ben", BEN), server.login("cleo", CLEO), server.login("dan", DAN));
    (cli, server, anna, ben, cleo, dan)
}

#[track_caller]
fn read_family(server: &Server, cookie: &str) -> Value {
    let reply = server.request("/api/v1/family", &with(cookie));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    reply.json()
}

/// A member without an account, made by whoever holds `cookie`; its id.
#[track_caller]
fn new_member(server: &Server, cookie: &str, body: Value) -> String {
    let reply = server.post("/api/v1/family/members", &body.to_string(), &with(cookie));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["member"]["member_id"].as_str().unwrap().to_owned()
}

fn fact(server: &Server, cookie: &str, kind: &str, a: &str, b: &str, remove: bool) -> Reply {
    let body = json!({ "kind": kind, "a": a, "b": b, "remove": remove });
    server.post("/api/v1/family/relations", &body.to_string(), &with(cookie))
}

/// The member the account of `cookie` has, made by saying a fact with "me" when there is none.
#[track_caller]
fn own_member(server: &Server, cookie: &str) -> String {
    let known = read_family(server, cookie)["me"].as_str().map(str::to_owned);
    known.unwrap_or_else(|| {
        // A fact with "me" makes the own member; a placeholder to say it with is taken away again.
        let other = new_member(server, cookie, json!({ "name": "Placeholder" }));
        let said = fact(server, cookie, "friend", "me", &other, false);
        assert_eq!(said.status, 200, "{}", text(&said));
        let me = read_family(server, cookie)["me"].as_str().unwrap().to_owned();
        let gone = server.post(&format!("/api/v1/family/members/{other}/remove"), "{}", &with(cookie));
        assert_eq!(gone.status, 200, "{}", text(&gone));
        me
    })
}

fn member_in<'a>(family: &'a Value, id: &str) -> &'a Value {
    family["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["member_id"] == id)
        .unwrap_or_else(|| panic!("{id} is not in {family}"))
}

fn ids(family: &Value) -> Vec<String> {
    let mut ids: Vec<String> = family["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["member_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

// ---- A family member may have no account ------------------------------------------------------

#[test]
fn a_child_without_an_account_is_made_and_takes_part_in_relations() {
    let (_cli, server, _anna, ben, _cleo, _dan) = four();
    let made = server.post(
        "/api/v1/family/members",
        &json!({ "name": "Kit", "gender": "female" }).to_string(),
        &with(&ben),
    );
    assert_eq!(made.status, 200, "{}", text(&made));
    assert_eq!(made.header("cache-control"), Some("no-store"));
    let kit = made.json()["member"].clone();
    assert_eq!(kit["name"], "Kit");
    assert_eq!(kit["has_account"], false);
    assert_eq!(kit["gender"], "female");
    let kit = kit["member_id"].as_str().unwrap().to_owned();

    let said = fact(&server, &ben, "parent", "me", &kit, false);
    assert_eq!(said.status, 200, "{}", text(&said));
    let family = read_family(&server, &ben);
    let me = family["me"].as_str().unwrap().to_owned();
    assert_eq!(member_in(&family, &kit)["relation"], "child");
    assert_eq!(family["relations"], json!([{ "kind": "parent", "a": me, "b": kit }]));
    assert_eq!(said.json(), family, "the answer to a fact is the family as it reads now");
}

#[test]
fn a_members_name_follows_its_account_and_the_member_stays_when_the_account_is_removed() {
    let (cli, server, anna, ben, _cleo, _dan) = four();
    let kit = new_member(&server, &ben, json!({ "name": "Kit" }));
    assert_eq!(fact(&server, &ben, "parent", "me", &kit, false).status, 200);
    let me = read_family(&server, &ben)["me"].as_str().unwrap().to_owned();

    let listed = server.request("/api/v1/accounts", &with(&anna)).json();
    let ben_id = listed["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == "ben")
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let renamed = server.post(
        &format!("/api/v1/accounts/{ben_id}"),
        &json!({ "name": "Benedict" }).to_string(),
        &with(&anna),
    );
    assert_eq!(renamed.status, 200, "{}", text(&renamed));
    let family = read_family(&server, &ben);
    assert_eq!(member_in(&family, &me)["name"], "Benedict");
    assert_eq!(member_in(&family, &me)["has_account"], true);

    let removed = server.post(&format!("/api/v1/accounts/{ben_id}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let family = read_family(&server, &anna);
    assert_eq!(member_in(&family, &me)["name"], "Benedict");
    assert_eq!(member_in(&family, &me)["has_account"], false);
    assert_eq!(family["relations"], json!([{ "kind": "parent", "a": me, "b": kit }]));
    drop(cli);
}

#[test]
fn a_member_with_an_account_names_its_account_and_one_without_does_not() {
    let (_cli, server, anna, ben, _cleo, _dan) = four();
    let kit = new_member(&server, &ben, json!({ "name": "Kit" }));
    assert_eq!(fact(&server, &ben, "parent", "me", &kit, false).status, 200);
    let me = read_family(&server, &ben)["me"].as_str().unwrap().to_owned();
    let listed = server.request("/api/v1/accounts", &with(&anna)).json();
    let ben_id = listed["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == "ben")
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let family = read_family(&server, &anna);
    assert_eq!(member_in(&family, &me)["account_id"], ben_id.as_str());
    assert!(member_in(&family, &kit).get("account_id").is_none());

    let removed = server.post(&format!("/api/v1/accounts/{ben_id}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let family = read_family(&server, &anna);
    assert!(member_in(&family, &me).get("account_id").is_none());
    assert!(member_in(&family, &kit).get("account_id").is_none());
}

// ---- A relation is said once and holds for everyone ------------------------------------------

#[test]
fn what_one_member_is_to_another_is_derived_and_the_words_follow_the_gender() {
    let (_cli, server, anna, ben, _cleo, _dan) = four();
    let me = own_member(&server, &ben);
    let grandmother = new_member(&server, &anna, json!({ "name": "Gran", "gender": "female" }));
    let parent = new_member(&server, &anna, json!({ "name": "Pat" }));
    let partner = new_member(&server, &anna, json!({ "name": "Dee" }));
    let partner_parent = new_member(&server, &anna, json!({ "name": "Moe", "gender": "male" }));
    for (kind, a, b) in [
        ("parent", &grandmother, &parent),
        ("parent", &parent, &me),
        ("partner", &me, &partner),
        ("parent", &partner_parent, &partner),
    ] {
        let said = fact(&server, &anna, kind, a, b, false);
        assert_eq!(said.status, 200, "{kind}: {}", text(&said));
    }
    let family = read_family(&server, &ben);
    // Nothing of this was said about ben's own member except the parent and the partner.
    let seen = |id: &str| {
        let m = member_in(&family, id);
        // What is not known is absent, never `null`.
        assert!(
            m.get("gender") != Some(&Value::Null) && m.get("relation") != Some(&Value::Null),
            "{m}"
        );
        (m["relation"].clone(), m["gender"].clone())
    };
    assert_eq!(seen(&grandmother), (json!("grandparent"), json!("female")));
    assert_eq!(seen(&parent), (json!("parent"), Value::Null));
    assert_eq!(seen(&partner), (json!("partner"), Value::Null));
    assert_eq!(seen(&partner_parent), (json!("parent_in_law"), json!("male")));
    // Seen from the other side, by the one who is a grandchild.
    assert_eq!(
        family["relations"].as_array().unwrap().len(),
        4,
        "the facts said and none that were derived"
    );
}

#[test]
fn a_fact_that_contradicts_the_others_is_refused_and_nothing_is_written() {
    let (cli, server, anna, _ben, _cleo, _dan) = four();
    let a = new_member(&server, &anna, json!({ "name": "A" }));
    let b = new_member(&server, &anna, json!({ "name": "B" }));
    let c = new_member(&server, &anna, json!({ "name": "C" }));
    assert_eq!(fact(&server, &anna, "parent", &a, &b, false).status, 200);
    assert_eq!(fact(&server, &anna, "parent", &b, &c, false).status, 200);
    let before = family_file(&cli);
    for (kind, x, y, why) in [
        ("parent", &c, &a, "a member their own ancestor"),
        ("parent", &b, &a, "a member their own ancestor"),
        ("sibling", &a, &a, "a member related to themselves"),
        ("cousin", &a, &b, "not a kind of relation"),
    ] {
        let reply = fact(&server, &anna, kind, x, y, false);
        assert_eq!(reply.status, 400, "{why}: {}", text(&reply));
    }
    let ghost = fact(&server, &anna, "friend", &a, GHOST, false);
    assert_eq!(ghost.status, 404, "{}", text(&ghost));
    assert_eq!(family_file(&cli), before);
}

#[test]
fn a_fact_said_twice_is_one_fact_and_can_be_taken_back() {
    let (_cli, server, _anna, ben, _cleo, _dan) = four();
    let kit = new_member(&server, &ben, json!({ "name": "Kit" }));
    for _ in 0..2 {
        assert_eq!(fact(&server, &ben, "parent", "me", &kit, false).status, 200);
    }
    assert_eq!(read_family(&server, &ben)["relations"].as_array().unwrap().len(), 1);
    let back = fact(&server, &ben, "parent", "me", &kit, true);
    assert_eq!(back.status, 200, "{}", text(&back));
    assert_eq!(back.json()["relations"], json!([]));
}

// ---- People change only what concerns them ---------------------------------------------------

#[test]
fn a_fact_between_two_other_members_that_have_accounts_is_refused_403_and_nothing_is_written() {
    let (cli, server, _anna, ben, cleo, dan) = four();
    let (mine, hers, his) = (
        own_member(&server, &ben),
        own_member(&server, &cleo),
        own_member(&server, &dan),
    );
    for other in [&hers, &his] {
        let said = fact(&server, &ben, "friend", &mine, other, false);
        assert_eq!(said.status, 200, "{}", text(&said));
    }
    assert!(ids(&read_family(&server, &ben)).contains(&hers));
    let before = family_file(&cli);
    let reply = fact(&server, &ben, "sibling", &hers, &his, false);
    assert_eq!(reply.status, 403, "{}", text(&reply));
    assert_eq!(family_file(&cli), before);

    // Nor may Ben change her member, or take away his.
    let change = server.post(
        &format!("/api/v1/family/members/{hers}"),
        &json!({ "gender": "female" }).to_string(),
        &with(&ben),
    );
    assert_eq!(change.status, 403, "{}", text(&change));
    let remove = server.post(&format!("/api/v1/family/members/{his}/remove"), "{}", &with(&ben));
    assert_eq!(remove.status, 403, "{}", text(&remove));
    assert_eq!(family_file(&cli), before);
}

#[test]
fn a_member_changes_its_own_member_and_a_child_without_an_account_and_not_another_name_with_an_account() {
    let (cli, server, anna, ben, _cleo, _dan) = four();
    let mine = own_member(&server, &ben);
    let kit = new_member(&server, &ben, json!({ "name": "Kit" }));
    assert_eq!(fact(&server, &ben, "parent", "me", &kit, false).status, 200);

    let own = server.post(
        &format!("/api/v1/family/members/{mine}"),
        &json!({ "gender": "male", "rename_self": true }).to_string(),
        &with(&ben),
    );
    assert_eq!(own.status, 200, "{}", text(&own));
    assert_eq!(own.json()["member"]["gender"], "male");
    let child = server.post(
        &format!("/api/v1/family/members/{kit}"),
        &json!({ "name": "Kit Ann", "memorial": true }).to_string(),
        &with(&ben),
    );
    assert_eq!(child.status, 200, "{}", text(&child));
    assert_eq!(child.json()["member"]["name"], "Kit Ann");
    assert_eq!(child.json()["member"]["memorial"], true);

    // The name of a member with an account is the account's.
    let before = family_file(&cli);
    for cookie in [&ben, &anna] {
        let renamed = server.post(
            &format!("/api/v1/family/members/{mine}"),
            &json!({ "name": "Other" }).to_string(),
            &with(cookie),
        );
        assert_eq!(renamed.status, 409, "{}", text(&renamed));
    }
    let removed = server.post(&format!("/api/v1/family/members/{mine}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 409, "{}", text(&removed));
    assert_eq!(family_file(&cli), before);

    // A child is taken away with the facts that name it.
    let gone = server.post(&format!("/api/v1/family/members/{kit}/remove"), "{}", &with(&ben));
    assert_eq!(gone.status, 200, "{}", text(&gone));
    let family = read_family(&server, &ben);
    assert!(!ids(&family).contains(&kit));
    assert_eq!(family["relations"], json!([]));
}

#[test]
fn a_bad_body_or_value_is_refused_400_and_a_member_that_cannot_be_read_is_404() {
    let (cli, server, _anna, ben, cleo, _dan) = four();
    let kit = new_member(&server, &cleo, json!({ "name": "Kit" }));
    assert_eq!(fact(&server, &cleo, "parent", "me", &kit, false).status, 200);
    let mine = own_member(&server, &ben);
    let before = family_file(&cli);
    for (path, body) in [
        ("/api/v1/family/members".to_owned(), json!({ "name": "" })),
        ("/api/v1/family/members".to_owned(), json!({ "name": "X", "gender": "other" })),
        ("/api/v1/family/members".to_owned(), json!({ "gender": "male" })),
        ("/api/v1/family/members".to_owned(), json!({ "name": "X", "surprise": 1 })),
        (format!("/api/v1/family/members/{mine}"), json!({ "gender": "other" })),
        (format!("/api/v1/family/members/{mine}"), json!({ "memorial": "yes" })),
        (
            format!("/api/v1/family/members/{mine}"),
            json!({ "picture": { "library_id": GHOST, "asset_id": "x", "box": [0, 0, 10, 10] } }),
        ),
        ("/api/v1/family/relations".to_owned(), json!({ "kind": "parent", "a": "me" })),
        (
            "/api/v1/family/relations".to_owned(),
            json!({ "kind": "cousin", "a": "me", "b": "me" }),
        ),
    ] {
        let reply = server.post(&path, &body.to_string(), &with(&ben));
        assert_eq!(reply.status, 400, "{path} {body}: {}", text(&reply));
    }
    // Cleo's child is nobody Ben may read.
    for path in [
        format!("/api/v1/family/members/{kit}"),
        format!("/api/v1/family/members/{kit}/remove"),
        format!("/api/v1/family/members/{GHOST}"),
    ] {
        let reply = server.post(&path, "{}", &with(&ben));
        assert_eq!(reply.status, 404, "{path}: {}", text(&reply));
    }
    assert_eq!(family_file(&cli), before);
}

// ---- A person sees their own family, not everyone's ------------------------------------------

#[test]
fn a_friend_is_read_with_nobody_of_their_family() {
    let (_cli, server, anna, ben, cleo, _dan) = four();
    let hers = own_member(&server, &cleo);
    let kit = new_member(&server, &cleo, json!({ "name": "Kit" }));
    assert_eq!(fact(&server, &cleo, "parent", "me", &kit, false).status, 200);
    let mine = own_member(&server, &ben);
    assert_eq!(fact(&server, &ben, "friend", "me", &hers, false).status, 200);

    let family = read_family(&server, &ben);
    assert_eq!(family["me"], mine);
    let seen = ids(&family);
    assert!(seen.contains(&mine) && seen.contains(&hers), "{family}");
    assert!(!seen.contains(&kit), "a friend's relative is not read: {family}");
    assert_eq!(member_in(&family, &hers)["relation"], "friend");
    assert!(
        family["relations"].as_array().unwrap().iter().all(|r| r["kind"] == "friend"),
        "only facts between members that are read: {family}"
    );

    // The administrator reads every member; no one else is read through a friend.
    assert!(ids(&read_family(&server, &anna)).contains(&kit));
    assert!(read_family(&server, &anna).get("me").is_none());
}

// ---- The family document is never taken as empty ---------------------------------------------

#[test]
fn a_damaged_family_document_stops_the_server_from_starting_and_is_left_as_it_is() {
    let cli = household();
    let server = served(&cli);
    let anna = server.login("anna", ANNA);
    new_member(&server, &anna, json!({ "name": "Kit" }));
    drop(server);

    let path = cli.data().join("meta/system/family.json");
    std::fs::write(&path, b"{ not json").unwrap();
    let before = family_file(&cli);
    let run = cli.run(&["serve", "--listen", "127.0.0.1:0"]);
    // A problem found in the data, as for a damaged account document.
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("family.json"), "{}", run.stderr);
    assert_eq!(family_file(&cli), before);
}

// ---- Joining with a relation; removing an account keeps its member ----------------------------

#[test]
fn joining_with_a_relation_makes_the_member_and_the_fact_and_removing_the_account_keeps_the_member() {
    let cli = household();
    let server = served(&cli);
    let anna = server.login("anna", ANNA);
    let hers = own_member(&server, &anna);

    // A member that does not exist is refused, and no invitation is made.
    let body =
        |of: &str| json!({ "name": "Ben", "role": "member", "own_library": false, "relation": { "kind": "parent", "of": of } });
    let refused = server.post("/api/v1/invitations", &body(GHOST).to_string(), &with(&anna));
    assert_eq!(refused.status, 400, "{}", text(&refused));
    assert_eq!(refused.json()["error"], "there is no such member");

    let made = server.post("/api/v1/invitations", &body(&hers).to_string(), &with(&anna));
    assert_eq!(made.status, 201, "{}", text(&made));
    assert_eq!(made.json()["invitation"]["relation"], json!({ "kind": "parent", "of": hers }));
    let token = made.json()["token"].as_str().unwrap().to_owned();
    let joined = server.post(
        "/api/join",
        &json!({ "token": token, "login": "ben", "name": "Ben K", "password": BEN }).to_string(),
        &[],
    );
    assert_eq!(joined.status, 201, "{}", text(&joined));

    let ben = server.login("ben", BEN);
    let family = read_family(&server, &ben);
    let mine = family["me"].as_str().unwrap().to_owned();
    assert_eq!(member_in(&family, &hers)["relation"], "child");
    assert_eq!(member_in(&family, &mine)["name"], "Ben K");
    assert_eq!(family["relations"], json!([{ "kind": "parent", "a": mine, "b": hers }]));

    // Removing the account leaves the member, with its name and its fact.
    let account_id = server.request("/api/v1/accounts", &with(&anna)).json()["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == "ben")
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let removed = server.post(&format!("/api/v1/accounts/{account_id}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let after = read_family(&server, &anna);
    assert_eq!(member_in(&after, &mine)["name"], "Ben K");
    assert_eq!(member_in(&after, &mine)["has_account"], false);
    assert_eq!(after["relations"], family["relations"]);
}

// ---- One's own member -------------------------------------------------------------------------

/// The account id of `login`, from the administrator's list.
#[track_caller]
fn account_id(server: &Server, anna: &str, login: &str) -> String {
    server.request("/api/v1/accounts", &with(anna)).json()["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == login)
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn an_account_without_a_member_makes_its_own_and_a_second_call_writes_nothing() {
    let (cli, server, anna, ben, _cleo, _dan) = four();
    assert!(read_family(&server, &ben).get("me").is_none());

    let made = server.post("/api/v1/family/me", "{}", &with(&ben));
    assert_eq!(made.status, 200, "{}", text(&made));
    assert_eq!(made.header("cache-control"), Some("no-store"));
    let first = made.json();
    let me = first["me"].as_str().unwrap().to_owned();
    assert_eq!(member_in(&first, &me)["name"], "ben");
    assert_eq!(member_in(&first, &me)["has_account"], true);
    assert_eq!(
        member_in(&first, &me)["account_id"],
        account_id(&server, &anna, "ben").as_str()
    );
    assert_eq!(ids(&first), vec![me.clone()], "the family is the member alone");

    let once = family_file(&cli);
    let again = server.post("/api/v1/family/me", "{}", &with(&ben));
    assert_eq!(again.status, 200, "{}", text(&again));
    assert_eq!(again.json(), first, "the same family, with the same me");
    assert_eq!(family_file(&cli), once, "a second call writes nothing");
}

#[test]
fn the_own_member_route_refuses_without_a_login() {
    let cli = household();
    let server = Server::start_args(&cli, &["--no-login"]);
    let refused = server.post("/api/v1/family/me", "{}", &[]);
    assert_eq!(refused.status, 400, "{}", text(&refused));
    assert_eq!(refused.json()["error"], "log in to name your own member");
    assert!(family_file(&cli).is_empty(), "nothing was written");
}

#[test]
fn a_member_says_whether_it_keeps_renaming_to_itself_and_whether_it_has_a_picture() {
    let (_cli, server, anna, ben, _cleo, _dan) = four();
    let kit = new_member(&server, &ben, json!({ "name": "Kit" }));
    assert_eq!(fact(&server, &ben, "parent", "me", &kit, false).status, 200);
    let other = new_member(&server, &anna, json!({ "name": "Pat" }));

    let changed = server.post(
        &format!("/api/v1/family/members/{kit}"),
        &json!({ "rename_self": true }).to_string(),
        &with(&ben),
    );
    assert_eq!(changed.status, 200, "{}", text(&changed));
    assert_eq!(changed.json()["member"]["rename_self"], true);
    // Choosing a picture needs a face of a library here; only its absence is checked.
    assert_eq!(changed.json()["member"]["has_picture"], false);

    let family = read_family(&server, &ben);
    assert_eq!(member_in(&family, &kit)["rename_self"], true);
    assert_eq!(member_in(&family, &kit)["has_picture"], false);
    let family = read_family(&server, &anna);
    assert_eq!(member_in(&family, &kit)["rename_self"], true);
    assert_eq!(member_in(&family, &other)["rename_self"], false);
    assert_eq!(member_in(&family, &other)["has_picture"], false);
}
