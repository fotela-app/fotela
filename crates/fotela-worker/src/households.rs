//! The households this worker serves: `<data>/households.json`, each a
//! name the operator gave it and the SHA-256 of its token. The token itself is printed once, in the
//! pairing code, and kept nowhere: 128 random bits, so a plain hash cannot be searched for it.

use crate::identity::{new_token, open_private, write_private};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use subtle::ConstantTimeEq;

/// Which household a connection is of: its token's SHA-256.
pub type Id = [u8; 32];

#[derive(Serialize, Deserialize, Default)]
struct Doc {
    households: Vec<Household>,
}

#[derive(Serialize, Deserialize)]
struct Household {
    label: String,
    token_sha256: String,
}

pub fn id_of(token: &str) -> Id {
    Sha256::digest(token.as_bytes()).into()
}

fn hex(id: &Id) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn path(data: &Path) -> PathBuf {
    data.join("households.json")
}

fn read(data: &Path) -> Result<Doc, String> {
    let path = path(data);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| format!("{} cannot be read", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Doc::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Changes the list, one command at a time: two at once would lose a household.
fn change<T>(data: &Path, change: impl FnOnce(&mut Doc) -> Result<T, String>) -> Result<T, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", data.display());
    std::fs::create_dir_all(data).map_err(failed)?;
    let lock = open_private(&data.join("households.lock")).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut doc = read(data)?;
    let done = change(&mut doc)?;
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    write_private(&path(data), &bytes)?;
    Ok(done)
}

/// Adds the household `label` and gives its token, which is kept nowhere.
pub fn add(data: &Path, label: &str) -> Result<String, String> {
    let usable = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if label.is_empty() || label.len() > 64 || !label.chars().all(usable) {
        return Err("a household's name has 1 to 64 letters, digits, '-', '_' or '.'".into());
    }
    change(data, |doc| {
        if doc.households.iter().any(|h| h.label == label) {
            return Err(format!(
                "there is a household {label} already: remove it first to give it another code"
            ));
        }
        let token = new_token()?;
        doc.households.push(Household {
            label: label.to_owned(),
            token_sha256: hex(&id_of(&token)),
        });
        Ok(token)
    })
}

/// Removes the household `label`: a running worker ends its connections at once.
pub fn remove(data: &Path, label: &str) -> Result<(), String> {
    change(data, |doc| {
        let before = doc.households.len();
        doc.households.retain(|h| h.label != label);
        if doc.households.len() == before {
            return Err(format!("there is no household {label}"));
        }
        Ok(())
    })
}

pub fn labels(data: &Path) -> Result<Vec<String>, String> {
    Ok(read(data)?.households.into_iter().map(|h| h.label).collect())
}

/// The name of the household whose token has the hash `id`, now. The list is read again each time, so
/// that a removal counts at once without starting the worker again; one that cannot be read lets
/// nobody in.
pub fn named(data: &Path, id: &Id) -> Option<String> {
    let doc = match read(data) {
        Ok(doc) => doc,
        Err(why) => {
            eprintln!("fotela-worker: {why}: no household is served");
            return None;
        }
    };
    let id = hex(id);
    // Every entry is looked at, each in constant time.
    doc.households.into_iter().fold(None, |found, h| {
        let same = bool::from(h.token_sha256.as_bytes().ct_eq(id.as_bytes()));
        if same { Some(h.label) } else { found }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_household_is_known_by_its_token_until_it_is_removed_and_the_token_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (add(dir.path(), "one").unwrap(), add(dir.path(), "two").unwrap());
        assert_ne!(one, two);
        assert_eq!(labels(dir.path()).unwrap(), ["one", "two"]);
        assert!(named(dir.path(), &id_of(&one)).as_deref() == Some("one") && named(dir.path(), &id_of(&two)).is_some());
        assert!(named(dir.path(), &id_of("")).is_none(), "no token");
        let kept = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(!kept.contains(&one) && !kept.contains(&two), "only hashes");
        assert!(add(dir.path(), "one").is_err(), "a name is used once");
        remove(dir.path(), "one").unwrap();
        assert!(named(dir.path(), &id_of(&one)).is_none() && named(dir.path(), &id_of(&two)).is_some());
        assert_ne!(add(dir.path(), "one").unwrap(), one, "another token the next time");
        assert!(named(dir.path(), &id_of(&one)).is_none(), "the old one stays out");
        assert!(remove(dir.path(), "three").is_err());
        for bad in ["", "a b", "a/b", &"x".repeat(65)] {
            assert!(add(dir.path(), bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for file in std::fs::read_dir(dir.path()).unwrap().map(|f| f.unwrap()) {
                let mode = file.metadata().unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0, "its owner's only: {:?}", file.path());
            }
        }
    }

    #[test]
    fn a_damaged_list_lets_nobody_in_and_is_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let token = add(dir.path(), "one").unwrap();
        std::fs::write(path(dir.path()), "{\"households\": [").unwrap();
        assert!(named(dir.path(), &id_of(&token)).is_none());
        assert!(add(dir.path(), "two").is_err());
        assert_eq!(std::fs::read(path(dir.path())).unwrap(), b"{\"households\": [");
    }

    #[test]
    fn households_added_at_the_same_moment_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|s| {
            for i in 0..8 {
                let data = dir.path();
                s.spawn(move || add(data, &format!("h{i}")).unwrap());
            }
        });
        assert_eq!(labels(dir.path()).unwrap().len(), 8);
    }
}
