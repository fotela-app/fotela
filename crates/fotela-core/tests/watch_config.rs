//! The list of watched folders: remembered, written as documented, and
//! refused for every folder that would be dangerous to watch.

use crate::common;
use common::*;
use fotela_core::watch::config::Named;
use fotela_core::{Error, Instance, Resolved};
use std::fs;
use std::path::PathBuf;

fn phone(sb: &Sandbox, name: &str) -> PathBuf {
    let dir = sb.dir.path().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// What a caller hands `watch_add`: the folders of the external libraries
/// and the watched folders, resolved.
fn roots(inst: &Instance) -> Resolved {
    Resolved::around(inst.libraries(), &inst.watch_folders().unwrap())
}

/// `dir` as a caller hands it to `watch_change` and `watch_remove`.
fn named(inst: &Instance, dir: &std::path::Path) -> Named {
    Named::among(dir, &inst.watch_folders().unwrap())
}

fn rejected(result: fotela_core::Result<impl std::fmt::Debug>) -> String {
    match result {
        Err(Error::Rejected(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_watched_folder_is_remembered_across_opens() {
    let sb = Sandbox::new();
    let dir = phone(&sb, "phone");
    let inst = sb.open();
    let added = inst.watch_add(&Named::look(&dir), "family", true, &roots(&inst)).unwrap();
    drop(inst);
    assert_eq!(added.dir, fs::canonicalize(&dir).unwrap().to_str().unwrap());
    assert!(added.delete_after_import);
    assert_eq!(sb.open().watch_folders().unwrap(), vec![added]);
}

#[test]
fn the_document_is_the_documented_json() {
    let sb = Sandbox::new();
    let dir = phone(&sb, "phone");
    let inst = sb.open();
    let added = inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)).unwrap();
    drop(inst);
    let text = fs::read_to_string(sb.data().join("watch.json")).unwrap();
    assert!(text.ends_with("}\n"));
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["v"], 1);
    let folder = &v["folders"][0];
    assert_eq!(folder["dir"], added.dir.as_str());
    assert_eq!(folder["library_id"], added.library_id.to_string());
    assert_eq!(folder["delete_after_import"], false);
    assert_eq!(v["folders"].as_array().unwrap().len(), 1);
}

#[test]
fn no_document_means_no_watched_folders() {
    let sb = Sandbox::new();
    assert!(!sb.data().join("watch.json").exists());
    assert!(sb.open().watch_folders().unwrap().is_empty());
}

#[test]
fn a_folder_that_does_not_exist_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let why = rejected(inst.watch_add(&Named::look(&sb.dir.path().join("nowhere")), "family", false, &roots(&inst)));
    assert!(why.ends_with(": not a folder that can be read"), "{why}");
    let file = sb.write("a.jpg", &photo(1));
    let why = rejected(inst.watch_add(&Named::look(&file), "family", false, &roots(&inst)));
    assert!(why.ends_with(": not a folder that can be read"), "{why}");
    assert!(inst.watch_folders().unwrap().is_empty());
}

#[test]
fn the_data_directory_and_folders_inside_or_around_it_are_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    for dir in [sb.data(), sb.data().join("originals"), sb.dir.path().to_owned()] {
        let why = rejected(inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)));
        assert_eq!(why, "the watched folder and the data directory must not contain one another");
    }
    assert!(inst.watch_folders().unwrap().is_empty());
}

#[test]
fn an_external_library_is_refused_as_the_target() {
    let sb = Sandbox::with_external();
    let inst = sb.open();
    let dir = phone(&sb, "phone");
    let why = rejected(inst.watch_add(&Named::look(&dir), "shared", false, &roots(&inst)));
    assert_eq!(
        why,
        "library shared is an external library: a watched folder cannot import into it"
    );
    assert!(inst.watch_folders().unwrap().is_empty());
}

#[test]
fn the_folder_of_an_external_library_is_refused() {
    let sb = Sandbox::with_external();
    let inst = sb.open();
    let inside = sb.external().join("trip");
    fs::create_dir_all(&inside).unwrap();
    for dir in [sb.external(), inside] {
        let why = rejected(inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)));
        assert_eq!(
            why,
            format!("{} overlaps the folder of the external library shared", dir.display())
        );
    }
    assert!(inst.watch_folders().unwrap().is_empty());
}

/// A folder `mnt/pics` recorded as an external library's while `mnt` was a
/// folder, and `mnt` made a link to `disk` since (a share mounted elsewhere):
/// the library's files are read from `disk/pics` now. Returns `disk/pics`.
#[cfg(unix)]
fn external_moved_behind_a_link(sb: &Sandbox, inst: &mut Instance) -> PathBuf {
    let base = fs::canonicalize(sb.dir.path()).unwrap();
    let (mnt, disk) = (base.join("mnt"), base.join("disk"));
    fs::create_dir_all(mnt.join("pics")).unwrap();
    fs::create_dir_all(disk.join("pics/drop")).unwrap();
    let folder = fotela_core::ExternalFolder::check(&mnt.join("pics")).unwrap();
    inst.create_external_library("trips", None, &folder, &Resolved::default())
        .unwrap();
    fs::rename(&mnt, base.join("old")).unwrap();
    std::os::unix::fs::symlink(&disk, &mnt).unwrap();
    disk.join("pics")
}

#[cfg(unix)]
#[test]
fn a_folder_inside_an_external_library_reached_through_a_link_made_since_is_refused() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    let drop = external_moved_behind_a_link(&sb, &mut inst).join("drop");
    let why = rejected(inst.watch_add(&Named::look(&drop), "family", true, &roots(&inst)));
    assert_eq!(
        why,
        format!("{} overlaps the folder of the external library trips", drop.display())
    );
    assert!(inst.watch_folders().unwrap().is_empty());
    // The control: compared as recorded alone, it would have been watched.
    inst.watch_add(&Named::look(&drop), "family", true, &Resolved::default())
        .unwrap();
}

/// `path` by its second name on macOS: `/private` and everything under it is
/// also `/System/Volumes/Data/private` (a firmlink, which resolving links
/// leaves as it is), so the two paths differ and the folder is one.
#[cfg(target_os = "macos")]
fn by_its_other_name(path: &std::path::Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap();
    assert!(canonical.starts_with("/private"), "{}", canonical.display());
    let other = std::path::Path::new("/System/Volumes/Data").join(canonical.strip_prefix("/").unwrap());
    assert_eq!(fs::canonicalize(&other).unwrap(), other, "resolving keeps the other name");
    other
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_inside_an_external_library_or_the_data_directory_by_another_name_is_refused() {
    let sb = Sandbox::with_external();
    let inst = sb.open();
    let drop = sb.external().join("drop");
    fs::create_dir_all(&drop).unwrap();
    let drop = by_its_other_name(&drop);
    let why = rejected(inst.watch_add(&Named::look(&drop), "family", true, &roots(&inst)));
    assert_eq!(
        why,
        format!("{} overlaps the folder of the external library shared", drop.display())
    );
    let inbox = by_its_other_name(&sb.data().join("originals"));
    let why = rejected(inst.watch_add(&Named::look(&inbox), "family", true, &roots(&inst)));
    assert_eq!(why, "the watched folder and the data directory must not contain one another");
    assert!(inst.watch_folders().unwrap().is_empty());

    // Two names for one watched folder, and a folder around it.
    let phone = phone(&sb, "phones/anna");
    let watched = inst.watch_add(&Named::look(&phone), "family", false, &roots(&inst)).unwrap();
    for dir in [by_its_other_name(&phone), by_its_other_name(&sb.dir.path().join("phones"))] {
        let why = rejected(inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)));
        assert!(
            why.ends_with(&format!(" overlaps the watched folder {}", watched.dir)),
            "{why}"
        );
    }
    assert_eq!(inst.watch_folders().unwrap(), vec![watched]);
}

#[test]
fn a_folder_watched_already_or_overlapping_one_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let dir = phone(&sb, "phone");
    let child = dir.join("camera");
    fs::create_dir_all(&child).unwrap();
    let added = inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)).unwrap();
    let before = inst.watch_folders().unwrap();

    let why = rejected(inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)));
    assert_eq!(why, format!("{} is already watched", dir.display()));
    let why = rejected(inst.watch_add(&Named::look(&child), "family", false, &roots(&inst)));
    assert_eq!(why, format!("{} overlaps the watched folder {}", child.display(), added.dir));
    inst.watch_remove(&named(&inst, &dir)).unwrap();
    inst.watch_add(&Named::look(&child), "family", false, &roots(&inst)).unwrap();
    let before_parent = inst.watch_folders().unwrap();
    let why = rejected(inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)));
    assert!(why.contains("overlaps the watched folder"), "{why}");
    assert_eq!(inst.watch_folders().unwrap(), before_parent);
    assert_eq!(before.len(), 1);
}

#[test]
fn a_sibling_whose_name_starts_the_same_is_accepted() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let a = inst
        .watch_add(&Named::look(&phone(&sb, "phone")), "family", false, &roots(&inst))
        .unwrap();
    let b = inst
        .watch_add(&Named::look(&phone(&sb, "phone2")), "family", false, &roots(&inst))
        .unwrap();
    assert_eq!(inst.watch_folders().unwrap(), vec![a, b]);
}

#[test]
fn removing_a_watch_keeps_the_assets_and_forgets_what_was_seen() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let assets = sb.asset_ids();
    assert!(!assets.is_empty());
    let folder = inst
        .watch_add(&Named::look(&phone(&sb, "phone")), "family", false, &roots(&inst))
        .unwrap();
    inst.watch_remember(
        &folder.dir,
        &[(
            "a.jpg".into(),
            fotela_index::WatchSeen {
                size: 1,
                modified_ns: 1,
                outcome: "skipped".into(),
                reason: Some("x".into()),
                content_hash: None,
            },
        )],
    )
    .unwrap();
    assert_eq!(inst.watch_seen(&folder.dir).unwrap().len(), 1);
    let removed = inst.watch_remove(&named(&inst, &sb.dir.path().join("phone"))).unwrap();
    assert_eq!(removed, folder);
    assert!(inst.watch_seen(&folder.dir).unwrap().is_empty());
    assert!(inst.watch_folders().unwrap().is_empty());
    assert!(
        sb.data().join("watch.json").is_file(),
        "an empty list is written, not deleted"
    );
    assert_eq!(sb.asset_ids(), assets);
}

#[test]
fn removing_a_folder_that_is_gone_from_disk_works_by_its_recorded_name() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let dir = phone(&sb, "phone");
    let folder = inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)).unwrap();
    fs::remove_dir(&dir).unwrap();
    let removed = inst.watch_remove(&named(&inst, &PathBuf::from(&folder.dir))).unwrap();
    assert_eq!(removed, folder);
    assert!(inst.watch_folders().unwrap().is_empty());
}

/// The server looks at a folder off its writer thread; the writer job finds
/// it by what was found then and looks at nothing, so a share that hangs
/// holds up the request, not the writer.
#[cfg(unix)]
#[test]
fn a_folder_named_by_a_link_is_found_by_where_the_link_led_when_it_was_looked_at_without_looking_again() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let dir = phone(&sb, "phone");
    let folder = inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)).unwrap();
    let link = sb.dir.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let (change, remove) = (named(&inst, &link), named(&inst, &link));
    // Looked at now, the link would lead nowhere.
    fs::remove_file(&link).unwrap();
    let on = inst.watch_change(&change, true, &roots(&inst)).unwrap();
    assert_eq!((on.dir.as_str(), on.delete_after_import), (folder.dir.as_str(), true));
    assert_eq!(inst.watch_remove(&remove).unwrap().dir, folder.dir);
    assert!(inst.watch_folders().unwrap().is_empty());
}

#[test]
fn removing_a_folder_that_is_not_watched_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let watched = inst
        .watch_add(&Named::look(&phone(&sb, "phone")), "family", false, &roots(&inst))
        .unwrap();
    let other = phone(&sb, "other");
    let why = rejected(inst.watch_remove(&named(&inst, &other)));
    assert_eq!(why, format!("{} is not a watched folder", other.display()));
    assert_eq!(inst.watch_folders().unwrap(), vec![watched]);
}

#[test]
fn turning_the_switch_changes_only_the_switch_and_keeps_what_was_seen() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let dir = phone(&sb, "phone");
    let other = inst
        .watch_add(&Named::look(&phone(&sb, "other")), "family", false, &roots(&inst))
        .unwrap();
    let folder = inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)).unwrap();
    let seen = fotela_index::WatchSeen {
        size: 1,
        modified_ns: 1,
        outcome: "imported".into(),
        reason: None,
        content_hash: None,
    };
    inst.watch_remember(&folder.dir, &[("a.jpg".into(), seen)]).unwrap();

    let on = inst.watch_change(&named(&inst, &dir), true, &roots(&inst)).unwrap();
    assert_eq!(
        on,
        fotela_core::watch::WatchFolder {
            delete_after_import: true,
            ..folder.clone()
        }
    );
    assert_eq!(inst.watch_folders().unwrap(), vec![other.clone(), on]);
    assert_eq!(inst.watch_seen(&folder.dir).unwrap().len(), 1, "what was seen stays");
    // By the name recorded, as the page sends it.
    let off = inst
        .watch_change(&named(&inst, &PathBuf::from(&folder.dir)), false, &roots(&inst))
        .unwrap();
    assert_eq!(off, folder);
    assert_eq!(inst.watch_folders().unwrap(), vec![other, folder]);
}

/// `disk/pics/drop` watched without the delete switch while `mnt` was a
/// folder of its own, and the external library `trips` over `mnt/pics`;
/// `mnt` a link to `disk` since (a share mounted elsewhere): the watched
/// folder lies inside the library's folder now.
#[cfg(unix)]
#[test]
fn turning_deletion_on_for_a_folder_inside_an_external_library_is_refused_and_turning_it_off_never_is() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    let base = fs::canonicalize(sb.dir.path()).unwrap();
    let (mnt, disk) = (base.join("mnt"), base.join("disk"));
    fs::create_dir_all(mnt.join("pics")).unwrap();
    fs::create_dir_all(disk.join("pics/drop")).unwrap();
    let folder = fotela_core::ExternalFolder::check(&mnt.join("pics")).unwrap();
    inst.create_external_library("trips", None, &folder, &roots(&inst)).unwrap();
    let drop = disk.join("pics/drop");
    let watched = inst.watch_add(&Named::look(&drop), "family", false, &roots(&inst)).unwrap();
    fs::rename(&mnt, base.join("old")).unwrap();
    std::os::unix::fs::symlink(&disk, &mnt).unwrap();
    let before = fs::read(sb.data().join("watch.json")).unwrap();

    for asked in [Named::look(&drop), named(&inst, &drop)] {
        let why = rejected(inst.watch_change(&asked, true, &roots(&inst)));
        assert_eq!(
            why,
            format!("{} overlaps the folder of the external library trips", watched.dir)
        );
    }
    assert_eq!(fs::read(sb.data().join("watch.json")).unwrap(), before, "nothing written");
    let off = inst.watch_change(&named(&inst, &drop), false, &Resolved::default()).unwrap();
    assert_eq!(off, watched);
}

#[test]
fn changing_a_folder_that_is_not_watched_is_refused_and_writes_nothing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let watched = inst
        .watch_add(&Named::look(&phone(&sb, "phone")), "family", false, &roots(&inst))
        .unwrap();
    let before = fs::read(sb.data().join("watch.json")).unwrap();
    let other = phone(&sb, "other");
    let why = rejected(inst.watch_change(&named(&inst, &other), true, &roots(&inst)));
    assert_eq!(why, format!("{} is not a watched folder", other.display()));
    assert_eq!(inst.watch_folders().unwrap(), vec![watched]);
    assert_eq!(fs::read(sb.data().join("watch.json")).unwrap(), before);
}

#[test]
fn a_read_only_instance_can_list_but_not_change() {
    let sb = Sandbox::new();
    let dir = phone(&sb, "phone");
    let inst = sb.open();
    let added = inst.watch_add(&Named::look(&dir), "family", false, &roots(&inst)).unwrap();
    drop(inst);
    let ro: Instance = sb.open_read_only();
    assert_eq!(ro.watch_folders().unwrap(), vec![added.clone()]);
    assert!(
        ro.watch_add(&Named::look(&phone(&sb, "phone2")), "family", false, &roots(&ro))
            .is_err()
    );
    assert!(ro.watch_remove(&named(&ro, &dir)).is_err());
    assert!(ro.watch_change(&named(&ro, &dir), true, &roots(&ro)).is_err());
    assert_eq!(ro.watch_folders().unwrap(), vec![added]);
}

#[test]
fn a_document_that_does_not_parse_is_reported_as_damaged() {
    let sb = Sandbox::new();
    fs::write(sb.data().join("watch.json"), b"{ not json").unwrap();
    match sb.open().watch_folders() {
        Err(Error::Damaged(why)) => assert!(why.starts_with("watch.json cannot be read: "), "{why}"),
        other => panic!("expected damaged, got {other:?}"),
    }
    fs::write(sb.data().join("watch.json"), b"{\"v\": 2, \"folders\": []}\n").unwrap();
    assert!(matches!(sb.open().watch_folders(), Err(Error::Damaged(_))));
}

#[test]
fn a_library_that_does_not_exist_is_refused_as_the_target() {
    let sb = Sandbox::new();
    let dir = phone(&sb, "phone");
    let inst = sb.open();
    let why = rejected(inst.watch_add(&Named::look(&dir), "nobody", false, &roots(&inst)));
    assert!(why.contains("nobody"), "{why}");
    assert!(inst.watch_folders().unwrap().is_empty());
}
