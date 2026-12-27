//! Removing a file from a watched folder: only once the library provably
//! holds it, and only if it is still the file that was listed.

use crate::common;

use common::*;
use fotela_core::watch::Entry;
use fotela_core::watch::remove::{Removal, read_back, remove_one, remove_sources};
use fotela_core::{FileOutcome, Instance};
use fotela_protocol::{ContentHash, LibraryId};
use std::path::{Path, PathBuf};

struct Phone {
    sandbox: Sandbox,
    inst: Instance,
    lib: LibraryId,
    dir: PathBuf,
}

fn phone() -> Phone {
    let sandbox = Sandbox::new();
    let dir = sandbox.dir.path().join("phone");
    std::fs::create_dir_all(&dir).unwrap();
    let inst = sandbox.open();
    let lib = inst.library("family").unwrap().library_id.clone();
    Phone { sandbox, inst, lib, dir }
}

fn entry(dir: &Path, rel: &str) -> Entry {
    let meta = std::fs::metadata(dir.join(rel)).unwrap();
    let modified = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap();
    Entry {
        path: rel.to_owned(),
        size: meta.len(),
        modified_ns: modified.as_nanos() as i64,
    }
}

impl Phone {
    /// Put photo `n` in the folder as `rel` and import it from there.
    fn imported(&self, rel: &str, n: u32) -> (Entry, ContentHash) {
        let path = self.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, photo(n)).unwrap();
        let files = self.inst.import_units(&self.lib, vec![vec![path]]).unwrap();
        assert_eq!(files[0].outcome, FileOutcome::Imported);
        (entry(&self.dir, rel), files[0].content_hash.clone().unwrap())
    }
    fn remove(&self, files: &[(Entry, ContentHash)]) -> Vec<Removal> {
        let removals = remove_sources(&self.inst, &self.lib, &self.dir, files).unwrap();
        let each = removals.into_iter().zip(files);
        each.map(|(removal, file)| match removal {
            Removal::NotReadBack => self.read_back_and_remove(file),
            removal => removal,
        })
        .collect()
    }
    /// What the watcher does with a file whose original is in a storage.
    fn read_back_and_remove(&self, (entry, hash): &(Entry, ContentHash)) -> Removal {
        let at = self.sandbox.locator_of(hash);
        let read = read_back(&self.inst.stores_beside().unwrap(), &self.lib, &at, hash);
        remove_one(&self.inst, &self.lib, &self.dir, entry, hash, Some((&at, read))).unwrap()
    }
    fn stored(&self) -> PathBuf {
        let mut originals = self.sandbox.original_files();
        assert_eq!(originals.len(), 1);
        originals.remove(0)
    }
}

#[test]
fn a_file_is_removed_once_its_stored_original_reads_back_the_same() {
    let phone = phone();
    let file = phone.imported("2026/a.jpg", 1);
    assert_eq!(phone.remove(&[file]), [Removal::Removed]);
    assert!(!phone.dir.join("2026/a.jpg").exists());
    assert_eq!(
        phone.sandbox.original_bytes(&phone.stored()),
        photo(1),
        "the library holds its bytes"
    );
}

#[test]
fn a_file_stays_when_the_stored_original_is_damaged() {
    let phone = phone();
    let file = phone.imported("a.jpg", 1);
    let mut bytes = std::fs::read(phone.stored()).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(phone.stored(), &bytes).unwrap();

    assert_eq!(
        phone.remove(&[file]),
        [Removal::Kept("the stored original does not match".into())]
    );
    assert_eq!(
        std::fs::read(phone.dir.join("a.jpg")).unwrap(),
        photo(1),
        "the only good copy is still there"
    );
}

#[test]
fn a_file_stays_when_the_stored_original_is_gone() {
    let phone = phone();
    let file = phone.imported("a.jpg", 1);
    std::fs::remove_file(phone.stored()).unwrap();
    assert_eq!(
        phone.remove(&[file]),
        [Removal::Kept("the stored original does not match".into())]
    );
    assert!(phone.dir.join("a.jpg").exists());
}

#[test]
fn a_file_that_changed_since_it_was_listed_stays() {
    let phone = phone();
    let (listed, hash) = phone.imported("a.jpg", 1);

    // Other content of another size.
    std::fs::write(phone.dir.join("a.jpg"), photo(22)).unwrap();
    assert_ne!(
        entry(&phone.dir, "a.jpg").size,
        listed.size,
        "the test needs pictures of two sizes"
    );
    assert_eq!(phone.remove(&[(listed.clone(), hash.clone())]), [Removal::Changed]);
    assert_eq!(std::fs::read(phone.dir.join("a.jpg")).unwrap(), photo(22));

    // The same size, another time.
    std::fs::write(phone.dir.join("a.jpg"), photo(1)).unwrap();
    let earlier = Entry {
        modified_ns: entry(&phone.dir, "a.jpg").modified_ns - 1_000_000_000,
        ..listed.clone()
    };
    assert_eq!(phone.remove(&[(earlier, hash.clone())]), [Removal::Changed]);
    assert!(phone.dir.join("a.jpg").exists());

    // Gone.
    std::fs::remove_file(phone.dir.join("a.jpg")).unwrap();
    assert_eq!(phone.remove(&[(listed, hash)]), [Removal::Changed]);
}

#[test]
fn a_file_the_library_does_not_hold_stays() {
    let phone = phone();
    std::fs::write(phone.dir.join("a.jpg"), photo(1)).unwrap();
    let never_imported = ContentHash::from_bytes(&[9; 32]);
    assert_eq!(
        phone.remove(&[(entry(&phone.dir, "a.jpg"), never_imported)]),
        [Removal::Kept("the library does not hold this file".into())]
    );
    assert!(phone.dir.join("a.jpg").exists());
}

#[test]
fn a_file_in_another_library_only_stays() {
    let phone = phone();
    let (listed, hash) = phone.imported("a.jpg", 1);
    let elsewhere = LibraryId::from_u128(77);
    assert_eq!(
        remove_sources(&phone.inst, &elsewhere, &phone.dir, &[(listed, hash)]).unwrap(),
        [Removal::Kept("the library does not hold this file".into())]
    );
    assert!(phone.dir.join("a.jpg").exists());
}

#[test]
fn directories_are_left_alone() {
    let phone = phone();
    let file = phone.imported("2026/11/a.jpg", 1);
    assert_eq!(phone.remove(&[file]), [Removal::Removed]);
    assert!(phone.dir.join("2026/11").is_dir(), "the emptied folders stay");
    assert!(phone.dir.is_dir());
}

#[test]
fn each_file_gets_its_own_answer_in_order() {
    let phone = phone();
    let good = phone.imported("a.jpg", 1);
    std::fs::write(phone.dir.join("b.jpg"), photo(2)).unwrap();
    let unknown = (entry(&phone.dir, "b.jpg"), ContentHash::from_bytes(&[9; 32]));
    assert_eq!(
        phone.remove(&[unknown, good]),
        [Removal::Kept("the library does not hold this file".into()), Removal::Removed]
    );
    assert!(phone.dir.join("b.jpg").exists());
    assert!(!phone.dir.join("a.jpg").exists());
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_put_in_the_files_place_is_not_removed() {
    let phone = phone();
    let (listed, hash) = phone.imported("a.jpg", 1);
    let elsewhere = phone.sandbox.dir.path().join("elsewhere.jpg");
    std::fs::rename(phone.dir.join("a.jpg"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, phone.dir.join("a.jpg")).unwrap();

    assert_eq!(phone.remove(&[(listed, hash)]), [Removal::Changed]);
    assert!(phone.dir.join("a.jpg").is_symlink());
    assert!(elsewhere.exists());
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_that_looks_like_the_listed_file_is_not_removed() {
    let phone = phone();
    let (_, hash) = phone.imported("a.jpg", 1);
    let elsewhere = phone.sandbox.dir.path().join("elsewhere.jpg");
    std::fs::rename(phone.dir.join("a.jpg"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, phone.dir.join("a.jpg")).unwrap();
    // Listed with the link's own size and time, so only the type can tell.
    let meta = std::fs::symlink_metadata(phone.dir.join("a.jpg")).unwrap();
    let listed = Entry {
        path: "a.jpg".into(),
        size: meta.len(),
        modified_ns: meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i64,
    };
    assert_eq!(phone.remove(&[(listed, hash)]), [Removal::Changed]);
    assert!(phone.dir.join("a.jpg").is_symlink());
}

#[cfg(unix)]
#[test]
fn a_file_below_a_symbolic_link_to_a_folder_is_not_removed() {
    let phone = phone();
    let (_, hash) = phone.imported("real/a.jpg", 1);
    std::os::unix::fs::symlink(phone.dir.join("real"), phone.dir.join("link")).unwrap();
    let listed = Entry {
        path: "link/a.jpg".into(),
        ..entry(&phone.dir, "real/a.jpg")
    };
    assert_eq!(phone.remove(&[(listed, hash)]), [Removal::Changed]);
    assert!(phone.dir.join("real/a.jpg").exists());
}

#[test]
fn a_path_that_leaves_the_folder_is_not_removed() {
    let phone = phone();
    let (listed, hash) = phone.imported("a.jpg", 1);
    let inner = phone.dir.join("inner");
    std::fs::create_dir(&inner).unwrap();
    let outside = Entry {
        path: "inner/../a.jpg".into(),
        ..listed.clone()
    };
    assert_eq!(phone.remove(&[(outside, hash.clone())]), [Removal::Changed]);
    let absolute = Entry {
        path: phone.dir.join("a.jpg").to_string_lossy().into_owned(),
        ..listed
    };
    assert_eq!(phone.remove(&[(absolute, hash)]), [Removal::Changed]);
    assert!(phone.dir.join("a.jpg").exists());
}

#[test]
fn a_directory_in_the_files_place_is_not_removed() {
    let phone = phone();
    let (_, hash) = phone.imported("a.jpg", 1);
    std::fs::remove_file(phone.dir.join("a.jpg")).unwrap();
    std::fs::create_dir(phone.dir.join("a.jpg")).unwrap();
    // Listed with the directory's own size and time, so only the type can tell.
    let listed = entry(&phone.dir, "a.jpg");
    assert_eq!(phone.remove(&[(listed, hash)]), [Removal::Changed]);
    assert!(phone.dir.join("a.jpg").is_dir());
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_removed_stays_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let phone = phone();
    let file = phone.imported("locked/a.jpg", 1);
    let locked = phone.dir.join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let outcome = phone.remove(&[file]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();

    if !locked.join("a.jpg").exists() {
        // Running as root: permissions do not hold anything back.
        println!("NOT TESTED: this user can remove files from a read-only folder");
        return;
    }
    assert!(
        matches!(&outcome[0], Removal::Kept(why) if why.starts_with("could not be removed: ")),
        "{outcome:?}"
    );
}

#[test]
fn a_file_edited_without_changing_its_size_or_time_stays() {
    let phone = phone();
    let (listed, hash) = phone.imported("a.jpg", 1);
    let path = phone.dir.join("a.jpg");
    let when = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut bytes = photo(1);
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(when)
        .unwrap();
    assert_eq!(entry(&phone.dir, "a.jpg"), listed, "the test needs the same size and time");

    assert_eq!(phone.remove(&[(listed, hash)]), [Removal::Changed]);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "the edited file is the only copy of the edit"
    );
}

#[test]
fn a_file_whose_content_is_in_the_trash_stays() {
    let phone = phone();
    let (entry, hash) = phone.imported("a.jpg", 1);
    let op = fotela_protocol::Op::AssetTrash {
        assets: phone.sandbox.asset_ids(),
    };
    phone.inst.submit("family", op, None, "user:test").unwrap();
    let out = phone.remove(&[(entry, hash)]);
    assert!(matches!(&out[0], Removal::Kept(why) if why.contains("trash")), "{out:?}");
    assert!(phone.dir.join("a.jpg").exists());
}
