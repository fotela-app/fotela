//! A guest's upload through a collect link: what it records, what it refuses, and
//! finishing it after a crash (OpenSpec `family-and-friends`, brief 28).

use crate::common;

use common::*;
use fotela_core::upload::{GuestMark, GuestRefusal, UploadId, UploadOutcome, UploadState};
use fotela_core::{Instance, Tuning, Viewer};
use fotela_protocol::{ContentHash, LibraryId, Op, Timestamp};
use std::io::Write;

const ALBUM: &str = "01JA0000000000000000000001";
const LINK: &str = "01JK0000000000000000000001";
const GUEST: &str = "0123456789abcdef0123456789abcdef";
/// The test clock's first reading.
const T0: i64 = 1_795_593_600;

fn hash_of(bytes: &[u8]) -> ContentHash {
    ContentHash::from_bytes(blake3::hash(bytes).as_bytes())
}

fn family(inst: &Instance) -> LibraryId {
    inst.upload_desk().library("family").unwrap().unwrap().library_id
}

fn collect(inst: &Instance, ends: Option<Timestamp>, on: bool, review: bool) {
    inst.submit(
        "family",
        Op::AlbumCollect {
            album_id: ALBUM.into(),
            link_id: LINK.into(),
            ends,
            on,
            review,
            guests_see: false,
        },
        None,
        "anna",
    )
    .unwrap();
}

/// A library with an album and a collect link on it.
fn setup(review: bool) -> (Sandbox, Instance, LibraryId) {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    inst.submit(
        "family",
        Op::AlbumCreate {
            album_id: ALBUM.into(),
            title: "Trip".into(),
        },
        None,
        "anna",
    )
    .unwrap();
    collect(&inst, None, true, review);
    (sb, inst, lib)
}

fn mark() -> GuestMark {
    GuestMark {
        link_id: LINK.into(),
        guest_id: GUEST.into(),
        name: "Aunt May".into(),
    }
}

fn state(name: &str, len: u64, created_ms: i64) -> UploadState {
    UploadState {
        owner: None,
        name: name.to_owned(),
        length: Some(len),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms,
        updated_ms: created_ms,
        offset: 0,
        complete: false,
        hash: None,
        guest: None,
    }
}

/// An upload whose last byte has arrived, as the server leaves it; a guest's when `guest`.
fn arrive(inst: &Instance, n: u8, name: &str, bytes: &[u8], guest: bool, edit: impl FnOnce(&mut UploadState)) -> UploadId {
    let desk = inst.upload_desk();
    let lib = family(inst);
    let id = UploadId::from_bytes(&[n; 16]);
    let mut st = state(name, bytes.len() as u64, (T0 - 1000) * 1000);
    if guest {
        st.owner = Some(format!("link:{LINK}:{GUEST}"));
        st.guest = Some(mark());
    }
    edit(&mut st);
    desk.create(&lib, &id, &st).unwrap();
    let mut w = desk.open_append(&lib, &id, 0).unwrap();
    w.write_all(bytes).unwrap();
    st.offset = w.sync().unwrap();
    st.complete = true;
    desk.put_state(&lib, &id, &st).unwrap();
    id
}

fn guest(inst: &Instance, n: u8, bytes: &[u8]) -> (UploadId, UploadOutcome) {
    let lib = family(inst);
    let id = arrive(inst, n, &format!("IMG_{n}.JPG"), bytes, true, |_| {});
    let outcome = inst.complete_upload(&lib, &id).unwrap();
    (id, outcome)
}

fn account(inst: &Instance, n: u8, bytes: &[u8]) -> String {
    let lib = family(inst);
    let id = arrive(inst, n, &format!("IMG_{n}.JPG"), bytes, false, |_| {});
    match inst.complete_upload(&lib, &id).unwrap() {
        UploadOutcome::Imported { asset_id } => asset_id,
        other => panic!("not imported: {other:?}"),
    }
}

fn detail(sb: &Sandbox, lib: &LibraryId, asset: &str) -> fotela_index::DetailRow {
    let ix = fotela_index::Index::open_read_only(&fotela_index::IndexFile::plain(sb.data().join("db/index.db")))
        .unwrap()
        .unwrap();
    fotela_index::asset_detail(ix.conn(), lib, asset).unwrap().unwrap()
}

fn staging(sb: &Sandbox) -> Vec<String> {
    let dir = sb.data().join("originals/family/.staging");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|it| it.map(|e| e.unwrap().file_name().into_string().unwrap()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

fn imported(outcome: UploadOutcome) -> String {
    match outcome {
        UploadOutcome::Imported { asset_id } => asset_id,
        other => panic!("not imported: {other:?}"),
    }
}

#[test]
fn a_guests_photo_through_a_link_that_does_not_review_is_in_the_album_and_marked_with_the_guest() {
    let (sb, inst, lib) = setup(false);
    let (_, outcome) = guest(&inst, 1, &photo(1));
    let asset = imported(outcome);
    let d = detail(&sb, &lib, &asset);
    assert_eq!(d.guest_name.as_deref(), Some("Aunt May"));
    assert!(!d.waiting);
    assert_eq!(d.albums, vec![ALBUM.to_owned()]);
    assert!(staging(&sb).is_empty(), "{:?}", staging(&sb));
}

#[test]
fn a_guests_photo_through_a_reviewing_link_waits_and_is_in_no_album() {
    let (sb, inst, lib) = setup(true);
    let (_, outcome) = guest(&inst, 1, &photo(1));
    let asset = imported(outcome);
    let d = detail(&sb, &lib, &asset);
    assert_eq!(d.guest_name.as_deref(), Some("Aunt May"));
    assert!(d.waiting);
    assert!(d.albums.is_empty());
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_photo_the_library_has_is_put_in_the_album_and_not_imported_again() {
    let (sb, inst, lib) = setup(false);
    let had = account(&inst, 1, &photo(1));
    let (_, outcome) = guest(&inst, 2, &photo(1));
    assert_eq!(outcome, UploadOutcome::Duplicate { asset_id: had.clone() });
    let d = detail(&sb, &lib, &had);
    assert_eq!(d.albums, vec![ALBUM.to_owned()]);
    assert_eq!(d.guest_name, None, "the guest did not bring it");
    assert_eq!(sb.asset_ids(), vec![had]);
    assert!(staging(&sb).is_empty());
}

#[test]
fn with_review_a_photo_the_library_has_is_left_alone_and_the_answer_is_already_there() {
    let (sb, inst, lib) = setup(true);
    let had = account(&inst, 1, &photo(1));
    let (_, outcome) = guest(&inst, 2, &photo(1));
    assert_eq!(outcome, UploadOutcome::AlreadyThere);
    let d = detail(&sb, &lib, &had);
    assert!(d.albums.is_empty());
    assert_eq!(d.guest_name, None);
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_photo_in_the_trash_stays_in_the_trash() {
    let (sb, inst, lib) = setup(false);
    let had = account(&inst, 1, &photo(1));
    inst.submit(
        "family",
        Op::AssetTrash {
            assets: vec![had.clone()],
        },
        None,
        "anna",
    )
    .unwrap();
    let trashed = detail(&sb, &lib, &had).trashed_at;
    assert!(trashed.is_some());
    let (_, outcome) = guest(&inst, 2, &photo(1));
    assert_eq!(outcome, UploadOutcome::AlreadyThere);
    let d = detail(&sb, &lib, &had);
    assert_eq!(d.trashed_at, trashed, "never taken out, not even for a moment");
    assert!(d.albums.is_empty());
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_link_switched_off_ended_or_removed_refuses_the_completion_and_its_bytes_are_gone() {
    for (word, change) in [("link_off", 0), ("link_ended", 1), ("link_gone", 2)] {
        let (sb, inst, lib) = setup(false);
        let id = arrive(&inst, 1, "IMG_1.JPG", &photo(1), true, |_| {});
        match change {
            0 => collect(&inst, None, false, false),
            1 => collect(&inst, Some(Timestamp::from_unix_seconds(T0 - 100)), true, false),
            _ => {
                inst.submit(
                    "family",
                    Op::AlbumCollectRemove {
                        album_id: ALBUM.into(),
                        link_id: LINK.into(),
                    },
                    None,
                    "anna",
                )
                .unwrap();
            }
        }
        assert_eq!(inst.complete_upload(&lib, &id).unwrap(), UploadOutcome::Refused(word));
        assert!(staging(&sb).is_empty(), "{word}: {:?}", staging(&sb));
        assert!(sb.asset_ids().is_empty(), "{word}");
    }
}

/// What a crash after the import and before the record leaves: the photo is an asset, the
/// upload's state is there, complete, with its hash and no bytes.
fn after_a_crash(inst: &Instance, sb: &Sandbox, n: u8, bytes: &[u8], created_ms: i64) -> UploadId {
    let desk = inst.upload_desk();
    let lib = family(inst);
    let id = UploadId::from_bytes(&[n; 16]);
    let mut st = state("IMG_9.JPG", bytes.len() as u64, created_ms);
    st.owner = Some(format!("link:{LINK}:{GUEST}"));
    st.guest = Some(mark());
    st.complete = true;
    st.offset = bytes.len() as u64;
    st.hash = Some(hash_of(bytes));
    desk.create(&lib, &id, &st).unwrap();
    std::fs::remove_file(sb.data().join(format!("originals/family/.staging/u-{id}.upload"))).unwrap();
    id
}

#[test]
fn a_crash_after_the_import_and_before_the_record_is_finished_by_the_sweep_at_start() {
    let (sb, inst, lib) = setup(true);
    let asset = account(&inst, 1, &photo(1));
    let id = after_a_crash(&inst, &sb, 2, &photo(1), (T0 - 1000) * 1000);
    let report = inst.sweep_uploads((T0 + 10) * 1000, true).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let d = detail(&sb, &lib, &asset);
    assert!(d.waiting);
    assert_eq!(d.guest_name.as_deref(), Some("Aunt May"));
    assert!(inst.upload_desk().state(&lib, &id).unwrap().is_none());
    // Done once: the next sweep finds nothing to do.
    assert_eq!(inst.sweep_uploads((T0 + 20) * 1000, true).unwrap().adopted, 0);
}

#[test]
fn a_crash_through_a_link_that_does_not_review_puts_the_asset_in_the_album() {
    let (sb, inst, lib) = setup(false);
    let asset = account(&inst, 1, &photo(1));
    after_a_crash(&inst, &sb, 2, &photo(1), (T0 - 1000) * 1000);
    inst.sweep_uploads((T0 + 10) * 1000, true).unwrap();
    let d = detail(&sb, &lib, &asset);
    assert!(!d.waiting);
    assert_eq!(d.albums, vec![ALBUM.to_owned()]);
}

#[test]
fn a_crash_through_a_link_switched_off_since_leaves_the_asset_waiting_and_in_no_album() {
    let (sb, inst, lib) = setup(false);
    let asset = account(&inst, 1, &photo(1));
    after_a_crash(&inst, &sb, 2, &photo(1), (T0 - 1000) * 1000);
    collect(&inst, None, false, false);
    inst.sweep_uploads((T0 + 10) * 1000, true).unwrap();
    let d = detail(&sb, &lib, &asset);
    assert!(d.waiting, "a guest's file never becomes an ordinary photo");
    assert_eq!(d.guest_name.as_deref(), Some("Aunt May"));
    assert!(d.albums.is_empty());
}

#[test]
fn content_the_library_had_before_the_guests_upload_is_never_marked_as_the_guests() {
    let (sb, inst, lib) = setup(true);
    let asset = account(&inst, 1, &photo(1));
    let id = after_a_crash(&inst, &sb, 2, &photo(1), (T0 + 100_000) * 1000);
    inst.sweep_uploads((T0 + 100_010) * 1000, true).unwrap();
    let d = detail(&sb, &lib, &asset);
    assert!(!d.waiting);
    assert_eq!(d.guest_name, None);
    assert!(d.albums.is_empty());
    assert!(inst.upload_desk().state(&lib, &id).unwrap().is_none());
}

#[test]
fn the_halves_of_a_guests_live_photo_become_one_asset() {
    let (sb, inst, lib) = setup(false);
    let group = |s: &mut UploadState| {
        s.group = Some("live-1".into());
        s.parts = 2;
    };
    let picture = arrive(&inst, 1, "IMG_1.HEIC.jpg", &photo(1), true, group);
    let video = arrive(&inst, 2, "IMG_1.MOV", &live_video(1), true, group);
    let first = inst.complete_upload(&lib, &picture).unwrap();
    let second = inst.complete_upload(&lib, &video).unwrap();
    let outcomes = [first, second];
    let asset = outcomes
        .iter()
        .find_map(|o| match o {
            UploadOutcome::Imported { asset_id } => Some(asset_id.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("nothing imported: {outcomes:?}"));
    assert_eq!(sb.asset_ids(), vec![asset.clone()]);
    let d = detail(&sb, &lib, &asset);
    assert_eq!(d.guest_name.as_deref(), Some("Aunt May"));
    assert_eq!(d.albums, vec![ALBUM.to_owned()]);
    assert!(staging(&sb).is_empty(), "{:?}", staging(&sb));
    // Two files were sent, and the link has taken two.
    let ix = fotela_index::Index::open_read_only(&fotela_index::IndexFile::plain(sb.data().join("db/index.db")))
        .unwrap()
        .unwrap();
    assert_eq!(fotela_index::collect_file_count(ix.conn(), LINK).unwrap(), 2);
}

/// A minute after the staged uploads of these tests were last written to.
const NOW_MS: i64 = (T0 - 1000) * 1000 + 60_000;

fn room(inst: &Instance, sb: &Sandbox, tuning: &Tuning, length: Option<u64>) -> Result<(), GuestRefusal> {
    let viewer = Viewer::beside(inst).unwrap();
    let _ = sb;
    viewer
        .guest_room(&inst.upload_desk(), tuning, &family(inst), LINK, length, NOW_MS)
        .unwrap()
}

#[test]
fn a_link_full_by_files_or_by_bytes_refuses_in_guest_room() {
    let (sb, inst, _) = setup(false);
    // The floor out of the way: only the link's own limits are tried.
    let loose = |files, bytes| Tuning {
        guest_files_per_link: files,
        guest_bytes_per_link: bytes,
        guest_floor_bytes: 0,
        guest_floor_percent: 0,
        ..Tuning::default()
    };
    assert_eq!(room(&inst, &sb, &loose(2, 1_000_000), Some(10)), Ok(()));
    let (_, one) = guest(&inst, 1, &photo(1));
    imported(one);
    assert_eq!(room(&inst, &sb, &loose(2, 1_000_000), Some(10)), Ok(()));
    // A staged upload of the link counts too.
    arrive(&inst, 2, "IMG_2.JPG", &photo(2), true, |s| s.complete = false);
    assert_eq!(room(&inst, &sb, &loose(2, 1_000_000), Some(10)), Err(GuestRefusal::LinkFull));
    assert_eq!(room(&inst, &sb, &loose(3, 1_000_000), Some(10)), Ok(()));
    let used = {
        let ix = fotela_index::Index::open_read_only(&fotela_index::IndexFile::plain(sb.data().join("db/index.db")))
            .unwrap()
            .unwrap();
        fotela_index::collect_usage(ix.conn(), LINK).unwrap().1
    };
    assert!(used > 0);
    let staged = photo(2).len() as u64;
    assert_eq!(room(&inst, &sb, &loose(10, used + staged + 10), Some(10)), Ok(()));
    assert_eq!(
        room(&inst, &sb, &loose(10, used + staged + 9), Some(10)),
        Err(GuestRefusal::LinkTooBig)
    );
}

#[test]
fn the_floor_of_free_space_refuses_in_guest_room() {
    let (inst_sb, inst, _) = setup(false);
    let sb = inst_sb;
    let open = Tuning {
        guest_floor_bytes: 0,
        guest_floor_percent: 0,
        ..Tuning::default()
    };
    assert_eq!(room(&inst, &sb, &open, None), Ok(()));
    #[cfg(unix)]
    {
        let all = Tuning {
            guest_floor_bytes: u64::MAX,
            ..open.clone()
        };
        assert_eq!(room(&inst, &sb, &all, None), Err(GuestRefusal::LowSpace));
        let percent = Tuning {
            guest_floor_percent: 101,
            ..open.clone()
        };
        assert_eq!(room(&inst, &sb, &percent, None), Err(GuestRefusal::LowSpace));
        // A file as long as the whole disk leaves less than nothing.
        assert_eq!(room(&inst, &sb, &open, Some(u64::MAX / 2)), Err(GuestRefusal::LinkTooBig));
        let big = Tuning {
            guest_bytes_per_link: u64::MAX,
            guest_floor_bytes: 1,
            ..open
        };
        assert_eq!(room(&inst, &sb, &big, Some(u64::MAX / 2)), Err(GuestRefusal::LowSpace));
    }
    assert_eq!(
        GuestRefusal::LowSpace.to_string(),
        "there is not enough room for more files from guests"
    );
}

#[test]
fn an_accounts_upload_state_is_written_byte_for_byte_as_before() {
    let st = state("IMG_1.JPG", 10, 5);
    let text = String::from_utf8(st.to_bytes()).unwrap();
    assert!(!text.contains("guest"), "{text}");
    assert_eq!(
        text,
        "{\"complete\":false,\"created_ms\":5,\"group\":null,\"hash\":null,\"length\":10,\"name\":\"IMG_1.JPG\",\"offset\":0,\"owner\":null,\"parts\":1,\"stated_hash\":null,\"updated_ms\":5,\"v\":1}\n"
    );
    let marked = UploadState {
        guest: Some(mark()),
        ..st
    };
    assert!(String::from_utf8(marked.to_bytes()).unwrap().contains("\"guest\""));
}

#[test]
fn a_waiting_file_has_no_detail_and_is_gone_from_the_changes_feed_until_it_is_let_in() {
    let (_sb, inst, _) = setup(true);
    let viewer = Viewer::beside(&inst).unwrap();
    let view = fotela_core::feed_view();
    let start = match viewer.changes("family", None, 100, &view).unwrap() {
        fotela_core::Changes::Page(page) => page.position,
        other => panic!("{other:?}"),
    };
    let (_, outcome) = guest(&inst, 1, &photo(1));
    let asset = imported(outcome);
    assert!(viewer.asset(&asset).unwrap().is_none(), "no detail while it waits");
    let entry = |after: Option<&str>| match viewer.changes("family", after, 100, &view).unwrap() {
        fotela_core::Changes::Page(page) => page.changes.into_iter().find(|c| c.id == asset),
        other => panic!("{other:?}"),
    };
    assert!(entry(None).is_none(), "the whole library leaves it out");
    let after = entry(Some(&start)).expect("it changed");
    assert!(after.gone && after.asset.is_none());

    inst.submit("family", Op::AssetRelease { asset_id: asset.clone() }, None, "anna")
        .unwrap();
    assert!(viewer.asset(&asset).unwrap().is_some());
    let let_in = entry(Some(&start)).expect("it changed");
    assert!(!let_in.gone && let_in.asset.is_some());
}

#[test]
fn a_waiting_file_left_out_is_in_the_trash_list_only_for_writers() {
    let (_sb, inst, _) = setup(true);
    let viewer = Viewer::beside(&inst).unwrap();
    let (_, outcome) = guest(&inst, 1, &photo(1));
    let asset = imported(outcome);
    inst.submit(
        "family",
        Op::AssetTrash {
            assets: vec![asset.clone()],
        },
        None,
        "anna",
    )
    .unwrap();
    let listed = |with_waiting| {
        viewer
            .trash("family", None, 100, with_waiting)
            .unwrap()
            .items
            .iter()
            .any(|t| t.item.id == asset)
    };
    assert!(listed(true), "a writer sees what was left out, to restore it");
    assert!(!listed(false), "a reader does not");
    let summary = viewer.libraries().unwrap();
    assert_eq!(summary.iter().find(|l| l.slug == "family").unwrap().trashed, 0);
}

#[cfg(unix)]
#[test]
fn bytes_a_guest_of_any_link_has_yet_to_send_are_spoken_for_against_the_floor() {
    let (sb, inst, _) = setup(false);
    let tuning = Tuning {
        guest_bytes_per_link: u64::MAX,
        guest_floor_bytes: 1,
        guest_floor_percent: 0,
        ..Tuning::default()
    };
    assert_eq!(room(&inst, &sb, &tuning, Some(10)), Ok(()));
    // Another link's guest has begun a file as long as the disk could ever be, and sent nothing.
    let desk = inst.upload_desk();
    let mut st = state("IMG_9.JPG", u64::MAX / 2, (T0 - 1000) * 1000);
    st.guest = Some(GuestMark {
        link_id: "01JDXN0000000000000000LINK".into(),
        ..mark()
    });
    desk.create(&family(&inst), &UploadId::from_bytes(&[9; 16]), &st).unwrap();
    assert_eq!(room(&inst, &sb, &tuning, Some(10)), Err(GuestRefusal::LowSpace));
    // Left without a byte, it holds nothing.
    let later = NOW_MS + tuning.guest_idle_ms as i64 + 1;
    let viewer = Viewer::beside(&inst).unwrap();
    let judged = viewer
        .guest_room(&desk, &tuning, &family(&inst), LINK, Some(10), later)
        .unwrap();
    assert_eq!(judged, Ok(()));
}

#[test]
fn the_sweep_removes_a_guests_upload_left_too_long_and_keeps_an_accounts_as_old() {
    let (sb, inst, _) = setup(false);
    let desk = inst.upload_desk();
    let lib = family(&inst);
    let begun = (T0 - 1000) * 1000;
    let mut theirs = state("IMG_7.JPG", 1000, begun);
    theirs.guest = Some(mark());
    desk.create(&lib, &UploadId::from_bytes(&[7; 16]), &theirs).unwrap();
    desk.create(&lib, &UploadId::from_bytes(&[8; 16]), &state("IMG_8.JPG", 1000, begun))
        .unwrap();
    let idle = Tuning::default().guest_idle_ms as i64;
    // Not yet over: both stay.
    inst.sweep_uploads(begun + idle, false).unwrap();
    // Two files each: the bytes and the state.
    assert_eq!(staging(&sb).len(), 4, "{:?}", staging(&sb));
    let report = inst.sweep_uploads(begun + idle + 1, false).unwrap();
    assert_eq!(report.removed, 1, "{report:?}");
    let left = staging(&sb);
    assert!(
        left.iter().all(|f| f.contains(&UploadId::from_bytes(&[8; 16]).to_string())),
        "{left:?}"
    );
    assert!(!left.is_empty());
}

#[test]
fn a_guests_finished_upload_waiting_to_be_imported_counts_however_long_it_waits() {
    let (sb, inst, _) = setup(false);
    let tuning = Tuning {
        guest_files_per_link: 1,
        guest_floor_bytes: 0,
        guest_floor_percent: 0,
        ..Tuning::default()
    };
    // The half of a pair whose other half has not come: finished, staged, not in the index.
    arrive(&inst, 1, "IMG_1.JPG", &photo(1), true, |s| {
        s.group = Some("live-1".into());
        s.parts = 2;
    });
    let viewer = Viewer::beside(&inst).unwrap();
    let later = NOW_MS + tuning.guest_idle_ms as i64 + 1;
    let judged = viewer
        .guest_room(&inst.upload_desk(), &tuning, &family(&inst), LINK, Some(10), later)
        .unwrap();
    let _ = sb;
    assert_eq!(judged, Err(GuestRefusal::LinkFull));
}

#[test]
fn an_upload_answered_early_takes_no_other_uploads_outcome_in_one_batch() {
    let (_sb, inst, lib) = setup(false);
    collect(&inst, None, true, false);
    let refused = arrive(&inst, 1, "IMG_1.JPG", &photo(1), true, |_| {});
    collect(&inst, None, false, false);
    // Not a picture: the import does not take it.
    let unreadable = arrive(&inst, 2, "IMG_2.JPG", b"these bytes are no picture", false, |_| {});
    let good = arrive(&inst, 3, "IMG_3.JPG", &photo(3), false, |_| {});
    let out = inst
        .import_uploads(
            &lib,
            vec![vec![refused.clone()], vec![unreadable.clone()], vec![good.clone()]],
        )
        .unwrap();
    let of = |id: &UploadId| out.iter().find(|(u, _)| u == id).unwrap().1.clone();
    assert_eq!(of(&refused), UploadOutcome::Refused("link_off"), "{out:?}");
    assert!(!matches!(of(&unreadable), UploadOutcome::Imported { .. }), "{out:?}");
    assert!(matches!(of(&good), UploadOutcome::Imported { .. }), "{out:?}");
}
