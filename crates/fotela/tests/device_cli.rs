//! `fotela device list | revoke` as a user meets it.

use crate::common;
use common::*;

const PASSWORD: &str = "correct horse\n";

/// Anna is an administrator and Bob a member; each has one device logged in
/// through a server that is stopped again before this returns.
/// Returns (anna's token, anna's device id, bob's token, bob's device id).
fn anna_and_bob(cli: &Cli) -> (String, String, String, String) {
    cli.run_with_input(&["account", "create", "anna", "--admin"], PASSWORD).ok();
    cli.run_with_input(&["account", "create", "bob"], PASSWORD).ok();
    let server = Server::start(cli);
    let (anna_token, anna_id) = server.device_login("anna", "correct horse", "Anna's iPhone");
    let (bob_token, bob_id) = server.device_login("bob", "correct horse", "Bob's phone");
    drop(server);
    (anna_token, anna_id, bob_token, bob_id)
}

#[test]
fn with_no_devices_the_list_says_so() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], PASSWORD).ok();
    let run = cli.run(&["device", "list"]).ok();
    assert_eq!(run.stdout.trim(), "no devices");
    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    assert!(listed["devices"].as_array().unwrap().is_empty(), "{listed}");
}

#[test]
fn devices_are_listed_and_one_that_is_not_there_is_not_revoked_with_no_token_or_hash_printed() {
    let cli = Cli::new();
    let (anna_token, anna_id, _, bob_id) = anna_and_bob(&cli);

    // Each with its login, its name and its id.
    let human = cli.run(&["device", "list"]).ok();
    let lines: Vec<Vec<&str>> = human.stdout.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(lines.len(), 2, "{}", human.stdout);
    assert_eq!(lines[0][0], "anna", "{}", human.stdout);
    assert_eq!(lines[0][1], "Anna's iPhone", "{}", human.stdout);
    assert_eq!(lines[0][2], anna_id, "{}", human.stdout);
    assert!(!lines[0][3].is_empty(), "{}", human.stdout);
    assert_eq!(lines[1][0], "bob", "{}", human.stdout);
    assert_eq!(lines[1][1], "Bob's phone", "{}", human.stdout);
    assert_eq!(lines[1][2], bob_id, "{}", human.stdout);

    let json = cli.run(&["device", "list", "--json"]).ok();
    let listed = json.json();
    let devices = listed["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 2, "{listed}");
    assert_eq!(devices[0]["device_id"], anna_id.as_str(), "{listed}");
    assert_eq!(devices[0]["login"], "anna", "{listed}");
    assert_eq!(devices[0]["name"], "Anna's iPhone", "{listed}");
    assert_eq!(devices[1]["device_id"], bob_id.as_str(), "{listed}");
    assert_eq!(devices[1]["login"], "bob", "{listed}");
    assert_eq!(devices[1]["name"], "Bob's phone", "{listed}");

    // Narrowed to one login.
    let bobs_run = cli.run(&["device", "list", "--login", "BOB", "--json"]).ok();
    let bobs = bobs_run.json();
    let devices = bobs["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1, "--login BOB: {bobs}");
    assert_eq!(devices[0]["device_id"], bob_id.as_str(), "--login BOB: {bobs}");
    let annas = cli.run(&["device", "list", "--login", "anna"]).ok();
    assert!(annas.stdout.contains(&anna_id), "--login anna: {}", annas.stdout);
    assert!(!annas.stdout.contains(&bob_id), "--login anna: {}", annas.stdout);

    // Revoking what is no device is exit code 2, and takes none away.
    let absent = cli.run(&["device", "revoke", "00000000000000000000000000"]);
    assert_eq!(absent.code, 2, "stdout:\n{}\nstderr:\n{}", absent.stdout, absent.stderr);
    assert!(
        absent.stderr.contains("no device 00000000000000000000000000"),
        "{}",
        absent.stderr
    );
    let no_id = cli.run(&["device", "revoke", "not-a-device-id"]);
    assert_eq!(no_id.code, 2, "stdout:\n{}\nstderr:\n{}", no_id.stdout, no_id.stderr);
    assert!(no_id.stderr.contains("that is not a device id"), "{}", no_id.stderr);
    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    assert_eq!(listed["devices"].as_array().unwrap().len(), 2, "after the refusals: {listed}");

    let revoked = cli.run(&["device", "revoke", &anna_id]).ok();
    for run in [&human, &json, &bobs_run, &annas, &absent, &no_id, &revoked] {
        for text in [&run.stdout, &run.stderr] {
            assert!(!text.contains(&anna_token), "a token is printed: {text}");
            assert!(!text.contains("blake3:"), "a hash is printed: {text}");
        }
    }
}

#[test]
fn a_revoked_device_is_gone_from_the_list_and_its_token_gets_401_after_the_server_starts() {
    let cli = Cli::new();
    let (anna_token, anna_id, _, _) = anna_and_bob(&cli);
    let auth = format!("Bearer {anna_token}");

    let server = Server::start(&cli);
    let before = server.bare("GET", "/api/v1/libraries", &[("Authorization", &auth)], None);
    assert_eq!(before.status, 200, "{}", String::from_utf8_lossy(&before.body));
    drop(server);

    let revoked = cli.run(&["device", "revoke", &anna_id, "--json"]).ok().json();
    assert_eq!(revoked["revoked"]["device_id"], anna_id.as_str());

    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    let devices = listed["devices"].as_array().unwrap();
    assert!(devices.iter().all(|d| d["device_id"] != anna_id.as_str()), "{listed}");

    let server = Server::start(&cli);
    let after = server.bare("GET", "/api/v1/libraries", &[("Authorization", &auth)], None);
    assert_eq!(after.status, 401, "{}", String::from_utf8_lossy(&after.body));
}

#[test]
fn revoking_one_device_leaves_the_other_working() {
    let cli = Cli::new();
    let (anna_token, anna_id, bob_token, _) = anna_and_bob(&cli);

    cli.run(&["device", "revoke", &anna_id]).ok();

    let server = Server::start(&cli);
    let anna = server.bare(
        "GET",
        "/api/v1/libraries",
        &[("Authorization", &format!("Bearer {anna_token}"))],
        None,
    );
    assert_eq!(anna.status, 401, "{}", String::from_utf8_lossy(&anna.body));
    let bob = server.bare(
        "GET",
        "/api/v1/libraries",
        &[("Authorization", &format!("Bearer {bob_token}"))],
        None,
    );
    assert_eq!(bob.status, 200, "{}", String::from_utf8_lossy(&bob.body));
}

#[test]
fn the_commands_refuse_to_run_while_a_server_does_exit_code_2() {
    let cli = Cli::new();
    let (_, anna_id, _, _) = anna_and_bob(&cli);

    let server = Server::start(&cli);
    let list = cli.run(&["device", "list"]);
    assert_eq!(list.code, 2, "stdout:\n{}\nstderr:\n{}", list.stdout, list.stderr);
    let revoke = cli.run(&["device", "revoke", &anna_id]);
    assert_eq!(revoke.code, 2, "stdout:\n{}\nstderr:\n{}", revoke.stdout, revoke.stderr);
    drop(server);

    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    assert_eq!(listed["devices"].as_array().unwrap().len(), 2, "{listed}");
}
