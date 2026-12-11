//! `fotela account create | list` as a user meets it.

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
    ];
    assert_eq!(outputs[3].code, 2);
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
