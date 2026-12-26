//! `fotela takeout` and `fotela time-zone`: the real binary.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};
use std::io::{BufRead, BufReader, Read};

const SIDECAR: &str = r#"{"title":"t1.jpg","description":"","creationTime":{"timestamp":"1500000000"},"photoTakenTime":{"timestamp":"1436036400"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;

/// A library holding one undated photo, and a Takeout folder that knows when it was taken
/// (2015-07-04 19:00:00 UTC). Returns the Takeout folder.
fn undated() -> (Cli, String) {
    let cli = Cli::new();
    let bytes = jpeg(&JpegSpec {
        date_time_original: None,
        payload: b"undated one",
        ..Default::default()
    });
    cli.write("t1.jpg", &bytes);
    cli.import().ok();
    let takeout = cli.dir.path().join("takeout");
    std::fs::create_dir_all(&takeout).unwrap();
    std::fs::write(takeout.join("t1.jpg"), &bytes).unwrap();
    std::fs::write(takeout.join("t1.jpg.json"), SIDECAR).unwrap();
    let takeout = takeout.to_str().unwrap().to_owned();
    (cli, takeout)
}

struct Server(std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn takeout_dry_runs_then_applies() {
    let (cli, takeout) = undated();
    let before = cli.run(&["debug", "dump"]).ok().stdout;
    assert!(!before.contains("2015-07-04T19:00:00"));

    let dry = cli.run(&["takeout", &takeout, "--library", "family", "--json"]).ok().json();
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["captured"]["recorded"], 1);
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, before);

    let done = cli
        .run(&["takeout", &takeout, "--library", "family", "--apply", "--json"])
        .ok()
        .json();
    assert_eq!(done["applied"], true);
    assert_eq!(done["captured"]["recorded"], 1);
    assert!(cli.run(&["debug", "dump"]).ok().stdout.contains("2015-07-04T19:00:00"));
}

#[test]
fn time_zone_converts_what_takeout_flagged() {
    let (cli, takeout) = undated();
    cli.run(&["takeout", &takeout, "--library", "family", "--apply"]).ok();
    // The tags of the photos: `brought_asset` goes on remembering what the importer recorded.
    let tags = |dump: &str| -> String {
        let rows = dump.split_once("# asset_tag (").expect("the table is in the dump").1;
        rows.lines().skip(1).take_while(|l| !l.starts_with("# ")).collect()
    };
    let before = cli.run(&["debug", "dump"]).ok().stdout;
    assert!(tags(&before).contains("time zone unknown"));

    let report = cli
        .run(&["time-zone", "America/New_York", "--library", "family", "--apply", "--json"])
        .ok()
        .json();
    assert_eq!(report["converted"], 1);
    assert_eq!(report["zone"], "America/New_York");

    let after = cli.run(&["debug", "dump"]).ok().stdout;
    assert!(after.contains("2015-07-04T15:00:00"));
    assert!(!tags(&after).contains("time zone unknown"));
}

#[test]
fn an_unknown_zone_exits_with_2() {
    let (cli, _) = undated();
    let run = cli.run(&["time-zone", "America/NewYork", "--library", "family"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("America/NewYork"), "{}", run.stderr);
}

#[test]
fn the_human_report_says_what_it_would_do() {
    let (cli, takeout) = undated();
    let out = cli.run(&["takeout", &takeout, "--library", "family"]).ok().stdout;
    assert!(out.contains("capture time: 1 to record"), "{out}");
    assert!(out.contains("2015-07  1 tagged"), "{out}");
    assert!(out.contains("dry run: nothing was written"), "{out}");
}

/// Writes a photo into the library's source folder and into the Takeout folder with a sidecar
/// saying it was taken at `taken` (Unix seconds, UTC).
fn photo(cli: &Cli, name: &str, exif: Option<&str>, taken: i64) {
    let bytes = jpeg(&JpegSpec {
        date_time_original: exif,
        payload: name.as_bytes(),
        ..Default::default()
    });
    cli.write(name, &bytes);
    let takeout = cli.dir.path().join("takeout");
    std::fs::create_dir_all(&takeout).unwrap();
    std::fs::write(takeout.join(name), &bytes).unwrap();
    let sidecar = format!(
        r#"{{"title":"{name}","description":"","creationTime":{{"timestamp":"1500000000"}},"photoTakenTime":{{"timestamp":"{taken}"}}}}"#
    );
    std::fs::write(takeout.join(format!("{name}.json")), sidecar).unwrap();
}

#[test]
fn the_month_lines_say_the_suggested_offset_and_where_it_came_from() {
    let cli = Cli::new();
    // Dated photos give the offsets: January is UTC-05:00, July is UTC+05:30 (two photos).
    photo(&cli, "a.jpg", Some("2015:01:10 07:00:00"), 1420891200);
    photo(&cli, "c.jpg", Some("2015:07:10 12:30:00"), 1436511600);
    photo(&cli, "d.jpg", Some("2015:07:11 12:30:00"), 1436598000);
    // Undated photos are the ones that get tagged.
    photo(&cli, "b.jpg", None, 1425988800);
    photo(&cli, "e.jpg", None, 1437393600);
    cli.import().ok();
    let takeout = cli.dir.path().join("takeout");
    let takeout = takeout.to_str().unwrap();

    let out = cli.run(&["takeout", takeout, "--library", "family"]).ok().stdout;
    let lines: Vec<&str> = out.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("capture times recorded in UTC"))
        .unwrap_or_else(|| panic!("no month section:\n{out}"));
    assert_eq!(
        lines[at],
        "capture times recorded in UTC, tagged \"time zone unknown\"; choose their zone with `fotela time-zone`:"
    );
    assert_eq!(
        lines[at + 1],
        "  2015-03  1 tagged, nearby photos suggest UTC-05:00 (1 photo, from 2015-01)"
    );
    assert_eq!(
        lines[at + 2],
        "  2015-07  1 tagged, nearby photos suggest UTC+05:30 (2 photos)"
    );
    assert_eq!(
        lines[at + 3],
        "dry run: nothing was written; run again with --apply to record this"
    );
    assert_eq!(lines.len(), at + 4, "{out}");
}

#[test]
fn a_month_with_no_dated_photos_anywhere_says_no_suggestion() {
    let (cli, takeout) = undated();
    let out = cli.run(&["takeout", &takeout, "--library", "family"]).ok().stdout;
    assert!(out.contains("\n  2015-07  1 tagged, no suggestion\n"), "{out}");
}

#[test]
fn the_counts_lines_follow_the_wording_of_the_brief() {
    let (cli, takeout) = undated();
    let out = cli.run(&["takeout", &takeout, "--library", "family", "--apply"]).ok().stdout;
    let expected = "\
1 media files: 1 in the library, 0 not in it, 0 with the same name but other content
  0 without a sidecar, 0 with an unreadable sidecar, 0 copies of an asset already handled
capture time: 1 recorded (0 within a day of the upload, tagged \"date near upload\"), 0 already dated, 0 only an upload time, 0 none in the sidecar
description:  0 recorded, 0 already had one, 1 none in the sidecar
place:        0 recorded, 0 already had one, 1 none in the sidecar
favourite:    0 recorded, 0 already a favourite, 1 not favourited
";
    assert!(out.starts_with(expected), "{out}");
    assert!(!out.contains("dry run"), "{out}");
}

#[test]
fn the_time_zone_report_says_to_convert_then_converted() {
    let (cli, takeout) = undated();
    cli.run(&["takeout", &takeout, "--library", "family", "--apply"]).ok();
    let heading = "zone America/New_York (the IANA time-zone database compiled into fotela (jiff-tzdb))";
    let dry = cli.run(&["time-zone", "America/New_York", "--library", "family"]).ok().stdout;
    assert_eq!(
        dry,
        format!(
            "{heading}\n1 to convert, 0 outside the dates given, 0 changed since and left alone\n\
             dry run: nothing was written; run again with --apply to record this\n"
        )
    );
    let done = cli
        .run(&["time-zone", "America/New_York", "--library", "family", "--apply"])
        .ok()
        .stdout;
    assert_eq!(
        done,
        format!("{heading}\n1 converted, 0 outside the dates given, 0 changed since and left alone\n")
    );
}

#[test]
fn the_commands_refuse_to_run_while_serve_is_running() {
    let (cli, takeout) = undated();
    let mut child = cli.spawn(&["serve", "--port", "0", "--json"]);
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let server = Server(child);
    // The announcement is pretty-printed JSON; wait for its last line.
    let mut announced = String::new();
    while !announced.trim_end().ends_with('}') {
        if out.read_line(&mut announced).unwrap() == 0 {
            let mut err = String::new();
            let mut server = server;
            let _ = server.0.stderr.take().unwrap().read_to_string(&mut err);
            panic!("the server exited before announcing itself: {announced}{err}");
        }
    }

    let run = cli.run(&["takeout", &takeout, "--library", "family"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("in use"), "{}", run.stderr);
    let run = cli.run(&["time-zone", "America/New_York", "--library", "family"]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("in use"), "{}", run.stderr);
    drop(server);
}
