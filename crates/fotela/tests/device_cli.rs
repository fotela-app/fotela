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
fn a_device_is_listed_with_its_login_its_name_and_its_id() {
    let cli = Cli::new();
    let (_, anna_id, _, bob_id) = anna_and_bob(&cli);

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

    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    let devices = listed["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 2, "{listed}");
    assert_eq!(devices[0]["device_id"], anna_id.as_str());
    assert_eq!(devices[0]["login"], "anna");
    assert_eq!(devices[0]["name"], "Anna's iPhone");
    assert_eq!(devices[1]["device_id"], bob_id.as_str());
    assert_eq!(devices[1]["login"], "bob");
    assert_eq!(devices[1]["name"], "Bob's phone");
}

#[test]
fn the_list_can_be_narrowed_to_one_login() {
    let cli = Cli::new();
    let (_, anna_id, _, bob_id) = anna_and_bob(&cli);

    let listed = cli.run(&["device", "list", "--login", "BOB", "--json"]).ok().json();
    let devices = listed["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1, "{listed}");
    assert_eq!(devices[0]["device_id"], bob_id.as_str());

    let human = cli.run(&["device", "list", "--login", "anna"]).ok();
    assert!(human.stdout.contains(&anna_id), "{}", human.stdout);
    assert!(!human.stdout.contains(&bob_id), "{}", human.stdout);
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
fn revoking_a_device_that_does_not_exist_is_refused_exit_code_2() {
    let cli = Cli::new();
    anna_and_bob(&cli);
    let run = cli.run(&["device", "revoke", "00000000000000000000000000"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("no device 00000000000000000000000000"), "{}", run.stderr);
    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    assert_eq!(listed["devices"].as_array().unwrap().len(), 2, "{listed}");
}

#[test]
fn something_that_is_not_a_device_id_is_refused_exit_code_2() {
    let cli = Cli::new();
    anna_and_bob(&cli);
    let run = cli.run(&["device", "revoke", "not-a-device-id"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("that is not a device id"), "{}", run.stderr);
}

#[test]
fn neither_the_token_nor_its_hash_is_printed() {
    let cli = Cli::new();
    let (anna_token, anna_id, _, _) = anna_and_bob(&cli);

    let mut outputs = Vec::new();
    outputs.push(cli.run(&["device", "list"]).ok());
    outputs.push(cli.run(&["device", "list", "--json"]).ok());
    outputs.push(cli.run(&["device", "revoke", &anna_id]).ok());
    outputs.push(cli.run(&["device", "revoke", "00000000000000000000000000"]));
    for run in &outputs {
        for text in [&run.stdout, &run.stderr] {
            assert!(!text.contains(&anna_token), "{text}");
            assert!(!text.contains("blake3:"), "{text}");
        }
    }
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
