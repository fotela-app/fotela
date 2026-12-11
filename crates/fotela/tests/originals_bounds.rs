//! What serving an original must not do: change the data directory, hold up
//! thumbnails while a download stalls, or keep a whole file in memory.

use crate::common;
use common::*;
use fotela_media::testkit::{CLIP_QUARTERS_SIDEWAYS, JpegSpec, jpeg, photo_jpeg};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MIB: usize = 1024 * 1024;

/// A JPEG the importer accepts, of roughly `size` bytes.
fn big_jpeg(size: usize) -> Vec<u8> {
    let big: Vec<u8> = (0..size).map(|i| (i * 7 + i / 4096) as u8).collect();
    jpeg(&JpegSpec {
        date_time_original: Some("2020:01:01 10:00:00"),
        payload: &big,
        ..Default::default()
    })
}

fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(hash, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

const FNV_START: u64 = 0xcbf29ce484222325;

/// The id of the item called `name` on the dated or the undated timeline.
fn id_of(server: &Server, name: &str) -> String {
    for undated in [0, 1] {
        let page = server
            .get(&format!("/api/v1/libraries/family/timeline?limit=500&undated={undated}"))
            .json();
        for item in page["items"].as_array().unwrap() {
            if item["name"] == name {
                return item["id"].as_str().unwrap().to_owned();
            }
        }
    }
    panic!("{name} is not on the timeline");
}

#[test]
fn fetching_originals_leaves_the_data_directory_byte_for_byte_alone() {
    let cli = Cli::new();
    cli.write("clip.mov", CLIP_QUARTERS_SIDEWAYS.bytes);
    cli.import().ok();

    let snapshot = |cli: &Cli| -> Vec<(String, Vec<u8>)> {
        ["originals", "meta", "db"]
            .iter()
            .flat_map(|sub| {
                cli.files(sub)
                    .into_iter()
                    // `index_epoch` is written by every writable open, the server's included (design §29.3).
                    .filter(|f| !f.ends_with("-wal") && !f.ends_with("-shm") && f != "index_epoch")
                    .map(move |f| (format!("{sub}/{f}"), std::fs::read(cli.data().join(sub).join(&f)).unwrap()))
            })
            .collect()
    };
    let before = snapshot(&cli);
    let derived_before = cli.files("derived");
    {
        let server = Server::start(&cli);
        let mut fetched = 0;
        for undated in [0, 1] {
            let page = server
                .get(&format!("/api/v1/libraries/family/timeline?limit=500&undated={undated}"))
                .json();
            for item in page["items"].as_array().unwrap() {
                let path = format!("/o/{}", item["id"].as_str().unwrap());
                let whole = server.get(&path);
                assert_eq!(whole.status, 200, "{path}");
                assert_eq!(
                    whole.header("content-length").map(|l| l.parse::<usize>().unwrap()),
                    Some(whole.body.len()),
                    "{path}"
                );
                server.request(&path, &[("Range", "bytes=0-99")]);
                server.request(&path, &[("Range", "bytes=-10")]);
                server.head(&path, &[]);
                fetched += 1;
            }
        }
        assert_eq!(fetched, 13, "twelve assets and the clip");
    }
    assert!(snapshot(&cli) == before, "originals/, meta/ or db/ changed");
    assert_eq!(cli.files("derived"), derived_before, "derived/ gained a file");
    let verify = cli.run(&["verify", "--full", "--json"]).ok().json();
    assert!(verify["errors"].as_array().unwrap().is_empty() && verify["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn a_slow_download_does_not_hold_up_thumbnails() {
    let cli = Cli::new();
    // Start from an empty source so only this test's files are imported.
    std::fs::remove_dir_all(cli.src()).unwrap();
    cli.write("big.jpg", &big_jpeg(64 * MIB));
    for n in 1..=4 {
        let date = format!("2021:03:0{n} 10:00:00");
        let payload = format!("p{n}");
        cli.write(
            &format!("p{n}.jpg"),
            &photo_jpeg(
                &JpegSpec {
                    payload: payload.as_bytes(),
                    date_time_original: Some(&date),
                    ..Default::default()
                },
                400,
                200,
            ),
        );
    }
    cli.import().ok();
    let server = Server::start(&cli);
    let big = id_of(&server, "big.jpg");
    let pictures: Vec<String> = (1..=4).map(|n| id_of(&server, &format!("p{n}.jpg"))).collect();

    // More downloads than the server has decoder permits (at most 8), none
    // of them read: the server's writes stall. If the route held a permit
    // for the length of a download, every permit would be taken and the
    // thumbnails below would never come.
    let mut stalled = Vec::new();
    for _ in 0..10 {
        let mut stream = TcpStream::connect(&server.addr).unwrap();
        stream
            .write_all(format!("GET /o/{big} HTTP/1.1\r\nHost: {}\r\n\r\n", server.addr).as_bytes())
            .unwrap();
        stalled.push(stream);
    }
    std::thread::sleep(Duration::from_millis(300));

    let started = Instant::now();
    for _ in 0..2 {
        for id in &pictures {
            for edge in [256, 1440] {
                let reply = server.get(&format!("/t/{id}/{edge}"));
                assert_eq!(reply.status, 200, "/t/{id}/{edge}");
                assert_eq!(reply.header("content-type"), Some("image/jpeg"), "/t/{id}/{edge}");
            }
        }
    }
    assert_eq!(server.get("/api/v1/libraries").status, 200);
    let elapsed = started.elapsed();
    println!("16 thumbnails and the library list with 10 stalled downloads: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(30), "took {elapsed:?}");

    drop(stalled);
    assert_eq!(server.get("/api/v1/libraries").status, 200);
}

/// Resident memory of `pid` in KiB, or why it cannot be read.
fn rss_kib(pid: u32) -> Result<u64, String> {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .map_err(|e| format!("ps cannot be run: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().parse().map_err(|_| format!("ps printed {:?}", text.trim()))
}

/// Download `path` on a raw stream in 1 MiB chunks; return the length and
/// FNV-1a hash of the body.
fn download(addr: &str, path: &str) -> (usize, u64) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .write_all(format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .unwrap();
    let mut chunk = vec![0u8; MIB];
    let mut head = Vec::new();
    let mut in_body = false;
    let (mut len, mut hash) = (0usize, FNV_START);
    loop {
        let n = stream.read(&mut chunk).unwrap();
        if n == 0 {
            break;
        }
        if in_body {
            len += n;
            hash = fnv1a(hash, &chunk[..n]);
            continue;
        }
        let from = head.len().saturating_sub(3);
        head.extend_from_slice(&chunk[..n]);
        if let Some(at) = head[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            let body_at = from + at + 4;
            assert!(
                head.starts_with(b"HTTP/1.1 200"),
                "{}",
                String::from_utf8_lossy(&head[..body_at])
            );
            len += head.len() - body_at;
            hash = fnv1a(hash, &head[body_at..]);
            in_body = true;
        }
    }
    (len, hash)
}

#[test]
fn a_large_original_is_streamed_not_buffered() {
    let cli = Cli::new();
    std::fs::remove_dir_all(cli.src()).unwrap();
    let source = big_jpeg(256 * MIB);
    cli.write("huge.jpg", &source);
    cli.import().ok();
    let expected = (source.len(), fnv1a(FNV_START, &source));
    drop(source);

    let server = Server::start(&cli);
    let id = id_of(&server, "huge.jpg");
    let pid = server.child.id();
    assert_eq!(server.get("/api/v1/libraries").status, 200);

    let baseline = match rss_kib(pid) {
        Ok(kib) => kib,
        Err(why) => {
            println!("server memory cannot be read here: NOT TESTED ({why})");
            assert!(download(&server.addr, &format!("/o/{id}")) == expected);
            return;
        }
    };
    let peak = Arc::new(AtomicU64::new(baseline));
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (peak, stop) = (peak.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Ok(kib) = rss_kib(pid) {
                    peak.fetch_max(kib, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };
    let got = download(&server.addr, &format!("/o/{id}"));
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();

    assert!(got == expected, "length or hash of the body differs");
    let peak = peak.load(Ordering::Relaxed);
    let growth = (peak - baseline) as f64 / 1024.0;
    println!(
        "server memory: baseline {:.1} MiB, peak {:.1} MiB, growth {growth:.1} MiB",
        baseline as f64 / 1024.0,
        peak as f64 / 1024.0
    );
    assert!(growth < 64.0, "growth {growth:.1} MiB while streaming 256 MiB");
}
