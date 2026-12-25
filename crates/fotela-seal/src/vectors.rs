//! Makes `vectors/vectors.json` again from fixed keys, salts and nonces, byte for byte, and has
//! the second implementation (`vectors/open.py`) open it.

use std::io::Write;
use std::path::Path;
use std::process::Command;

use fotela_protocol::ids::LibraryId;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::keyring::hex;
use crate::keys::{LibraryKey, Scope, Secret, SystemKey};
use crate::{ContainerWriter, Dice, Keyring, Kind, Records, RecoveryCode, Result, Typed};

const DEK: [u8; 32] = [0x42; 32];
const SK: [u8; 32] = [0x53; 32];

pub(crate) fn library_id() -> LibraryId {
    LibraryId::from_u128(0x0193_7C1E_0123_4567_89AB_CDEF_0123_4567)
}

pub(crate) fn scope() -> Scope {
    Scope::library(&library_id(), &LibraryKey(Secret(DEK)))
}

/// Content for a length: every chunk of it differs from the others.
pub(crate) fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i ^ (i >> 8) ^ (i >> 16)) as u8).collect()
}

/// 0, 1, 2, … in place of random bytes.
fn counted() -> impl FnMut(&mut [u8]) -> Result<()> {
    let mut next = 0_u8;
    move |out| {
        for b in out {
            *b = next;
            next = next.wrapping_add(1);
        }
        Ok(())
    }
}

fn container(scope: &Scope, kind: Kind, name: &str, plain: &[u8]) -> Vec<u8> {
    let dice: &mut Dice = &mut counted();
    let mut w = ContainerWriter::rolled(scope, kind, name, Vec::new(), dice).unwrap();
    w.write_all(plain).unwrap();
    w.finish().unwrap()
}

fn all() -> Value {
    let (library, system) = (scope(), Scope::system(&SystemKey(Secret(SK))));
    let hash = |n: u8| *blake3::hash(&[n]).as_bytes();

    let names: Vec<Value> = [(1, 0), (1, 1), (2, 0)]
        .into_iter()
        .map(|(n, purged)| json!({"content_hash": hex(&hash(n)), "purged": purged, "blob_id": library.blob_id(&hash(n), purged)}))
        .collect();
    let derived: Vec<Value> = ["256", "faces-3"]
        .into_iter()
        .map(|kind| json!({"content_hash": hex(&hash(1)), "kind": kind, "derived_id": library.derived_id(&hash(1), kind)}))
        .collect();

    let blob = library.blob_id(&hash(1), 0);
    let thumbnail = format!("256/{}", library.derived_id(&hash(1), "256"));
    let mut containers = Vec::new();
    let chunk = 1 << 20;
    for (whose, kind, name, len) in [
        ("library", Kind::Original, blob.as_str(), 0),
        ("library", Kind::Original, blob.as_str(), 1),
        ("library", Kind::Original, blob.as_str(), chunk - 1),
        ("library", Kind::Original, blob.as_str(), chunk),
        ("library", Kind::Original, blob.as_str(), chunk + 1),
        ("library", Kind::Original, blob.as_str(), 3 * chunk),
        ("library", Kind::Sidecar, blob.as_str(), 100),
        ("library", Kind::Derived, thumbnail.as_str(), 100),
        ("library", Kind::Document, "library.json", 100),
        ("library", Kind::Segment, "seg-000000000001", 100),
        ("library", Kind::Upload, "u-01JDXK3M8Q4T7W2N5R9B6C0FHZ.json", 100),
        ("system", Kind::Document, "meta/system/accounts.json", 100),
    ] {
        let scope = if whose == "library" { &library } else { &system };
        let file = container(scope, kind, name, &content(len));
        let mut one = json!({
            "whose": whose, "kind": kind as u8, "name": name, "length": len,
            "size": file.len(), "sha256": hex(&Sha256::digest(&file)),
        });
        // The long ones are the digest only.
        if len <= 100 {
            one["file"] = hex(&file).into();
        }
        containers.push(one);
    }

    let dice: &mut Dice = &mut counted();
    let segment = Records::rolled(&library, Kind::Segment, "seg-000000004097", dice).unwrap();
    let texts = ["{\"seq\":4097}", "", "{\"seq\":4099,\"note\":\"é\"}"];
    let mut file = segment.header().to_vec();
    for (text, number) in texts.iter().zip(0..) {
        file.extend(segment.seal_rolled(number, text.as_bytes(), dice).unwrap());
    }
    let records = json!({"whose": "library", "kind": 5, "name": "seg-000000004097", "texts": texts, "file": hex(&file)});

    let dice: &mut Dice = &mut counted();
    let code = RecoveryCode::rolled(dice).unwrap();
    let passphrase = "nine green bicycles sing";
    let (mut ring, master) = Keyring::rolled(&Typed::new(passphrase), &code, dice).unwrap();
    let dek = ring.add_rolled(&master, &library_id(), dice).unwrap();
    let keyring = json!({
        "passphrase": passphrase, "recovery_code": *code.grouped(),
        "master_key": hex(&master.0.0), "system_key": hex(&ring.system_key(&master).unwrap().0.0),
        "library_key": hex(&dek.0.0),
        "file": serde_json::from_slice::<Value>(&ring.to_bytes()).unwrap(),
    });

    json!({
        "about": "Made by `cargo test -p fotela-seal` (src/vectors.rs). Byte i of a content is (i ^ i >> 8 ^ i >> 16) & 255.",
        "version": crate::VERSION,
        "library_id": library_id(), "library_key": hex(&DEK), "system_key": hex(&SK),
        "database_key": hex(&SystemKey(Secret(SK)).database_key()),
        "names": names, "derived_names": derived, "containers": containers, "records": records, "keyring": keyring,
    })
}

#[test]
fn the_vectors_are_made_again_byte_for_byte() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors/vectors.json");
    let made = serde_json::to_string_pretty(&all()).unwrap() + "\n";
    if std::env::var_os("FOTELA_WRITE_VECTORS").is_some() {
        std::fs::write(&path, &made).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(
        made == kept,
        "the format changed: vectors/vectors.json is not what this code makes"
    );
}

/// Needs Python with the package `cryptography`: `FOTELA_PYTHON` names it, and with
/// `FOTELA_TEST_VECTORS=works` this fails where it cannot run.
#[test]
fn the_second_implementation_opens_every_vector_and_makes_it_again() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors/open.py");
    let python = std::env::var_os("FOTELA_PYTHON").unwrap_or_else(|| "python3".into());
    let required = std::env::var("FOTELA_TEST_VECTORS").is_ok_and(|v| v == "works");
    let there = Command::new(&python)
        .args(["-I", "-c", "from cryptography.hazmat.primitives.kdf import argon2"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !there {
        assert!(!required, "FOTELA_TEST_VECTORS=works, but Python has no `cryptography`");
        eprintln!("the second implementation: NOT TESTED (no Python with `cryptography`)");
        return;
    }
    let run = Command::new(&python).arg("-I").arg(&script).output().unwrap();
    let said = String::from_utf8_lossy(&run.stdout).into_owned() + &String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}");
    eprintln!("{said}");
}
