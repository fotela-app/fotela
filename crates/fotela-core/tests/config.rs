//! `config.toml` and its `[serve]` table, as `fotela listen set` and the
//! page save it: the file written whole, its head comment and the keys this
//! version does not know kept.

use crate::common;
use common::*;
use fotela_core::{Error, ServeSettings};
use std::fs;

fn settings(listen: &str, origins: &[&str], trust_proxy: &[&str]) -> ServeSettings {
    ServeSettings {
        listen: listen.parse().unwrap(),
        origins: origins.iter().map(|o| o.to_string()).collect(),
        trust_proxy: trust_proxy.iter().map(|p| p.parse().unwrap()).collect(),
        share_listen: None,
        share_origins: Vec::new(),
    }
}

fn config(sb: &Sandbox) -> String {
    fs::read_to_string(sb.data().join("config.toml")).unwrap()
}

#[test]
fn a_new_data_directory_has_no_saved_setting_and_one_saved_reads_back_after_a_reopen() {
    let sb = Sandbox::new();
    let inst = sb.open();
    assert_eq!(inst.serve_settings().unwrap(), None);
    let saved = settings("0.0.0.0:8470", &["http://nas.local:8470"], &["127.0.0.1"]);
    inst.save_serve_settings(&saved).unwrap();
    drop(inst);
    assert_eq!(sb.open_read_only().serve_settings().unwrap(), Some(saved));
    let text = config(&sb);
    assert!(text.starts_with("# fotela configuration.\n#\n# [serve] is where"), "{text}");
    assert!(
        text.ends_with(
            "\n\n[serve]\nlisten = \"0.0.0.0:8470\"\norigins = [\"http://nas.local:8470\"]\ntrust_proxy = [\"127.0.0.1\"]\n"
        ),
        "{text}"
    );
}

#[test]
fn saving_keeps_the_head_comment_and_the_keys_it_does_not_know_and_replaces_only_the_setting() {
    let sb = Sandbox::new();
    let mine = "# Mine, by hand.\n#\n# Keep this.\n\nlater = \"a key of a later version\"\n# lost: only the head is kept\n\n[serve]\nlisten = \"127.0.0.1:9000\"\norigins = [\"http://old.local:9000\"]\nworkers = 4\n\n[elsewhere]\nx = [1, 2]\n";
    fs::write(sb.data().join("config.toml"), mine).unwrap();
    let inst = sb.open();
    inst.save_serve_settings(&settings("127.0.0.1:9001", &[], &[])).unwrap();
    assert_eq!(
        config(&sb),
        "# Mine, by hand.\n#\n# Keep this.\n\nlater = \"a key of a later version\"\n\n[elsewhere]\nx = [1, 2]\n\n[serve]\nlisten = \"127.0.0.1:9001\"\norigins = []\ntrust_proxy = []\nworkers = 4\n",
        "keys and tables in the order of their names"
    );
    assert_eq!(inst.serve_settings().unwrap(), Some(settings("127.0.0.1:9001", &[], &[])));
}

#[test]
fn saving_where_serve_listens_keeps_the_photo_workers() {
    let sb = Sandbox::new();
    let (fingerprint, token_file) = ("ab".repeat(32), sb.data().join("token"));
    let entry = |address: &str| {
        format!(
            "[[workers]]\naddress = \"{address}\"\nfingerprint = \"{fingerprint}\"\ntoken_file = '{}'\nconnections = 2\n",
            token_file.display()
        )
    };
    let workers = format!("{}\n{}", entry("one:8472"), entry("two:8472"));
    fs::write(sb.data().join("config.toml"), workers).unwrap();
    let inst = sb.open();
    let before = inst.worker_settings().unwrap();
    let of = |w: &fotela_core::WorkerSettings| (w.address.clone(), w.token_file.clone(), w.connections);
    let expected = ["one:8472", "two:8472"].map(|a| (a.to_owned(), token_file.clone(), 2));
    assert_eq!(before.iter().map(of).collect::<Vec<_>>(), expected);
    inst.save_serve_settings(&settings("127.0.0.1:9001", &[], &[])).unwrap();
    assert_eq!(inst.worker_settings().unwrap(), before);
}

#[test]
fn the_comment_init_wrote_before_anything_was_configurable_is_replaced_at_the_first_save() {
    let sb = Sandbox::new();
    let first = "# fotela configuration.\n#\n# Nothing is configurable yet. The mode of this data directory (plain or\n# encrypted) is recorded in instance.json and cannot be changed in place.\n";
    fs::write(sb.data().join("config.toml"), first).unwrap();
    sb.open().save_serve_settings(&settings("[::1]:8470", &[], &[])).unwrap();
    let text = config(&sb);
    assert!(!text.contains("Nothing is configurable yet"), "{text}");
    assert!(text.starts_with("# fotela configuration.\n#\n# [serve] is where"), "{text}");
}

#[test]
fn port_0_a_read_only_instance_and_a_file_that_cannot_be_read_are_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let before = config(&sb);
    match sb.open().save_serve_settings(&settings("127.0.0.1:0", &[], &[])) {
        Err(Error::Rejected(why)) => assert_eq!(why, "port 0 picks a different port at every start and cannot be saved"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        sb.open_read_only().save_serve_settings(&settings("127.0.0.1:1", &[], &[])),
        Err(Error::Environment(_))
    ));
    assert_eq!(config(&sb), before);

    fs::write(sb.data().join("config.toml"), "[serve\n").unwrap();
    let inst = sb.open();
    for result in [
        inst.save_serve_settings(&settings("127.0.0.1:1", &[], &[])),
        inst.serve_settings().map(|_| ()),
    ] {
        match result {
            Err(Error::Damaged(why)) => assert!(why.starts_with("config.toml cannot be read: "), "{why}"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(config(&sb), "[serve\n");
}

#[test]
fn a_share_address_is_saved_beside_the_listening_one_and_removed_with_its_names_when_none() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut shared = settings("0.0.0.0:8470", &["http://nas.local:8470"], &[]);
    shared.share_listen = Some("0.0.0.0:8471".parse().unwrap());
    shared.share_origins = vec!["https://share.example".to_owned()];
    inst.save_serve_settings(&shared).unwrap();
    assert!(
        config(&sb).ends_with(
            "\n\n[serve]\nlisten = \"0.0.0.0:8470\"\norigins = [\"http://nas.local:8470\"]\nshare_listen = \"0.0.0.0:8471\"\nshare_origins = [\"https://share.example\"]\ntrust_proxy = []\n"
        ),
        "{}",
        config(&sb)
    );
    drop(inst);
    assert_eq!(sb.open_read_only().serve_settings().unwrap(), Some(shared.clone()));

    shared.share_listen = None;
    shared.share_origins = Vec::new();
    sb.open().save_serve_settings(&shared).unwrap();
    assert!(!config(&sb).contains("share_"), "{}", config(&sb));
    assert_eq!(sb.open_read_only().serve_settings().unwrap(), Some(shared));
}

#[test]
fn a_file_written_without_a_share_address_is_what_it_was_before_there_was_one() {
    let sb = Sandbox::new();
    sb.open().save_serve_settings(&settings("127.0.0.1:9001", &[], &[])).unwrap();
    let text = config(&sb);
    assert!(
        text.ends_with("\n\n[serve]\nlisten = \"127.0.0.1:9001\"\norigins = []\ntrust_proxy = []\n"),
        "{text}"
    );
    assert!(!text.contains("share"), "{text}");
    // An older file reads as before, and saving it again changes nothing.
    assert_eq!(
        sb.open_read_only().serve_settings().unwrap(),
        Some(settings("127.0.0.1:9001", &[], &[]))
    );
    sb.open().save_serve_settings(&settings("127.0.0.1:9001", &[], &[])).unwrap();
    assert_eq!(config(&sb), text);
}

#[test]
fn a_share_address_of_port_0_is_refused_like_the_listening_one_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut asked = settings("127.0.0.1:9001", &[], &[]);
    asked.share_listen = Some("127.0.0.1:0".parse().unwrap());
    match inst.save_serve_settings(&asked) {
        Err(Error::Rejected(message)) => assert_eq!(message, fotela_core::PORT_ZERO),
        other => panic!("{other:?}"),
    }
    assert_eq!(inst.serve_settings().unwrap(), None);
}
