//! `fotela account create | password | list` as a user meets it.

use crate::common;
use common::*;

/// The accounts document as it is on disk.
fn accounts_file(cli: &Cli) -> serde_json::Value {
    let text = std::fs::read_to_string(cli.data().join("meta/system/accounts.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn an_administrator_can_be_created_and_listed() {
    let cli = Cli::new();
    let created = cli
        .run_with_input(
            &["account", "create", "anna", "--admin", "--name", "Anna", "--json"],
            "correct horse\n",
        )
        .ok()
        .json();
    assert_eq!(created["login"], "anna");
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    let accounts = listed["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1, "{listed}");
    assert_eq!(accounts[0]["login"], "anna");
    assert_eq!(accounts[0]["name"], "Anna");
    assert_eq!(accounts[0]["role"], "administrator");
    assert_eq!(accounts[0]["disabled"], false);
}

#[test]
fn the_first_account_must_be_an_administrator_exit_code_2() {
    let cli = Cli::new();
    let run = cli.run_with_input(&["account", "create", "bob"], "correct horse\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    assert!(listed["accounts"].as_array().unwrap().is_empty(), "{listed}");
}

#[test]
fn a_member_can_be_created_once_an_administrator_exists() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    cli.run_with_input(&["account", "create", "bob"], "correct horse\n").ok();
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    let accounts = listed["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 2, "{listed}");
    assert_eq!(accounts[1]["login"], "bob");
    assert_eq!(accounts[1]["role"], "member");
}

#[test]
fn a_login_name_already_taken_is_refused_whatever_its_case_exit_code_2() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    let run = cli.run_with_input(&["account", "create", "Anna"], "correct horse\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    assert_eq!(listed["accounts"].as_array().unwrap().len(), 1, "{listed}");
}

#[test]
fn a_bad_login_name_is_refused_before_the_password_is_read_exit_code_2() {
    let cli = Cli::new();
    let run = cli.run_with_input(&["account", "create", "a b", "--admin"], "");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(!run.stderr.contains("assword"), "{}", run.stderr);
}

#[test]
fn a_password_that_is_too_short_is_refused_exit_code_2() {
    let cli = Cli::new();
    let run = cli.run_with_input(&["account", "create", "anna", "--admin"], "short\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    assert!(listed["accounts"].as_array().unwrap().is_empty(), "{listed}");
}

#[test]
fn no_password_on_standard_input_is_refused_exit_code_2() {
    let cli = Cli::new();
    let run = cli.run_with_input(&["account", "create", "anna", "--admin"], "");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("no password on standard input"), "{}", run.stderr);
}

#[test]
fn only_the_first_administrator_is_made_without_a_password_exit_code_2() {
    let cli = Cli::new();
    assert_eq!(cli.run(&["account", "create", "anna", "--no-password"]).code, 2);
    cli.run(&["account", "create", "anna", "--admin", "--no-password"]).ok();
    assert_eq!(accounts_file(&cli)["accounts"][0]["password"], "unset");
    let second = cli.run(&["account", "create", "ben", "--admin", "--no-password"]);
    assert_eq!(second.code, 2, "{}", second.stdout);
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    assert_eq!(listed["accounts"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["accounts"][0]["no_password"], true, "{listed}");

    // A password set on the command line does as well as a link.
    cli.run_with_input(&["account", "password", "anna"], "correct horse\n").ok();
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    assert_eq!(listed["accounts"][0].get("no_password"), None, "{listed}");
}

#[test]
fn the_password_keeps_its_spaces_and_loses_only_the_line_end() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "  two spaces  \r\n")
        .ok();
    let hash = accounts_file(&cli)["accounts"][0]["password"].as_str().unwrap().to_owned();
    assert!(fotela_core::accounts::verify_password("  two spaces  ", &hash));
    assert!(!fotela_core::accounts::verify_password("two spaces", &hash));
}

#[test]
fn neither_the_password_nor_its_hash_is_printed() {
    let cli = Cli::new();
    let password = "correct horse";
    let outputs = vec![
        cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n"),
        cli.run_with_input(&["account", "create", "bob", "--json"], "correct horse\n"),
        cli.run_with_input(&["account", "create", "carol"], "correct horse\n"),
        cli.run_with_input(&["account", "create", "dave", "--json"], "short\n"),
        cli.run(&["account", "list"]),
        cli.run(&["account", "list", "--json"]),
        cli.run_with_input(&["account", "password", "anna"], "correct horse\n"),
        cli.run_with_input(&["account", "password", "bob", "--json"], "correct horse\n"),
    ];
    assert_eq!(outputs[3].code, 2);
    assert_eq!(outputs[6].code, 0, "{}", outputs[6].stderr);
    assert_eq!(outputs[7].code, 0, "{}", outputs[7].stderr);
    for run in &outputs {
        for text in [&run.stdout, &run.stderr] {
            assert!(!text.contains(password), "{text}");
            assert!(!text.contains("$argon2"), "{text}");
        }
    }
}

#[test]
fn the_account_document_holds_a_hash_and_not_the_password() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    let text = std::fs::read_to_string(cli.data().join("meta/system/accounts.json")).unwrap();
    assert!(text.contains("$argon2id$"), "{text}");
    assert!(!text.contains("correct horse"), "{text}");
}

#[test]
fn listing_an_empty_directory_says_how_to_create_the_first_administrator() {
    let cli = Cli::new();
    let run = cli.run(&["account", "list"]).ok();
    assert!(run.stdout.contains("no accounts"), "{}", run.stdout);
    assert!(run.stdout.contains("fotela account create <login> --admin"), "{}", run.stdout);
}

/// Sets fields of the account at `index` in the accounts document on disk.
fn edit_account(cli: &Cli, index: usize, fields: serde_json::Value) {
    let mut doc = accounts_file(cli);
    for (key, value) in fields.as_object().unwrap() {
        doc["accounts"][index][key.as_str()] = value.clone();
    }
    let mut bytes = serde_json::to_vec_pretty(&doc).unwrap();
    bytes.push(b'\n');
    std::fs::write(cli.data().join("meta/system/accounts.json"), bytes).unwrap();
}

/// The line `fotela account list` prints for the account with this login.
fn listed_line<'a>(stdout: &'a str, login: &str) -> &'a str {
    stdout
        .lines()
        .find(|line| line.split('\t').next() == Some(login))
        .unwrap_or_else(|| panic!("no line for {login}:\n{stdout}"))
}

#[test]
fn a_removed_account_is_listed_as_removed_with_its_name() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin", "--name", "Anna"], "correct horse\n")
        .ok();
    edit_account(&cli, 0, serde_json::json!({ "removed": true, "disabled": true }));
    let run = cli.run(&["account", "list"]).ok();
    assert_eq!(
        listed_line(&run.stdout, "anna"),
        "anna\tAnna\tadministrator\tremoved",
        "{}",
        run.stdout
    );
}

#[test]
fn an_account_whose_end_has_passed_is_listed_as_ended() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin", "--name", "Anna"], "correct horse\n")
        .ok();
    edit_account(&cli, 0, serde_json::json!({ "ends": "2000-01-01T00:00:00Z" }));
    let run = cli.run(&["account", "list"]).ok();
    assert_eq!(
        listed_line(&run.stdout, "anna"),
        "anna\tAnna\tadministrator\tended 2000-01-01T00:00:00Z",
        "{}",
        run.stdout
    );
}

#[test]
fn an_account_with_an_end_to_come_is_listed_with_it() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin", "--name", "Anna"], "correct horse\n")
        .ok();
    edit_account(&cli, 0, serde_json::json!({ "ends": "2999-01-01T00:00:00Z" }));
    let run = cli.run(&["account", "list"]).ok();
    assert_eq!(
        listed_line(&run.stdout, "anna"),
        "anna\tAnna\tadministrator\tends 2999-01-01T00:00:00Z",
        "{}",
        run.stdout
    );
}

#[test]
fn the_json_list_says_removed_and_ends() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    cli.run_with_input(&["account", "create", "bob"], "correct horse\n").ok();
    edit_account(&cli, 0, serde_json::json!({ "ends": "2999-01-01T00:00:00Z" }));
    edit_account(&cli, 1, serde_json::json!({ "removed": true, "disabled": true }));
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    let accounts = listed["accounts"].as_array().unwrap();
    assert_eq!(accounts[0]["removed"], false, "{listed}");
    assert_eq!(accounts[0]["ends"], "2999-01-01T00:00:00Z", "{listed}");
    assert_eq!(accounts[1]["removed"], true, "{listed}");
    assert!(accounts[1].get("ends").is_none(), "{listed}");
}

// ---- A forgotten password -------------------------------------------------------------------

/// Logging in with a password, as the page does: its HTTP status.
fn login_status(server: &Server, login: &str, password: &str) -> u16 {
    let body = serde_json::json!({ "login": login, "password": password }).to_string();
    server.post("/api/v1/session", &body, &[]).status
}

#[test]
fn a_forgotten_password_is_replaced_and_only_the_new_one_logs_in() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "the forgotten one\n")
        .ok();
    let run = cli
        .run_with_input(&["account", "password", "Anna"], "a new one to keep\n")
        .ok();
    assert_eq!(run.stdout.trim(), "new password set for anna; its devices are signed out");
    let document = std::fs::read_to_string(cli.data().join("meta/system/accounts.json")).unwrap();
    assert!(!document.contains("a new one to keep"), "{document}");
    let server = Server::start(&cli);
    assert_eq!(login_status(&server, "anna", "the forgotten one"), 401);
    assert_eq!(login_status(&server, "anna", "a new one to keep"), 200);
}

#[test]
fn a_new_password_signs_out_the_accounts_devices_and_no_others() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    cli.run_with_input(&["account", "create", "bob"], "correct horse\n").ok();
    let (anna_token, bob_token) = {
        let server = Server::start(&cli);
        let (anna, _) = server.device_login("anna", "correct horse", "Anna's iPhone");
        let (bob, _) = server.device_login("bob", "correct horse", "Bob's phone");
        (anna, bob)
    };
    cli.run_with_input(&["account", "password", "anna"], "battery staple\n").ok();
    let listed = cli.run(&["device", "list", "--json"]).ok().json();
    let logins: Vec<&str> = listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["login"].as_str().unwrap())
        .collect();
    assert_eq!(logins, ["bob"], "{listed}");
    let server = Server::start(&cli);
    let with = |token: &str| {
        let bearer = format!("Bearer {token}");
        server
            .bare("GET", "/api/v1/libraries", &[("Authorization", bearer.as_str())], None)
            .status
    };
    assert_eq!(with(&anna_token), 401);
    assert_eq!(with(&bob_token), 200);
}

#[test]
fn a_password_is_not_set_while_a_server_runs_exit_code_2() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    let before = accounts_file(&cli);
    let server = Server::start(&cli);
    let run = cli.run_with_input(&["account", "password", "anna"], "battery staple\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert_eq!(accounts_file(&cli), before);
    assert_eq!(login_status(&server, "anna", "correct horse"), 200);
}

#[test]
fn a_password_for_a_login_nobody_has_is_refused_exit_code_2() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    let before = accounts_file(&cli);
    let run = cli.run_with_input(&["account", "password", "bob"], "battery staple\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("no account has the login bob"), "{}", run.stderr);
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_removed_account_gets_no_password_exit_code_2() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    cli.run_with_input(&["account", "create", "bob"], "correct horse\n").ok();
    edit_account(&cli, 1, serde_json::json!({ "removed": true, "disabled": true }));
    let before = accounts_file(&cli);
    let run = cli.run_with_input(&["account", "password", "bob"], "battery staple\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_turned_off_or_ended_account_gets_no_password_exit_code_2() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    cli.run_with_input(&["account", "create", "bob"], "correct horse\n").ok();
    cli.run_with_input(&["account", "create", "carol"], "correct horse\n").ok();
    edit_account(&cli, 1, serde_json::json!({ "disabled": true }));
    edit_account(&cli, 2, serde_json::json!({ "ends": "2000-01-01T00:00:00Z" }));
    let before = accounts_file(&cli);
    for login in ["bob", "carol"] {
        let run = cli.run_with_input(&["account", "password", login], "battery staple\n");
        assert_eq!(run.code, 2, "{login}: stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("cannot log in"), "{login}: {}", run.stderr);
    }
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_new_password_that_is_too_short_is_refused_before_anything_is_written_exit_code_2() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    let before = accounts_file(&cli);
    let run = cli.run_with_input(&["account", "password", "anna"], "short\n");
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn an_account_is_made_and_tied_to_an_outside_id_without_saying_the_id() {
    let cli = Cli::new();
    // No password is asked for: standard input is empty.
    let made = cli
        .run(&["account", "create", "anna", "--admin", "--outside-id", "user-0001"])
        .ok();
    let account = accounts_file(&cli)["accounts"][0].clone();
    assert_eq!(
        (&account["password"], &account["outside_id"]),
        (&"outside".into(), &"user-0001".into())
    );
    let taken = cli.run(&["account", "create", "ben", "--outside-id", "user-0001"]);
    assert_eq!(taken.code, 2);
    cli.run_with_input(&["account", "create", "ben"], "correct horse\n").ok();
    let taken_too = cli.run(&["account", "tie", "ben", "user-0001"]);
    assert_eq!(taken_too.code, 2);
    let bad = cli.run(&["account", "tie", "ben", "user 0001"]);
    assert_eq!(bad.code, 2);
    let nobody = cli.run(&["account", "tie", "cleo", "user-0001"]);
    assert_eq!(nobody.code, 2);
    let tied = cli.run(&["account", "tie", "BEN", "-user-0002"]).ok();
    let again = cli.run(&["account", "tie", "ben", "-user-0002"]).ok();
    assert!(again.stdout.contains("nothing was changed"), "{}", again.stdout);
    let as_json = cli.run(&["account", "tie", "ben", "-user-0002", "--json"]).ok();
    assert_eq!(as_json.json(), serde_json::json!({ "login": "ben", "outside": true }));
    let listed = cli.run(&["account", "list"]).ok();
    assert_eq!(listed.stdout.matches("\toutside sign-in").count(), 2, "{}", listed.stdout);
    let listed_json = cli.run(&["account", "list", "--json"]).ok();
    assert_eq!(listed_json.json()["accounts"][1]["outside"], true);
    for said in [made, taken, taken_too, bad, nobody, tied, again, as_json, listed, listed_json] {
        for text in [&said.stdout, &said.stderr] {
            assert!(!text.contains("user-000") && !text.contains("user 0001"), "{text}");
        }
    }
    // One way in, not two.
    let both = cli.run(&["account", "create", "cleo", "--admin", "--no-password", "--outside-id", "x"]);
    assert_eq!(both.code, 2, "{}", both.stdout);
}

#[test]
fn a_password_set_on_the_command_line_unties_the_account_and_says_so() {
    let cli = Cli::new();
    cli.run(&["account", "create", "anna", "--admin", "--outside-id", "user-0001"])
        .ok();
    let run = cli.run_with_input(&["account", "password", "anna"], "correct horse\n").ok();
    assert!(
        run.stdout.contains("was tied to an id at a sign-in service and no longer is"),
        "{}",
        run.stdout
    );
    let account = accounts_file(&cli)["accounts"][0].clone();
    assert!(account["password"].as_str().unwrap().starts_with("$argon2id$"));
    assert_eq!(account.get("outside_id"), None);
    let run = cli.run_with_input(&["account", "password", "anna"], "correct horse\n").ok();
    assert!(!run.stdout.contains("tied"), "{}", run.stdout);
}
