//! Crash injection (design doc §12): kill the process at every step of an
//! import, of a journal append and of a purge, then check that what is left
//! is either repaired automatically or reported.
//!
//! These tests kill a process; they do not cut power. They show that the
//! *order* of operations leaves recoverable states. They cannot show that
//! each flush really reached the disk.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};

const EXIT_FAILPOINT: i32 = 86;

fn error_kinds(report: &serde_json::Value) -> Vec<String> {
    let mut kinds: Vec<String> = report["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_owned())
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

fn assert_clean(cli: &Cli, context: &str) {
    let run = cli.run(&["verify", "--full", "--json"]);
    let report = run.json();
    assert_eq!(run.code, 0, "{context}: {report:#}");
    assert!(report["warnings"].as_array().unwrap().is_empty(), "{context}: {report:#}");
    let staged: Vec<String> = cli
        .files("originals")
        .into_iter()
        .filter(|f| f.contains(".staging/"))
        .collect();
    assert!(staged.is_empty(), "{context}: staging is empty: {staged:?}");
    let tmp: Vec<String> = cli.files("meta").into_iter().filter(|f| f.contains(".tmp-")).collect();
    assert!(tmp.is_empty(), "{context}: {tmp:?}");
}

/// Every place an import can die, early and late in the run.
fn import_crash_points() -> Vec<String> {
    let mut points = Vec::new();
    for name in ["import.staged", "import.synced", "import.committed", "import.sidecars"] {
        for nth in [1, 2, 4] {
            points.push(format!("{name}@{nth}"));
        }
    }
    for name in ["import.committed_one", "import.sidecar_one"] {
        for nth in [1, 2, 3, 6, 11, 12] {
            points.push(format!("{name}@{nth}"));
        }
    }
    points
}

#[test]
fn an_interrupted_import_heals_when_run_again() {
    for point in import_crash_points() {
        let cli = Cli::new();
        let crashed = cli.crash(&point, &["import", cli.src().to_str().unwrap(), "--library", "family"]);
        assert_eq!(
            crashed.code, EXIT_FAILPOINT,
            "{point}: the failpoint was not reached\n{}",
            crashed.stderr
        );

        // Before anything repairs it: the only *errors* are complete
        // originals that have no sidecar yet. Nothing half-written is
        // visible, nothing is silently wrong.
        let before = cli.run(&["verify", "--json"]);
        let kinds = error_kinds(&before.json());
        assert!(kinds.is_empty() || kinds == ["orphan-original"], "{point}: {kinds:?}");
        for (original, bytes) in cli.originals() {
            // A file at its final path is complete: its name carries the
            // start of its own content hash, or it is sealed under its name.
            let hash = blake3::hash(&bytes).to_hex().to_string();
            let is_paired_video = original.ends_with(".mov") || original.starts_with("e:");
            assert!(
                is_paired_video || original.contains(&hash[..8]),
                "{point}: {original} is not whole"
            );
        }

        let report = cli.import().ok().stdout;
        assert_clean(&cli, &point);
        let assets = cli.assets();
        assert_eq!(assets.len(), 12, "{point}: {report}");
        assert_eq!(
            assets.iter().filter(|(_, blobs)| *blobs == 2).count(),
            1,
            "{point}: the Live Photo is still one asset"
        );
        assert_eq!(cli.originals().len(), 13, "{point}");

        // And once more: nothing left to do.
        let again = cli
            .run(&["import", cli.src().to_str().unwrap(), "--library", "family", "--json"])
            .ok()
            .json();
        assert_eq!(
            (again["assets"].as_u64(), again["duplicates"].as_u64()),
            (Some(0), Some(13)),
            "{point}"
        );
    }
}

#[test]
fn an_interrupted_import_can_also_be_repaired_without_the_source() {
    for point in import_crash_points() {
        let cli = Cli::new();
        let crashed = cli.crash(&point, &["import", cli.src().to_str().unwrap(), "--library", "family"]);
        assert_eq!(crashed.code, EXIT_FAILPOINT, "{point}");
        let originals = cli.originals().len();

        cli.run(&["repair", "--adopt-orphans"]).ok();
        assert_clean(&cli, &point);
        // Every original that had made it to its final place is now an asset
        // (or the moving half of one); none was dropped, none was invented.
        let blobs: usize = cli.assets().iter().map(|(_, n)| n).sum();
        assert_eq!(blobs, originals, "{point}");
        assert_eq!(cli.originals().len(), originals, "{point}");
    }
}

#[test]
fn an_operation_that_reached_the_journal_is_applied_after_a_crash() {
    let cli = Cli::new();
    cli.import().ok();
    let asset = cli.assets()[0].0.clone();
    let args = format!("{{\"assets\":[\"{asset}\"],\"tag\":\"Survivor\"}}");
    let op = [
        "debug",
        "op",
        "--library",
        "family",
        "tag.add",
        &args,
        "--op-id",
        "01JDXM00000000000000000000",
    ];

    assert_eq!(cli.crash("op.appended", &op).code, EXIT_FAILPOINT);
    // Durable in the journal, not yet in the index: a warning, not an error.
    let before = cli.run(&["verify", "--json"]);
    assert_eq!(before.code, 0);
    assert!(before.stdout.contains("index-behind"), "{}", before.stdout);
    assert!(!cli.run(&["debug", "dump"]).ok().stdout.contains("Survivor"));

    // The client retries with the same op_id. Recovery applies the record
    // first; the retry is then recognised and not recorded twice.
    let retry = cli.run(&op).ok();
    assert!(
        retry.stdout.contains("already recorded as journal record 1"),
        "{}",
        retry.stdout
    );
    assert!(cli.run(&["debug", "dump"]).ok().stdout.contains("Survivor"));
    assert_clean(&cli, "op.appended");
}

#[test]
fn an_interrupted_purge_is_finished_at_the_next_start() {
    for point in [
        "op.appended",
        "purge.blob_deleted@1",
        "purge.blob_deleted@2",
        "purge.sidecar_deleted",
    ] {
        let cli = Cli::new();
        cli.import().ok();
        let live = cli.assets().into_iter().find(|(_, blobs)| *blobs == 2).unwrap().0;
        let args = format!("{{\"asset\":\"{live}\"}}");
        let crashed = cli.crash(point, &["debug", "op", "--library", "family", "asset.purge", &args]);
        assert_eq!(crashed.code, EXIT_FAILPOINT, "{point}: {}", crashed.stderr);

        // Half-deleted, but verify knows why and does not cry wolf.
        let before = cli.run(&["verify", "--json"]);
        assert_eq!(before.code, 0, "{point}: {}", before.stdout);

        let repaired = cli.run(&["repair"]).ok();
        assert!(
            repaired.stderr.contains("recovery:"),
            "{point}: {} {}",
            repaired.stdout,
            repaired.stderr
        );
        assert_clean(&cli, point);
        assert_eq!(cli.assets().len(), 11, "{point}");
        assert_eq!(cli.originals().len(), 11, "{point}: both halves of the Live Photo are gone");
        let dump = cli.run(&["debug", "dump"]).ok().stdout;
        assert!(dump.contains("# purged (2)") && !dump.contains(&live), "{point}");
        // A second start finds nothing more to do.
        assert!(cli.run(&["repair"]).ok().stdout.contains("nothing to repair"), "{point}");
    }
}

#[test]
fn losing_the_index_at_the_same_time_changes_nothing() {
    for point in ["import.sidecar_one@5", "import.committed@2"] {
        let cli = Cli::new();
        assert_eq!(
            cli.crash(point, &["import", cli.src().to_str().unwrap(), "--library", "family"])
                .code,
            EXIT_FAILPOINT
        );
        for f in cli.files("db") {
            std::fs::remove_file(cli.data().join("db").join(f)).unwrap();
        }
        cli.import().ok();
        assert_clean(&cli, point);
        assert_eq!(cli.assets().len(), 12, "{point}");
    }
}

fn original_names(cli: &Cli) -> Vec<String> {
    cli.originals().into_iter().map(|(name, _)| name).collect()
}

fn extractors(cli: &Cli) -> Vec<u64> {
    let mut out: Vec<u64> = (cli.sidecars().iter())
        .map(|(_, v)| v["extractor"].as_u64().unwrap())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn an_interrupted_reextract_is_reported_and_heals_when_run_again() {
    for point in [
        "reextract.sidecar_one@1",
        "reextract.sidecar_one@5",
        "reextract.sidecar_one@12",
        "reextract.sidecars@1",
    ] {
        let cli = Cli::new();
        cli.import().ok();
        as_if_extractor_1(&cli);
        let crashed = cli.crash(point, &["reextract", "--library", "family", "--apply"]);
        assert_eq!(
            crashed.code, EXIT_FAILPOINT,
            "{point}: the failpoint was not reached\n{}",
            crashed.stderr
        );

        // Some sidecars are ahead of the index: said, not hidden.
        let before = cli.run(&["verify", "--json"]).json();
        let warnings: Vec<&str> = before["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["kind"].as_str().unwrap())
            .collect();
        assert!(warnings.contains(&"interrupted-import"), "{point}: {before:#}");
        // A server is a writer: starting one brings the index up to the
        // sidecars, as any writing command would, and says so.
        let (server, lines) = Server::start_plain(&cli, &[]);
        assert!(
            lines.iter().any(|l| l.contains("an import was interrupted")),
            "{point}: {lines:?}"
        );
        drop(server);
        let healed = cli.run(&["verify", "--json"]).json();
        assert!(healed["warnings"].as_array().unwrap().is_empty(), "{point}: {healed:#}");

        let again = cli
            .run(&["reextract", "--library", "family", "--apply", "--json"])
            .ok()
            .json();
        assert!(again["held"].as_array().unwrap().is_empty(), "{point}: {again:#}");
        assert_clean(&cli, point);
        assert_eq!(
            extractors(&cli),
            vec![u64::from(fotela_protocol::EXTRACTOR_VERSION)],
            "{point}"
        );
    }
}

/// Post `tag.add` for the first asset to a server started with `env`, and
/// return the answer if one came.
fn post_tag(server: &Server, asset: &str, op_id: &str) -> Option<Reply> {
    let body = format!(r#"{{"op_id":"{op_id}","op":"tag.add","args":{{"assets":["{asset}"],"tag":"Survivor"}}}}"#);
    // A server that dies mid-request closes the connection without an answer.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        server.post("/api/v1/libraries/family/ops", &body, &[])
    }))
    .ok()
}

fn journal_seq(cli: &Cli) -> u64 {
    cli.run(&["status", "--json"]).ok().json()["libraries"][0]["journal_seq"]
        .as_u64()
        .unwrap()
}

const OP_ID: &str = "01JDXM00000000000000000000";

#[test]
fn a_server_killed_before_the_append_has_recorded_nothing() {
    let cli = Cli::new();
    cli.import().ok();
    let asset = cli.assets()[0].0.clone();
    let failpoint = [("FOTELA_FAILPOINT", std::ffi::OsStr::new("op.validated"))];
    let (mut server, _) = Server::start_plain(&cli, &failpoint);
    assert!(post_tag(&server, &asset, OP_ID).is_none(), "the server answered");
    assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));

    assert_eq!(journal_seq(&cli), 0);
    assert!(!cli.run(&["debug", "dump"]).ok().stdout.contains("Survivor"));
    assert_clean(&cli, "op.validated");
}

#[test]
fn a_server_killed_after_the_append_applies_the_record_when_it_next_starts() {
    let cli = Cli::new();
    cli.import().ok();
    let asset = cli.assets()[0].0.clone();
    let failpoint = [("FOTELA_FAILPOINT", std::ffi::OsStr::new("op.appended"))];
    let (mut server, _) = Server::start_plain(&cli, &failpoint);
    assert!(post_tag(&server, &asset, OP_ID).is_none(), "the server answered");
    assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));

    // Durable in the journal, not yet in the index.
    let before = cli.run(&["verify", "--json"]);
    assert!(before.stdout.contains("index-behind"), "{}", before.stdout);

    let (server, lines) = Server::start_plain(&cli, &[]);
    assert!(lines.iter().any(|l| l.contains("applied 1 journal records")), "{lines:?}");
    // The page retries with the same op_id: recognised, not recorded twice.
    let retry = post_tag(&server, &asset, OP_ID).expect("an answer").json();
    assert_eq!((retry["seq"].as_u64(), retry["duplicate"].as_bool()), (Some(1), Some(true)));
    drop(server);
    assert_eq!(journal_seq(&cli), 1);
    assert!(cli.run(&["debug", "dump"]).ok().stdout.contains("Survivor"));
    assert_clean(&cli, "op.appended");
}

/// The journal cannot be written (its file was made read-only under the
/// running server): the request is answered with an error, the server exits
/// with status 1, and nothing is damaged.
#[cfg(unix)]
#[test]
fn a_server_that_cannot_write_the_journal_answers_with_an_error_and_stops() {
    use std::os::unix::fs::PermissionsExt;
    let cli = Cli::new();
    cli.import().ok();
    let asset = cli.assets()[0].0.clone();
    let (mut server, _) = Server::start_plain(&cli, &[]);
    assert_eq!(post_tag(&server, &asset, OP_ID).expect("an answer").status, 200);

    let dir = cli.data().join("meta").join(cli.family_folder()).join("journal");
    let segments: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    let set = |mode: u32| {
        for s in &segments {
            std::fs::set_permissions(s, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    set(0o444);
    let refused = post_tag(&server, &asset, "01JDXM00000000000000000001");
    set(0o644);
    let refused = refused.expect("an answer before the server stops");
    assert_eq!(refused.status, 500, "{}", String::from_utf8_lossy(&refused.body));
    assert_eq!(server.child.wait().unwrap().code(), Some(1));

    assert_eq!(journal_seq(&cli), 1);
    assert_clean(&cli, "journal not writable");
}

/// A library with a lone short video next to the usual files, and a tag on
/// that video. Returns the id of a picture, the id of the video, and where
/// the video's sidecar is under `meta/family/assets`.
fn library_to_merge() -> (Cli, String, String, String) {
    let cli = Cli::new();
    cli.write(
        "VID_9.MOV",
        &fotela_media::testkit::mov(&fotela_media::testkit::MovSpec {
            duration_ms: 2500,
            payload: b"lone video",
            ..Default::default()
        }),
    );
    cli.import().ok();
    let mut picture = None;
    let mut video = None;
    for (rel, v) in cli.sidecars() {
        let blobs = v["blobs"].as_array().unwrap();
        let id = v["asset_id"].as_str().unwrap().to_owned();
        if blobs.len() == 1 && blobs[0]["mime"] == "video/quicktime" {
            video = Some((id, rel));
        } else if blobs.len() == 1 && blobs[0]["mime"] == "image/jpeg" && picture.is_none() {
            picture = Some(id);
        }
    }
    let (video, video_rel) = video.unwrap();
    let args = format!("{{\"assets\":[\"{video}\"],\"tag\":\"Survivor\"}}");
    cli.run(&["debug", "op", "--library", "family", "tag.add", &args]).ok();
    (cli, picture.unwrap(), video, video_rel)
}

/// What a finished merge looks like, whoever finished it.
fn assert_merged(cli: &Cli, kept: &str, absorbed: &str, absorbed_rel: &str, originals: &[String], context: &str) {
    assert_clean(cli, context);
    assert!(!cli.files("meta").iter().any(|f| f.ends_with("/.merging")), "{context}");
    let sidecars: Vec<serde_json::Value> = cli.sidecars().into_iter().map(|(_, v)| v).collect();
    let assets = sidecars.iter().filter(|v| v.get("blobs").is_some()).count();
    assert_eq!(
        (sidecars.len(), assets),
        (13, 12),
        "{context}: one asset fewer, its sidecar a stub"
    );
    let (_, stub) = cli.sidecars().into_iter().find(|(at, _)| at == absorbed_rel).unwrap();
    assert_eq!(
        stub,
        serde_json::json!({"v": 1, "asset_id": absorbed, "merged_into": kept}),
        "{context}"
    );
    let kept_sidecar = sidecars.iter().find(|v| v["asset_id"] == kept).unwrap();
    let roles: Vec<&str> = kept_sidecar["blobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["primary", "live_video"], "{context}");
    assert_eq!(original_names(cli), originals, "{context}: no original moved");

    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    let tags: Vec<&str> = dump
        .lines()
        .skip_while(|l| !l.starts_with("# asset_tag"))
        .skip(1)
        .take_while(|l| !l.starts_with('#'))
        .collect();
    assert_eq!(tags.len(), 1, "{context}: {dump}");
    assert!(tags[0].contains(kept) && tags[0].contains("Survivor"), "{context}: {dump}");
    cli.run(&["rebuild"]).ok();
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, dump, "{context}");
}

const MERGE_POINTS: [&str; 4] = ["merge.marked", "merge.kept_written", "merge.stub_written", "merge.rebuilt"];

#[test]
fn an_interrupted_merge_is_reported_and_finished_by_the_next_writer() {
    for point in MERGE_POINTS {
        for lose_index in [false, true] {
            let context = format!("{point}, index lost: {lose_index}");
            let (cli, kept, absorbed, absorbed_rel) = library_to_merge();
            let originals = original_names(&cli);
            let crashed = cli.crash(point, &["merge", &kept, &absorbed, "--library", "family", "--apply"]);
            assert_eq!(
                crashed.code, EXIT_FAILPOINT,
                "{context}: the failpoint was not reached\n{}",
                crashed.stderr
            );
            if lose_index {
                for f in cli.files("db") {
                    std::fs::remove_file(cli.data().join("db").join(f)).unwrap();
                }
            }

            // Said, not hidden. The one state that is an error by itself is
            // the kept sidecar written and the stub not yet: both sidecars
            // then list the video.
            let before = cli.run(&["verify", "--json"]).json();
            let warnings: Vec<&str> = before["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w["kind"].as_str().unwrap())
                .collect();
            assert!(warnings.contains(&"interrupted-merge"), "{context}: {before:#}");
            let expected: &[&str] = if point == "merge.kept_written" {
                &["duplicate-content"]
            } else {
                &[]
            };
            assert_eq!(error_kinds(&before), expected, "{context}: {before:#}");
            assert_eq!(original_names(&cli), originals, "{context}");

            let repaired = cli.run(&["repair"]).ok();
            assert!(
                repaired.stderr.contains("a merge was interrupted; finished 1"),
                "{context}: {} {}",
                repaired.stdout,
                repaired.stderr
            );
            assert_merged(&cli, &kept, &absorbed, &absorbed_rel, &originals, &context);
            // A second start finds nothing more to do.
            assert!(cli.run(&["repair"]).ok().stdout.contains("nothing to repair"), "{context}");
        }
    }
}

#[test]
fn a_server_started_on_an_interrupted_merge_finishes_it_and_says_so() {
    for point in MERGE_POINTS {
        let (cli, kept, absorbed, absorbed_rel) = library_to_merge();
        let originals = original_names(&cli);
        let crashed = cli.crash(point, &["merge", &kept, &absorbed, "--library", "family", "--apply"]);
        assert_eq!(crashed.code, EXIT_FAILPOINT, "{point}: {}", crashed.stderr);

        let (server, lines) = Server::start_plain(&cli, &[]);
        assert!(
            lines.iter().any(|l| l.contains("a merge was interrupted; finished 1")),
            "{point}: {lines:?}"
        );
        // Never half-visible: the address of the absorbed asset already
        // answers with the picture it was merged into.
        let old = server.get(&format!("/o/{absorbed}"));
        let new = server.get(&format!("/o/{kept}"));
        assert_eq!((old.status, new.status), (200, 200), "{point}");
        assert_eq!(old.header("etag"), new.header("etag"), "{point}");
        assert_eq!(old.header("content-type"), Some("image/jpeg"), "{point}");
        assert_eq!(
            server.get(&format!("/o/{absorbed}?role=live_video")).header("content-type"),
            Some("video/quicktime"),
            "{point}"
        );
        drop(server);
        assert_merged(&cli, &kept, &absorbed, &absorbed_rel, &originals, point);
    }
}

#[test]
fn every_failpoint_of_a_merge_is_one_these_tests_reach() {
    let named: Vec<&str> = fotela_core::failpoint::ALL
        .iter()
        .copied()
        .filter(|name| name.starts_with("merge."))
        .collect();
    assert_eq!(named, MERGE_POINTS);
}

// ---- scan of an external library ------------------------------------------

const SCAN_POINTS: &[&str] = &["scan.sidecar_one", "scan.sidecars"];
/// The sample folder holds this many files, and a scan pairs nothing: each
/// is an asset.
const SCAN_FILES: u64 = 13;

/// An external library `trips` on the sample folder, not scanned yet.
fn external() -> Cli {
    let cli = Cli::new();
    cli.run(&["library", "create", "trips", "--external", cli.src().to_str().unwrap()])
        .ok();
    cli
}

/// Everything below the folder: name, size, modification time, content.
fn folder(cli: &Cli) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    list(&cli.src())
        .into_iter()
        .map(|rel| {
            let path = cli.src().join(&rel);
            let meta = std::fs::metadata(&path).unwrap();
            (rel, meta.len(), meta.modified().unwrap(), std::fs::read(&path).unwrap())
        })
        .collect()
}

/// `(asset_id, locator of its first file)` of every sidecar of `trips`.
fn external_assets(cli: &Cli) -> Vec<(String, String)> {
    cli.sidecars_of("trips")
        .iter()
        .map(|v| {
            (
                v["asset_id"].as_str().unwrap().to_owned(),
                v["blobs"][0]["locator"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn kinds_of(report: &serde_json::Value, what: &str) -> Vec<String> {
    let mut kinds: Vec<String> = report[what]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_owned())
        .collect();
    kinds.sort();
    kinds
}

fn scan(cli: &Cli) -> serde_json::Value {
    cli.run(&["scan", "--library", "trips", "--json"]).ok().json()
}

/// How often the journal of `trips` records a tag being added.
fn tags_added(cli: &Cli) -> usize {
    cli.journal_of("trips").matches("\"op\":\"tag.add\"").count()
}

#[test]
fn an_interrupted_scan_continues_and_ends_with_one_asset_per_file() {
    // (the failpoint, how many files were finished when it was reached)
    for (point, finished) in [
        ("scan.sidecar_one@1", 0),
        ("scan.sidecar_one@2", 1),
        ("scan.sidecar_one@5", 4),
        ("scan.sidecars", SCAN_FILES),
    ] {
        let cli = external();
        let before = folder(&cli);
        let crashed = cli.crash(point, &["scan", "--library", "trips"]);
        assert_eq!(
            crashed.code, EXIT_FAILPOINT,
            "{point}: the failpoint was not reached\n{}",
            crashed.stderr
        );

        // Said, not hidden; and nothing is an error.
        let report = cli.run(&["verify", "--json"]).json();
        assert!(
            kinds_of(&report, "warnings").contains(&"interrupted-import".to_owned()),
            "{point}: {report:#}"
        );
        let errors = kinds_of(&report, "errors");
        assert!(
            errors.iter().all(|k| k == "index-mismatch"),
            "{point}: only the index may be behind: {report:#}"
        );
        let made = external_assets(&cli);
        // The sidecar the process died after is there as well.
        let written = if point.starts_with("scan.sidecar_one") {
            finished + 1
        } else {
            finished
        };
        assert_eq!(made.len() as u64, written, "{point}");

        let again = scan(&cli);
        assert_eq!(
            again["hashed"].as_u64().unwrap(),
            SCAN_FILES - finished,
            "{point}: only what the first run had not finished is read: {again:#}"
        );
        assert_eq!(again["assets"].as_u64().unwrap(), SCAN_FILES - written, "{point}: {again:#}");
        assert_clean(&cli, point);
        let now = external_assets(&cli);
        assert_eq!(now.len() as u64, SCAN_FILES, "{point}: every file is one asset");
        for asset in &made {
            assert!(now.contains(asset), "{point}: {asset:?} kept its id and its place");
        }
        let mut places: Vec<&String> = now.iter().map(|(_, at)| at).collect();
        places.sort();
        places.dedup();
        assert_eq!(places.len() as u64, SCAN_FILES, "{point}: no file is two assets");
        let once_more = scan(&cli);
        assert_eq!(
            (once_more["hashed"].as_u64(), once_more["assets"].as_u64()),
            (Some(0), Some(0)),
            "{point}: {once_more:#}"
        );
        assert_eq!(folder(&cli), before, "{point}: the folder is as it was");
    }
}

#[test]
fn an_interrupted_scan_can_also_be_repaired_without_the_folder() {
    let cli = external();
    let before = folder(&cli);
    let crashed = cli.crash("scan.sidecar_one@3", &["scan", "--library", "trips"]);
    assert_eq!(crashed.code, EXIT_FAILPOINT, "{}", crashed.stderr);
    let away = cli.src().with_extension("unmounted");
    std::fs::rename(cli.src(), &away).unwrap();

    let repair = cli.run(&["repair"]).ok();
    assert!(
        format!("{}{}", repair.stdout, repair.stderr).contains("an import was interrupted"),
        "{}{}",
        repair.stdout,
        repair.stderr
    );
    let run = cli.run(&["verify", "--full", "--json"]);
    let report = run.json();
    assert_eq!(kinds_of(&report, "warnings"), ["library-offline"], "{report:#}");
    assert_eq!(kinds_of(&report, "errors"), [] as [&str; 0], "{report:#}");
    assert_eq!(external_assets(&cli).len(), 3, "the three that were written are assets");
    assert!(!cli.src().exists(), "nothing put the folder back");

    std::fs::rename(&away, cli.src()).unwrap();
    let again = scan(&cli);
    assert_eq!(again["assets"].as_u64(), Some(SCAN_FILES - 3), "{again:#}");
    assert_clean(&cli, "after the folder came back");
    assert_eq!(folder(&cli), before);
}

#[test]
fn a_scan_killed_while_recording_a_move_or_a_loss_heals() {
    // The move's rewrite is the first sidecar this scan writes; the tag is
    // the first operation it appends.
    for point in ["scan.sidecar_one@1", "op.validated", "op.appended", "scan.sidecars"] {
        let cli = external();
        scan(&cli);
        let assets = external_assets(&cli);
        let moved = assets.iter().find(|(_, at)| at.ends_with("shot.png")).unwrap().0.clone();
        let lost = assets.iter().find(|(_, at)| at.ends_with("d0/p0.jpg")).unwrap().0.clone();
        std::fs::rename(cli.src().join("shot.png"), cli.src().join("d1/screenshot.png")).unwrap();
        std::fs::remove_file(cli.src().join("d0/p0.jpg")).unwrap();
        let before = folder(&cli);

        let crashed = cli.crash(point, &["scan", "--library", "trips"]);
        assert_eq!(
            crashed.code, EXIT_FAILPOINT,
            "{point}: the failpoint was not reached\n{}",
            crashed.stderr
        );
        // The move is the first thing this scan writes, so every point is
        // reached with the sidecar already rewritten.
        let at_kill = external_assets(&cli);
        let place = &at_kill.iter().find(|(id, _)| *id == moved).unwrap().1;
        assert!(place.ends_with("d1/screenshot.png"), "{point}: the move was written: {place}");
        // The tag is in the journal only once the journal was appended to.
        let appended = usize::from(matches!(point, "op.appended" | "scan.sidecars"));
        assert_eq!(tags_added(&cli), appended, "{point}: how far the tag got");

        let again = scan(&cli);
        assert_eq!(again["assets"].as_u64(), Some(0), "{point}: {again:#}");
        assert_eq!(
            again["moved"].as_u64(),
            Some(0),
            "{point}: the move is not done twice: {again:#}"
        );
        assert_eq!(
            again["missing"].as_u64(),
            Some(1 - appended as u64),
            "{point}: the tag is not added twice: {again:#}"
        );
        // Whatever the first run got done, the second does the rest, once.
        let now = external_assets(&cli);
        assert_eq!(now.len() as u64, SCAN_FILES, "{point}: the same assets");
        let place = &now.iter().find(|(id, _)| *id == moved).unwrap().1;
        assert!(place.ends_with("d1/screenshot.png"), "{point}: {place}");
        assert_eq!(tags_added(&cli), 1, "{point}: tagged once");
        let settled = scan(&cli);
        assert_eq!(
            (
                settled["moved"].as_u64(),
                settled["missing"].as_u64(),
                settled["found"].as_u64()
            ),
            (Some(0), Some(0), Some(0)),
            "{point}: {settled:#}"
        );
        assert_eq!(tags_added(&cli), 1, "{point}");

        // The file that is gone is the one thing verify has to say.
        let run = cli.run(&["verify", "--full", "--json"]);
        let report = run.json();
        assert_eq!(kinds_of(&report, "errors"), ["external-missing"], "{point}: {report:#}");
        assert_eq!(kinds_of(&report, "warnings"), [] as [&str; 0], "{point}: {report:#}");
        let status = cli.run(&["rebuild", "--json"]);
        assert_eq!(status.code, 0, "{point}: {}", status.stderr);
        let after_rebuild = scan(&cli);
        assert_eq!(
            (after_rebuild["missing"].as_u64(), after_rebuild["moved"].as_u64()),
            (Some(0), Some(0)),
            "{point}: the tag and the move are in the truth files: {after_rebuild:#}"
        );
        let tagged = cli.journal_of("trips").matches(lost.as_str()).count();
        assert_eq!(tagged, 1, "{point}: the journal names the lost asset once");
        assert_eq!(folder(&cli), before, "{point}: the folder is as it was");
    }
}

#[test]
fn every_failpoint_of_a_scan_is_one_these_tests_kill_at() {
    let named: Vec<&str> = fotela_core::failpoint::ALL
        .iter()
        .copied()
        .filter(|name| name.starts_with("scan."))
        .collect();
    assert_eq!(named, SCAN_POINTS);
}

// ---- uploads ----------------------------------------------------------------

const UPLOAD_POINTS: &[&str] = &["upload.recorded", "upload.completed"];

/// A photo no other test of this file uploads.
fn upload_photo() -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some("2021:03:04 05:06:07"),
        payload: b"uploaded over the network",
        ..Default::default()
    })
}

/// Send one upload request with `body` and read what comes back until the
/// server answers or dies. Returns every head received (interim ones too).
fn send_upload(server: &Server, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Vec<String> {
    use std::io::{Read, Write};
    let mut tcp = std::net::TcpStream::connect(&server.addr).unwrap();
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nX-Fotela-Request: 1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len(),
        addr = server.addr
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    tcp.write_all(head.as_bytes()).unwrap();
    // The server may die before it has read everything; that is the point.
    let _ = tcp.write_all(body);
    let mut bytes = Vec::new();
    let _ = tcp.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes)
        .split("\r\n\r\n")
        .filter(|h| h.starts_with("HTTP/1.1 "))
        .map(str::to_owned)
        .collect()
}

fn header_of<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (n, v) = l.split_once(':')?;
        n.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// The path of the upload named by the `104` among `heads`.
fn upload_path(heads: &[String]) -> String {
    let interim = heads
        .iter()
        .find(|h| h.starts_with("HTTP/1.1 104"))
        .unwrap_or_else(|| panic!("no 104 among {heads:?}"));
    let location = header_of(interim, "location").unwrap();
    location[location.find("/api/v1/uploads/").unwrap()..].to_owned()
}

fn drop_index(cli: &Cli) {
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(cli.data().join("db").join(name));
    }
}

/// The one asset of a library that held nothing before the upload, with its content hash.
fn uploaded_asset(cli: &Cli, photo: &[u8]) -> String {
    let assets = cli.assets();
    assert_eq!(assets.len(), 1, "{assets:?}");
    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    let hash = blake3::hash(photo).to_hex().to_string();
    assert!(dump.contains(&hash), "the asset holds the uploaded bytes");
    assets[0].0.clone()
}

fn empty_library() -> Cli {
    let cli = Cli::new();
    assert!(cli.assets().is_empty());
    cli
}

#[test]
fn a_server_killed_after_recording_an_offset_continues_the_upload_from_it() {
    let cli = empty_library();
    let photo = upload_photo();
    let cut = photo.len() * 6 / 10;
    let failpoint = [("FOTELA_FAILPOINT", std::ffi::OsStr::new("upload.recorded"))];
    let (mut server, _) = Server::start_plain(&cli, &failpoint);
    let name = ("Fotela-Name", "IMG_0042.JPG".to_owned());
    let heads = send_upload(
        &server,
        "POST",
        "/api/v1/libraries/family/uploads",
        &[
            name.clone(),
            ("Upload-Complete", "?0".into()),
            ("Upload-Length", photo.len().to_string()),
        ],
        &photo[..cut],
    );
    assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));
    let path = upload_path(&heads);
    assert!(heads.iter().all(|h| !h.starts_with("HTTP/1.1 2")), "{heads:?}");

    let (server, _) = Server::start_plain(&cli, &[]);
    let offset = server.head(&path, &[]);
    assert_eq!(offset.status, 204);
    let at: usize = offset.header("upload-offset").unwrap().parse().unwrap();
    // The body is under 16 MiB, so the first offset recorded is the one at its end.
    assert_eq!(at, cut);
    let heads = send_upload(
        &server,
        "PATCH",
        &path,
        &[
            ("Upload-Offset", at.to_string()),
            ("Content-Type", "application/partial-upload".into()),
        ],
        &photo[at..],
    );
    let last = heads.last().unwrap();
    assert!(last.starts_with("HTTP/1.1 200"), "{heads:?}");
    assert_eq!(header_of(last, "fotela-outcome"), Some("imported"));
    drop(server);
    uploaded_asset(&cli, &photo);
    assert_clean(&cli, "upload.recorded");
}

#[test]
fn a_server_killed_after_the_last_byte_imports_the_upload_when_it_next_starts() {
    for without_index in [false, true] {
        let cli = empty_library();
        let photo = upload_photo();
        let failpoint = [("FOTELA_FAILPOINT", std::ffi::OsStr::new("upload.completed"))];
        let (mut server, _) = Server::start_plain(&cli, &failpoint);
        let heads = send_upload(
            &server,
            "POST",
            "/api/v1/libraries/family/uploads",
            &[("Fotela-Name", "IMG_0042.JPG".into()), ("Upload-Complete", "?1".into())],
            &photo,
        );
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));
        let path = upload_path(&heads);
        if without_index {
            drop_index(&cli);
        }

        let (server, _) = Server::start_plain(&cli, &[]);
        assert_eq!(server.head(&path, &[]).status, 404, "the upload is settled");
        drop(server);
        uploaded_asset(&cli, &photo);
        assert_clean(&cli, &format!("upload.completed, without the index: {without_index}"));
    }
}

#[test]
fn a_server_killed_between_an_uploads_commit_and_its_sidecar_adopts_it_when_it_next_starts() {
    for without_index in [false, true] {
        let cli = empty_library();
        let photo = upload_photo();
        let failpoint = [("FOTELA_FAILPOINT", std::ffi::OsStr::new("import.committed_one"))];
        let (mut server, _) = Server::start_plain(&cli, &failpoint);
        let heads = send_upload(
            &server,
            "POST",
            "/api/v1/libraries/family/uploads",
            &[("Fotela-Name", "IMG_0042.JPG".into()), ("Upload-Complete", "?1".into())],
            &photo,
        );
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));
        upload_path(&heads);
        // The original is at its final path, with no sidecar.
        assert!(cli.assets().is_empty());
        if without_index {
            drop_index(&cli);
        }

        let (server, _) = Server::start_plain(&cli, &[]);
        drop(server);
        uploaded_asset(&cli, &photo);
        assert_clean(&cli, &format!("import.committed_one, without the index: {without_index}"));
    }
}

#[test]
fn a_server_killed_between_a_live_photos_commits_and_its_sidecar_adopts_the_pair_when_it_next_starts() {
    for without_index in [false, true] {
        let cli = empty_library();
        let still = upload_photo();
        let video = mov(&MovSpec {
            duration_ms: 2500,
            payload: b"the video half",
            ..Default::default()
        });
        // The second commit is the video's: both halves are at their final
        // paths, neither has a sidecar.
        let failpoint = [("FOTELA_FAILPOINT", std::ffi::OsStr::new("import.committed_one@2"))];
        let (mut server, _) = Server::start_plain(&cli, &failpoint);
        let group = |name: &str| {
            vec![
                ("Fotela-Name", name.to_owned()),
                ("Fotela-Group", "live-1".to_owned()),
                ("Fotela-Parts", "2".to_owned()),
                ("Upload-Complete", "?1".to_owned()),
            ]
        };
        let held = send_upload(
            &server,
            "POST",
            "/api/v1/libraries/family/uploads",
            &group("IMG_7.HEIC"),
            &still,
        );
        let last = held.last().unwrap();
        assert_eq!(header_of(last, "fotela-outcome"), Some("held"), "{held:?}");
        send_upload(
            &server,
            "POST",
            "/api/v1/libraries/family/uploads",
            &group("IMG_7.MOV"),
            &video,
        );
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));
        assert!(cli.assets().is_empty());
        if without_index {
            drop_index(&cli);
        }

        let (server, _) = Server::start_plain(&cli, &[]);
        drop(server);
        let assets = cli.assets();
        assert_eq!(assets.len(), 1, "one asset: {assets:?}");
        assert_eq!(assets[0].1, 2, "the picture and its video");
        assert_clean(
            &cli,
            &format!("a pair at import.committed_one@2, without the index: {without_index}"),
        );
    }
}

#[test]
fn every_failpoint_of_an_upload_is_one_these_tests_reach() {
    let named: Vec<&str> = fotela_core::failpoint::ALL
        .iter()
        .copied()
        .filter(|name| name.starts_with("upload."))
        .collect();
    assert_eq!(named, UPLOAD_POINTS);
}

#[test]
fn an_interrupted_emptying_of_the_trash_heals() {
    for point in [
        "trash.run_written",
        "op.appended",
        "purge.blob_deleted@1",
        "purge.sidecar_deleted",
        "trash.batch_done",
    ] {
        let cli = Cli::new();
        cli.import().ok();
        let live = cli.assets().into_iter().find(|(_, blobs)| *blobs == 2).unwrap().0;
        cli.run(&["trash", "add", &live, "--library", "family"]).ok();
        let crashed = cli.crash(
            point,
            &["trash", "empty", "--library", "family", "--older-than", "0d", "--apply"],
        );
        assert_eq!(crashed.code, EXIT_FAILPOINT, "{point}: {}", crashed.stderr);

        // The record of a run that died names what it set out to do, has no end, and stays.
        let runs = cli.files(&format!("meta/{}/trash", cli.family_folder()));
        assert_eq!(runs.len(), 1, "{point}");
        let record = cli.trash_run(&runs[0]);
        let run: serde_json::Value = serde_json::from_str(&record).unwrap();
        assert_eq!(run["planned"][0]["asset_id"], live.as_str(), "{point}");
        assert!(run.get("outcome").is_none(), "{point}");

        cli.run(&["repair"]).ok();
        assert_clean(&cli, point);
        // Emptying again finishes what is left, and nothing is half done.
        cli.run(&["trash", "empty", "--library", "family", "--older-than", "0d", "--apply"])
            .ok();
        assert_clean(&cli, point);
        assert_eq!(cli.trash_run(&runs[0]), record, "{point}");
        assert_eq!(cli.assets().len(), 11, "{point}");
    }
}

#[test]
fn an_import_of_a_trashed_file_killed_before_the_restore_leaves_it_in_the_trash() {
    let cli = Cli::new();
    cli.import().ok();
    let one = cli.assets().into_iter().find(|(_, blobs)| *blobs == 1).unwrap().0;
    cli.run(&["trash", "add", &one, "--library", "family"]).ok();

    let crashed = cli.crash(
        "op.validated",
        &["import", cli.src().to_str().unwrap(), "--library", "family"],
    );
    assert_eq!(crashed.code, EXIT_FAILPOINT, "{}", crashed.stderr);
    let listed = cli.run(&["trash", "list", "--library", "family", "--json"]).ok().json();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed:#}");
    assert_eq!(listed[0]["asset_id"], one.as_str());

    let again = cli.import().ok();
    assert!(again.stdout.contains("1 restored from the trash"), "{}", again.stdout);
    assert!(
        cli.run(&["trash", "list", "--library", "family", "--json"])
            .ok()
            .json()
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_clean(&cli, "op.validated");
}

/// The steps of joining an invitation without a relation; `join.family_written` comes only with one.
const JOIN_POINTS: [&str; 3] = ["join.library_made", "join.library_recorded", "join.account_written"];

#[test]
fn every_failpoint_of_joining_is_one_these_tests_kill_at() {
    let named: Vec<&str> = fotela_core::failpoint::ALL
        .iter()
        .copied()
        .filter(|name| name.starts_with("join."))
        .collect();
    let mut tested = JOIN_POINTS.to_vec();
    tested.push("join.family_written");
    assert_eq!(named, tested);
}

/// Cheap hashes, and wrong links never slowed.
const JOIN_TUNING: &str = "batch_files=4,durable=0,password_memory_kib=64,password_passes=1,\
                           login_delay_after=1000,login_lock_after=1000";
const ANNA: &str = "anna's long password";
const BEN: &str = "ben's long password";

fn join_server(cli: &Cli, failpoint: Option<&str>) -> Server {
    let mut env = vec![("FOTELA_DEBUG_TUNING", std::ffi::OsStr::new(JOIN_TUNING))];
    if let Some(point) = failpoint {
        env.push(("FOTELA_FAILPOINT", std::ffi::OsStr::new(point)));
    }
    Server::start_listening(cli, &["--listen", "127.0.0.1:0"], &env)
}

fn join_again(server: &Server, token: &str) -> Option<Reply> {
    let body = serde_json::json!({ "token": token, "login": "ben.k", "name": "Ben K", "password": BEN }).to_string();
    // A server that dies mid-request closes the connection without an answer.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| server.post("/api/join", &body, &[]))).ok()
}

#[test]
fn a_server_killed_at_each_step_of_joining_leaves_one_account_owning_one_library() {
    for point in JOIN_POINTS {
        let cli = Cli::new();
        cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
            .ok();
        let mut server = join_server(&cli, Some(point));
        let anna = server.login("anna", ANNA);
        let cookie = [("Cookie", anna.as_str())];
        let body = serde_json::json!({ "name": "Ben", "role": "member" }).to_string();
        let made = server.post("/api/v1/invitations", &body, &cookie);
        assert_eq!(made.status, 201, "{point}");
        let made = made.json();
        let token = made["token"].as_str().unwrap().to_owned();
        let id = made["invitation"]["link_id"].as_str().unwrap().to_owned();

        assert!(join_again(&server, &token).is_none(), "{point}: the server answered");
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT), "{point}");
        drop(server);

        let server = join_server(&cli, None);
        let anna = server.login("anna", ANNA);
        let cookie = [("Cookie", anna.as_str())];
        let second = join_again(&server, &token).expect("an answer");
        if point == "join.account_written" {
            // The account carries the invitation: it was used, and the first password is his.
            assert_eq!(second.status, 404, "{point}");
            let body = serde_json::json!({ "login": "ben.k", "password": BEN }).to_string();
            assert_eq!(server.post("/api/v1/session", &body, &[]).status, 200, "{point}");
        } else {
            assert_eq!(second.status, 201, "{point}: {}", String::from_utf8_lossy(&second.body));
        }
        assert_eq!(join_again(&server, &token).expect("an answer").status, 404, "{point}");
        let read = server.request(&format!("/api/v1/invitations/{id}"), &cookie).json();
        assert_eq!(read["invitation"]["state"], "used", "{point}");

        let accounts = server.request("/api/v1/accounts", &cookie).json();
        let bens: Vec<&serde_json::Value> = accounts["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["login"] == "ben.k" && a["removed"] != true)
            .collect();
        assert_eq!(bens.len(), 1, "{point}: {accounts}");
        let grants = bens[0]["grants"].as_array().unwrap();
        assert_eq!(grants.len(), 1, "{point}: {grants:?}");
        assert_eq!(grants[0]["level"], "owner", "{point}");
        let own = grants[0]["library"].as_str().unwrap().to_owned();

        let libraries = server.request("/api/v1/libraries", &cookie).json();
        let all = libraries["libraries"].as_array().unwrap();
        let named: Vec<&str> = all.iter().filter_map(|l| l["slug"].as_str()).collect();
        assert!(named.contains(&own.as_str()), "{point}: {named:?}");
        let theirs = all.iter().find(|l| l["slug"] == own.as_str()).unwrap();
        assert_eq!(theirs["name"], "Ben K", "{point}");
        // `family`, his, and at most one left empty by a crash before it was recorded.
        let most = if point == "join.library_made" { 3 } else { 2 };
        assert!(all.len() <= most && all.len() >= 2, "{point}: {named:?}");
        // No other account was given his library.
        for other in accounts["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["login"] != "ben.k")
        {
            let theirs = other["grants"].as_array().map(Vec::as_slice).unwrap_or_default();
            assert!(!theirs.iter().any(|g| g["library"] == own.as_str()), "{point}: {other}");
        }
        drop(server);
        assert_clean(&cli, point);
    }
}

#[test]
fn a_server_killed_after_the_family_is_written_leaves_the_member_and_the_fact_and_the_invitation_spent() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
        .ok();
    let mut server = join_server(&cli, Some("join.family_written"));
    let anna = server.login("anna", ANNA);
    let cookie = [("Cookie", anna.as_str())];
    let kit = server.post("/api/v1/family/members", r#"{"name": "Kit"}"#, &cookie);
    assert_eq!(kit.status, 200);
    let kit = kit.json()["member"]["member_id"].as_str().unwrap().to_owned();
    let body = serde_json::json!({ "name": "Ben", "role": "member", "own_library": false,
                                   "relation": { "kind": "parent", "of": kit } });
    let made = server.post("/api/v1/invitations", &body.to_string(), &cookie);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
    let token = made.json()["token"].as_str().unwrap().to_owned();

    assert!(join_again(&server, &token).is_none(), "the server answered");
    assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT));
    drop(server);

    let server = join_server(&cli, None);
    // The account carries the invitation: it is spent, and the password given is his.
    assert_eq!(join_again(&server, &token).expect("an answer").status, 404);
    let ben = server.login("ben.k", BEN);
    let family = server.request("/api/v1/family", &[("Cookie", ben.as_str())]).json();
    let me = family["me"].as_str().expect("his member was made").to_owned();
    assert_eq!(
        family["relations"],
        serde_json::json!([{ "kind": "parent", "a": me, "b": kit }])
    );
    let named: Vec<&str> = family["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["name"] == "Ben K")
        .filter_map(|m| m["member_id"].as_str())
        .collect();
    assert_eq!(named, [me.as_str()], "one member for him: {family}");
}

const GUEST_POINTS: &[&str] = &["guest.imported"];

#[test]
fn every_failpoint_of_a_guests_upload_is_one_these_tests_kill_at() {
    let named: Vec<&str> = fotela_core::failpoint::ALL
        .iter()
        .copied()
        .filter(|name| name.starts_with("guest."))
        .collect();
    assert_eq!(named, GUEST_POINTS);
}

/// A server with a reviewing link on the album `walk`, a guest named Rose let in through it, and
/// her cookie. `point` is the failpoint the server is started with, if any.
fn reviewed_guest(cli: &Cli, point: Option<&str>) -> (Server, String) {
    let failpoint = point.map(|p| [("FOTELA_FAILPOINT", std::ffi::OsStr::new(p))]);
    let (server, _) = Server::start_plain(cli, failpoint.as_ref().map_or(&[][..], |f| &f[..]));
    let op = serde_json::json!({ "op_id": "01JDXN00000000000000000901", "op": "album.create",
                                 "args": { "album_id": "walk", "title": "Walk" } });
    let created = server.change("POST", "/api/v1/libraries/family/ops", &op.to_string(), &[]);
    assert_eq!(created.status, 200, "{}", String::from_utf8_lossy(&created.body));
    // A new link reviews what guests send.
    let made = server.change("POST", "/api/v1/albums/walk/collect", "{}", &[]);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
    let token = made.json()["token"].as_str().unwrap().to_owned();
    let entered = server.change("POST", "/c/guest", r#"{"name": "Rose"}"#, &[("X-Fotela-Link", &token)]);
    assert_eq!(entered.status, 200, "{}", String::from_utf8_lossy(&entered.body));
    let cookie = entered
        .header("set-cookie")
        .and_then(|c| c.split(';').next())
        .unwrap()
        .to_owned();
    (server, cookie)
}

/// One of Rose's uploads, complete in one request; every head received.
fn guest_sends(server: &Server, cookie: &str, name: &str, group: Option<&str>, body: &[u8]) -> Vec<String> {
    let mut headers = vec![
        ("Cookie", cookie.to_owned()),
        ("Fotela-Name", name.to_owned()),
        ("Fotela-Guest-Name", "Rose".into()),
        ("Upload-Complete", "?1".into()),
    ];
    if let Some(group) = group {
        headers.push(("Fotela-Group", group.to_owned()));
        headers.push(("Fotela-Parts", "2".into()));
    }
    send_upload(server, "POST", "/c/uploads", &headers, body)
}

fn guest_upload_path(heads: &[String]) -> String {
    let interim = heads.iter().find(|h| h.starts_with("HTTP/1.1 104")).expect("a 104");
    let location = header_of(interim, "location").unwrap();
    location[location.find("/c/uploads/").unwrap()..].to_owned()
}

/// What the restarted server says of the one file Rose sent: waiting in the album's list, in no
/// other read. Gives its id.
fn assert_waiting_and_seen_nowhere_else(server: &Server, cookie: &str, uploads: &[String], context: &str) -> String {
    let ask = |path: &str| server.request(path, &[]);
    let waiting = ask("/api/v1/albums/walk/waiting").json();
    let waiting = waiting["assets"].as_array().unwrap();
    assert_eq!(waiting.len(), 1, "{context}: {waiting:?}");
    assert_eq!(waiting[0]["guest_name"], "Rose", "{context}");
    let id = waiting[0]["id"].as_str().unwrap().to_owned();
    let timeline = ask("/api/v1/libraries/family/timeline?limit=100").json();
    assert_eq!(timeline["items"], serde_json::json!([]), "{context}: {timeline}");
    let albums = ask("/api/v1/libraries/family/albums").json();
    assert_eq!(albums["albums"][0]["album_id"], "walk", "{context}: {albums}");
    assert_eq!(albums["albums"][0]["count"], 0, "{context}: in no album: {albums}");
    assert_eq!(ask(&format!("/api/v1/assets/{id}")).status, 404, "{context}");
    let changes = ask("/api/v1/libraries/family/changes").json();
    let listed = changes["changes"].as_array().expect("a list of changes");
    assert!(
        listed.iter().all(|c| c["id"] != id.as_str()),
        "{context}: not in the changes feed: {changes}"
    );
    let trash = ask("/api/v1/libraries/family/trash");
    assert_eq!(trash.status, 200, "{context}");
    assert_eq!(trash.json()["items"], serde_json::json!([]), "{context}: not in the trash");
    // The uploads are settled: their state is gone.
    for upload in uploads {
        assert_eq!(server.head(upload, &[("Cookie", cookie)]).status, 404, "{context}");
    }
    // The guest sees it as theirs, waiting.
    let mine = server.request("/c/mine", &[("Cookie", cookie)]).json();
    assert_eq!(
        mine,
        serde_json::json!([{ "id": id, "version": mine[0]["version"], "waiting": true }]),
        "{context}"
    );
    id
}

#[test]
fn a_server_killed_between_a_guests_import_and_its_record_leaves_the_file_waiting_and_seen_nowhere_else() {
    for without_index in [false, true] {
        let cli = empty_library();
        let photo = upload_photo();
        let (mut server, cookie) = reviewed_guest(&cli, Some("guest.imported"));
        let heads = guest_sends(&server, &cookie, "IMG_0042.JPG", None, &photo);
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT), "{heads:?}");
        let upload = guest_upload_path(&heads);
        // Imported, and the link's record not written.
        assert_eq!(cli.assets().len(), 1);
        let before = journal_seq(&cli);
        if without_index {
            drop_index(&cli);
        }

        let (server, _) = Server::start_plain(&cli, &[]);
        let context = format!("guest.imported, without the index: {without_index}");
        assert_waiting_and_seen_nowhere_else(&server, &cookie, &[upload], &context);
        drop(server);
        assert!(journal_seq(&cli) > before, "{context}: the restart wrote the record");
        assert_clean(&cli, &context);
    }
}

#[test]
fn a_server_killed_between_a_guests_live_photo_import_and_its_record_leaves_the_pair_waiting_as_one_asset() {
    for without_index in [false, true] {
        let cli = empty_library();
        let still = upload_photo();
        let video = mov(&MovSpec {
            duration_ms: 2500,
            payload: b"the video half",
            ..Default::default()
        });
        let (mut server, cookie) = reviewed_guest(&cli, Some("guest.imported"));
        let first = guest_sends(&server, &cookie, "IMG_7.HEIC", Some("live-1"), &still);
        assert_eq!(header_of(first.last().unwrap(), "fotela-outcome"), Some("held"), "{first:?}");
        let second = guest_sends(&server, &cookie, "IMG_7.MOV", Some("live-1"), &video);
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT), "{second:?}");
        let uploads = [guest_upload_path(&first), guest_upload_path(&second)];
        let assets = cli.assets();
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_eq!(assets[0].1, 2, "the picture and its video");
        let before = journal_seq(&cli);
        if without_index {
            drop_index(&cli);
        }

        let (server, _) = Server::start_plain(&cli, &[]);
        let context = format!("a guest's pair at guest.imported, without the index: {without_index}");
        assert_waiting_and_seen_nowhere_else(&server, &cookie, &uploads, &context);
        drop(server);
        assert!(journal_seq(&cli) > before, "{context}: the restart wrote the record");
        assert_clean(&cli, &context);
    }
}

#[test]
fn a_server_killed_again_while_adopting_a_guests_file_still_leaves_it_waiting_after_the_next_start() {
    for without_index in [false, true] {
        let cli = empty_library();
        let photo = upload_photo();
        // The content is at its final path with no sidecar.
        let (mut server, cookie) = reviewed_guest(&cli, Some("import.committed_one"));
        let heads = guest_sends(&server, &cookie, "IMG_0042.JPG", None, &photo);
        assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT), "{heads:?}");
        let upload = guest_upload_path(&heads);
        assert!(cli.assets().is_empty());
        if without_index {
            drop_index(&cli);
        }

        // The start adopts it, writes its sidecar, and dies before the link's record.
        let point = std::ffi::OsStr::new("guest.imported");
        let mut dying = cli.spawn_with(&["serve", "--port", "0"], &[("FOTELA_FAILPOINT", point)]);
        assert_eq!(dying.wait().unwrap().code(), Some(EXIT_FAILPOINT));
        assert_eq!(cli.assets().len(), 1, "adopted");
        let before = journal_seq(&cli);

        let (server, _) = Server::start_plain(&cli, &[]);
        let context = format!("adopted, then guest.imported, without the index: {without_index}");
        assert_waiting_and_seen_nowhere_else(&server, &cookie, &[upload], &context);
        drop(server);
        assert!(journal_seq(&cli) > before, "{context}: the restart wrote the record");
        assert_clean(&cli, &context);
    }
}

// ---- settling a group of similar photos -------------------------------------

const KEEP_OP_ID: &str = "01JDXK00000000000000000000";
/// What keeping one of two photos and merging records: what the kept one gains, then the trashing.
const KEEP_OPS: [&str; 4] = ["album.add", "tag.add", "favorite.set", "asset.trash"];
const ONE_APPEND: u64 = 4096;

/// Two photos; the second, which is to go, is in an album, tagged and a favourite. Returns the
/// id of the one to keep and of the one to go.
fn two_to_settle() -> (Cli, String, String) {
    let cli = Cli::new();
    cli.import().ok();
    // Two that were taken at a known time, so that the kept one gains none from the other.
    let mut dated = (cli.sidecars().into_iter())
        .map(|(_, v)| v)
        .filter(|v| v["blobs"].as_array().unwrap().len() == 1 && v["blobs"][0]["mime"] == "image/jpeg")
        .map(|v| v["asset_id"].as_str().unwrap().to_owned());
    let (kept, gone) = (dated.next().unwrap(), dated.next().unwrap());
    for (op, args) in [
        ("album.create", serde_json::json!({ "album_id": "walk", "title": "Walk" })),
        ("album.add", serde_json::json!({ "album_id": "walk", "assets": [gone] })),
        ("tag.add", serde_json::json!({ "assets": [gone], "tag": "sea" })),
        ("favorite.set", serde_json::json!({ "assets": [gone], "value": true })),
    ] {
        cli.run(&["debug", "op", "--library", "family", op, &args.to_string()]).ok();
    }
    (cli, kept, gone)
}

/// A server whose journal segments hold `segment` records: a group that does not fit into the
/// newest one is recorded with more than one append.
fn keeping_server(cli: &Cli, segment: u64, failpoint: Option<&str>) -> Server {
    let tuning = format!(
        "batch_files=4,durable=0,segment_max_records={segment},password_memory_kib=64,password_passes=1,keyring_costs_nothing=1"
    );
    let mut env = vec![("FOTELA_DEBUG_TUNING", std::ffi::OsStr::new(&tuning))];
    if let Some(point) = failpoint {
        env.push(("FOTELA_FAILPOINT", std::ffi::OsStr::new(point)));
    }
    Server::start_plain(cli, &env).0
}

/// Ask to keep `kept` and trash `gone`, and return the answer if one came.
fn post_keep(server: &Server, kept: &str, gone: &str) -> Option<Reply> {
    let group = serde_json::json!({ "op_id": KEEP_OP_ID, "keep": [kept], "trash": [gone], "merge": true, "decided": 0 });
    let body = serde_json::json!({ "groups": [group] }).to_string();
    // A server that dies mid-request closes the connection without an answer.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        server.post("/api/v1/libraries/family/similar/keep", &body, &[])
    }))
    .ok()
}

/// Ask a server started with `segment` and `point`, which dies before it answers.
fn killed_while_keeping(cli: &Cli, segment: u64, point: &str, kept: &str, gone: &str) {
    let mut server = keeping_server(cli, segment, Some(point));
    assert!(post_keep(&server, kept, gone).is_none(), "{point}: the server answered");
    assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT), "{point}");
}

/// The operations recorded for the group: those after the four that set the two photos up.
fn group_ops(cli: &Cli) -> Vec<String> {
    (cli.journal_of("family").lines())
        .filter_map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["op"]
                .as_str()
                .map(str::to_owned)
        })
        .skip(4)
        .collect()
}

/// A photo's albums, tags, whether it is a favourite and whether it is in the trash.
fn held(server: &Server, id: &str) -> (serde_json::Value, serde_json::Value, bool, bool) {
    let photo = server.get(&format!("/api/v1/assets/{id}")).json();
    (
        photo["albums"].clone(),
        photo["tags"].clone(),
        photo["favorite"].as_bool().unwrap(),
        photo.get("trashed_at").is_some(),
    )
}

/// What the photo to go had from the start, and what the kept one has once it gained it.
fn everything(trashed: bool) -> (serde_json::Value, serde_json::Value, bool, bool) {
    (serde_json::json!(["walk"]), serde_json::json!(["sea"]), true, trashed)
}

fn nothing() -> (serde_json::Value, serde_json::Value, bool, bool) {
    (serde_json::json!([]), serde_json::json!([]), false, false)
}

/// No server is running: verify finds nothing, and the index is what a rebuild makes.
fn assert_clean_and_as_rebuilt(cli: &Cli, context: &str) {
    assert_clean(cli, context);
    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    cli.run(&["rebuild"]).ok();
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, dump, "{context}");
}

/// The same request again finishes what is left, and records nothing a second time.
fn assert_asked_again_everything_is_there_once(cli: &Cli, kept: &str, gone: &str, context: &str) {
    let server = keeping_server(cli, ONE_APPEND, None);
    let answer = post_keep(&server, kept, gone).expect("an answer").json();
    assert_eq!(
        answer,
        serde_json::json!({ "groups": [{ "op_id": KEEP_OP_ID, "kept": true }] }),
        "{context}"
    );
    assert_eq!(held(&server, kept), everything(false), "{context}");
    assert_eq!(held(&server, gone), everything(true), "{context}");
    drop(server);
    assert_eq!(group_ops(cli), KEEP_OPS, "{context}");
    assert_clean_and_as_rebuilt(cli, context);
}

#[test]
fn a_kill_before_the_append_records_nothing_of_a_group() {
    let (cli, kept, gone) = two_to_settle();
    killed_while_keeping(&cli, ONE_APPEND, "op.validated", &kept, &gone);

    let server = keeping_server(&cli, ONE_APPEND, None);
    assert_eq!(held(&server, &kept), nothing());
    assert_eq!(held(&server, &gone), everything(false));
    drop(server);
    assert!(group_ops(&cli).is_empty());
    assert_clean_and_as_rebuilt(&cli, "op.validated");
    assert_asked_again_everything_is_there_once(&cli, &kept, &gone, "op.validated");
}

#[test]
fn a_kill_after_the_append_leaves_the_whole_group_recorded() {
    let (cli, kept, gone) = two_to_settle();
    killed_while_keeping(&cli, ONE_APPEND, "op.appended", &kept, &gone);

    let server = keeping_server(&cli, ONE_APPEND, None);
    assert_eq!(held(&server, &kept), everything(false));
    assert_eq!(held(&server, &gone), everything(true));
    drop(server);
    assert_eq!(group_ops(&cli), KEEP_OPS);
    assert_clean_and_as_rebuilt(&cli, "op.appended");
    assert_asked_again_everything_is_there_once(&cli, &kept, &gone, "op.appended");
}

#[test]
fn a_kill_between_two_appends_of_a_group_leaves_the_gains_and_no_trashing() {
    // The first with the first append not yet in the index, the second with it there and the
    // segment closed.
    for point in ["op.appended@1", "op.validated@2"] {
        let (cli, kept, gone) = two_to_settle();
        // The newest segment holds one record of the four that set the photos up, so segments of
        // four have room for the three gains and not for the trashing.
        killed_while_keeping(&cli, 4, point, &kept, &gone);
        assert_eq!(group_ops(&cli), KEEP_OPS[..3], "{point}: the group spans two appends");

        let server = keeping_server(&cli, ONE_APPEND, None);
        assert_eq!(held(&server, &kept), everything(false), "{point}");
        assert_eq!(held(&server, &gone), everything(false), "{point}");
        drop(server);
        assert_eq!(group_ops(&cli), KEEP_OPS[..3], "{point}");
        assert_clean_and_as_rebuilt(&cli, point);
        assert_asked_again_everything_is_there_once(&cli, &kept, &gone, point);
    }
}

#[test]
fn a_torn_line_never_trashes_a_photo_whose_gains_were_lost() {
    // The torn line is the trashing of a group recorded in one append, then the last gain of a
    // group that was to go in two.
    for (segment, point, left) in [(ONE_APPEND, "op.appended", 3), (4, "op.appended@1", 2)] {
        let (cli, kept, gone) = two_to_settle();
        killed_while_keeping(&cli, segment, point, &kept, &gone);
        let journal = cli.data().join("meta").join(cli.family_folder()).join("journal");
        let newest = journal.join(list(&journal).pop().unwrap());
        let length = std::fs::metadata(&newest).unwrap().len();
        // Into the last record and not beyond its start: a record is far longer, sealed or not.
        let file = std::fs::File::options().write(true).open(&newest).unwrap();
        file.set_len(length - 20).unwrap();
        drop(file);

        let server = keeping_server(&cli, ONE_APPEND, None);
        let favorite = left == 3;
        assert_eq!(
            held(&server, &kept),
            (serde_json::json!(["walk"]), serde_json::json!(["sea"]), favorite, false),
            "{point}"
        );
        assert_eq!(held(&server, &gone), everything(false), "{point}: not in the trash");
        drop(server);
        assert_eq!(group_ops(&cli), KEEP_OPS[..left], "{point}");
        assert_clean_and_as_rebuilt(&cli, point);
        assert_asked_again_everything_is_there_once(&cli, &kept, &gone, point);
    }
}
