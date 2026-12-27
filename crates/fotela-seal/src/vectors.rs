//! Makes `vectors/vectors.json` again from fixed keys, salts and nonces, byte for byte, and has
//! the second implementation (`vectors/open.py`) open it.

use std::io::Write;
use std::path::Path;
use std::process::Command;

use fotela_protocol::ids::{AssetId, LibraryId};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::keyring::hex;
use crate::keys::{LibraryKey, Scope, Secret, SystemKey};
use crate::{ContainerWriter, Cost, Dice, Keyring, Kind, Next, Records, RecoveryCode, Result, Typed};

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

/// Files of records that a crash or damage left, with how many records are read and what follows.
fn ends(r: &Records, header: &[u8], sealed: &[Vec<u8>]) -> Vec<Value> {
    let whole = sealed.concat();
    let two = sealed[0].len() + sealed[1].len();
    let with = |at: usize, value: u8| {
        let mut file = whole.clone();
        file[at] = value;
        file
    };
    let too_long = [1, 0, 0, 0x11];
    let hash = blake3::hash(&too_long);
    let check = &hash.as_bytes()[..4];
    let cases = [
        ("no record yet", vec![], "end"),
        ("whole", whole.clone(), "end"),
        ("cut between two records", whole[..two].to_vec(), "end"),
        ("cut inside a length", whole[..two + 5].to_vec(), "torn"),
        ("cut inside a nonce", whole[..two + 20].to_vec(), "torn"),
        ("cut inside a tag", whole[..whole.len() - 1].to_vec(), "torn"),
        ("zeros after the last record", [&whole[..], &[0; 100]].concat(), "torn"),
        (
            "the last record's text never arrived",
            [&whole[..two + 8], &vec![0; sealed[2].len() - 8]].concat(),
            "torn",
        ),
        ("a damaged length", with(0, 1), "damaged"),
        ("a damaged text before the last", with(40, whole[40] ^ 1), "damaged"),
        (
            "a sound length past the limit",
            [&whole[..], &too_long, check].concat(),
            "damaged",
        ),
        (
            "zeros, and then something",
            [&whole[..two], &[0; 100], &[1]].concat(),
            "damaged",
        ),
    ];
    let read = |bytes: &[u8]| {
        let (mut left, mut n) = (bytes, 0);
        loop {
            match r.next(n, &mut left) {
                Ok(Next::Record(..)) => n += 1,
                Ok(Next::End) => return (n, "end"),
                Ok(Next::Torn) => return (n, "torn"),
                Err(_) => return (n, "damaged"),
            }
        }
    };
    let case = |(what, bytes, want): (&str, Vec<u8>, &str)| {
        let (records, end) = read(&bytes);
        assert_eq!(end, want, "{what}");
        json!({"what": what, "file": hex(&[header, &bytes].concat()), "records": records, "end": end})
    };
    cases.into_iter().map(case).collect()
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

    let external: Vec<Value> = [1, u128::MAX]
        .into_iter()
        .map(AssetId::from_u128)
        .map(|id| json!({"asset_id": id, "name": library.external_sidecar_id(&id)}))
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
    let header = segment.header().to_vec();
    let sealed: Vec<Vec<u8>> = texts
        .iter()
        .zip(0..)
        .map(|(text, number)| segment.seal_rolled(number, text.as_bytes(), dice).unwrap())
        .collect();
    let file = [&header[..], &sealed.concat()].concat();
    let ends = ends(&segment, &header, &sealed);
    let records = json!({"whose": "library", "kind": 5, "name": "seg-000000004097", "texts": texts, "file": hex(&file)});

    let dice: &mut Dice = &mut counted();
    let code = RecoveryCode::rolled(dice).unwrap();
    let passphrase = "nine green bicycles sing";
    let (mut ring, master) = Keyring::rolled(&Typed::new(passphrase).new_passphrase().unwrap(), &code, Cost::REAL, dice).unwrap();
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
        "database_key": hex(&*SystemKey(Secret(SK)).database_key()),
        "names": names, "derived_names": derived, "external_sidecar_names": external,
        "containers": containers, "records": records, "ends": ends, "keyring": keyring,
    })
}

#[test]
fn the_vectors_are_made_again_byte_for_byte() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors/vectors.json");
    let made = all();
    if std::env::var_os("FOTELA_WRITE_VECTORS").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&made).unwrap() + "\n").unwrap();
    }
    // As values: the order of the keys in the text depends on a feature of serde_json.
    let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(
        made == kept,
        "the format changed: vectors/vectors.json is not what this code makes"
    );
}

/// Runs only where `FOTELA_PYTHON` names a Python with the package `cryptography`; with
/// `FOTELA_TEST_VECTORS=works` it has to.
#[test]
fn the_second_implementation_opens_every_vector_and_makes_it_again() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors/open.py");
    let Some(python) = std::env::var_os("FOTELA_PYTHON") else {
        let required = std::env::var("FOTELA_TEST_VECTORS").is_ok_and(|v| v == "works");
        assert!(!required, "FOTELA_TEST_VECTORS=works, but FOTELA_PYTHON names no Python");
        eprintln!("the second implementation: NOT TESTED (FOTELA_PYTHON is not set)");
        return;
    };
    let run = Command::new(&python).arg("-I").arg(&script).output().unwrap();
    let said = String::from_utf8_lossy(&run.stdout).into_owned() + &String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}");
    eprintln!("{said}");
}
