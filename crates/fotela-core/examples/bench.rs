//! Scale measurements for P0 (design doc §8.2, §12).
//!
//!   cargo run --release -p fotela-core --example bench -- synth <dir> <count>
//!       write <count> small synthetic photos below <dir>
//!   cargo run --release -p fotela-core --example bench -- rebuild <assets> <ops>
//!       import <assets> synthetic photos into a scratch instance (without
//!       flushing, to get there quickly), append <ops> journal records, then
//!       time a full index rebuild
//!   cargo run --release -p fotela-core --example bench -- places <border file> <points> <assets>
//!       import <assets> synthetic photos taken at the points (latitude and longitude, tab-separated,
//!       a line each), then time looking them up and removing what was found, as `serve` does it

use fotela_core::{Borders, Env, Instance, Looked, Tuning, Viewer};
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_protocol::Op;
use std::path::Path;
use std::time::Instant;

fn synth(dir: &Path, from: u32, count: u32) {
    synth_at(dir, from, count, |n| (22.0 + (n % 100) as f64 / 100.0, 114.0));
}

fn synth_at(dir: &Path, from: u32, count: u32, at: impl Fn(u32) -> (f64, f64)) {
    for n in from..from + count {
        let date = format!(
            "{:04}:{:02}:{:02} {:02}:{:02}:{:02}",
            2005 + n % 20,
            1 + n % 12,
            1 + n % 28,
            n % 24,
            n / 24 % 60,
            n % 60
        );
        let bytes = jpeg(&JpegSpec {
            date_time_original: Some(&date),
            offset_time_original: Some("+08:00"),
            make: Some("Apple"),
            model: Some("iPhone 8"),
            gps: Some(at(n)),
            payload: format!("synthetic photo {n}").as_bytes(),
            ..Default::default()
        });
        let sub = dir.join(format!("{:03}", n / 1000));
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(format!("IMG_{n:06}.JPG")), bytes).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("synth") => synth(Path::new(&args[1]), 0, args[2].parse().unwrap()),
        Some("rebuild") => {
            let assets: u32 = args[1].parse().unwrap();
            let ops: u32 = args[2].parse().unwrap();
            let dir = std::env::temp_dir().join(format!("fotela-bench-{}", std::process::id()));
            let (data, src) = (dir.join("data"), dir.join("src"));
            let env = || Env {
                tuning: Tuning {
                    durable: false,
                    ..Tuning::default()
                },
                ..Env::default()
            };
            Instance::init(&data, &env()).unwrap();
            let mut inst = Instance::open(&data, env()).unwrap();
            inst.create_library("bench", None).unwrap();

            let t = Instant::now();
            synth(&src, 0, assets);
            let report = inst.import("bench", &src).unwrap();
            println!(
                "imported {} assets in {:.1} s (no flushing)",
                report.assets,
                t.elapsed().as_secs_f64()
            );

            let ids: Vec<String> = {
                let dump = inst.dump().unwrap();
                dump.lines()
                    .skip_while(|l| !l.starts_with("# asset "))
                    .skip(1)
                    .take_while(|l| !l.starts_with('#'))
                    .map(|l| l[2..28].to_owned())
                    .collect()
            };
            let t = Instant::now();
            inst.submit(
                "bench",
                Op::AlbumCreate {
                    album_id: "A".into(),
                    title: "Bench".into(),
                },
                None,
                "bench",
            )
            .unwrap();
            for n in 0..ops {
                let asset = ids[(n as usize * 7919) % ids.len()].clone();
                let op = match n % 4 {
                    0 => Op::TagAdd {
                        assets: vec![asset],
                        tag: format!("tag{}", n % 50),
                    },
                    1 => Op::FavoriteSet {
                        assets: vec![asset],
                        value: n % 8 == 1,
                    },
                    2 => Op::AlbumAdd {
                        album_id: "A".into(),
                        assets: vec![asset],
                    },
                    _ => Op::FieldSet {
                        asset,
                        name: "title".into(),
                        value: format!("Title {n}").into(),
                    },
                };
                inst.submit("bench", op, None, "bench").unwrap();
            }
            println!(
                "appended {} journal records in {:.1} s (no flushing)",
                ops + 1,
                t.elapsed().as_secs_f64()
            );

            let before = inst.dump().unwrap();
            let t = Instant::now();
            let report = inst.rebuild_index().unwrap();
            let secs = t.elapsed().as_secs_f64();
            let lib = &report.libraries[0];
            println!(
                "rebuilt index: {} assets + {} journal records in {secs:.2} s",
                lib.sidecars, lib.journal_records
            );
            assert_eq!(before, inst.dump().unwrap(), "rebuilt index differs from the live one");
            println!("rebuilt index equals the live index");

            let t = Instant::now();
            inst.refresh_index().unwrap();
            println!("built again inside the live index in {:.2} s", t.elapsed().as_secs_f64());
            assert_eq!(before, inst.dump().unwrap(), "the refreshed index differs");
            drop(inst);
            std::fs::remove_dir_all(&dir).unwrap();
        }
        Some("places") => places(Path::new(&args[1]), Path::new(&args[2]), args[3].parse().unwrap()),
        _ => eprintln!("usage: bench synth <dir> <count> | rebuild <assets> <ops> | places <border file> <points> <assets>"),
    }
}

/// Photos in one page of the worker in `serve`.
const PAGE: u32 = 300;

fn places(file: &Path, points: &Path, assets: u32) {
    let points: Vec<(f64, f64)> = std::fs::read_to_string(points)
        .unwrap()
        .lines()
        .map(|line| {
            let mut fields = line.split('\t').map(|f| f.parse::<f64>());
            (fields.next().unwrap().unwrap(), fields.next().unwrap().unwrap())
        })
        .collect();
    let dir = std::env::temp_dir().join(format!("fotela-bench-{}", std::process::id()));
    let (data, src) = (dir.join("data"), dir.join("src"));
    let quick = || Env {
        tuning: Tuning {
            durable: false,
            ..Tuning::default()
        },
        ..Env::default()
    };
    Instance::init(&data, &quick()).unwrap();
    let mut inst = Instance::open(&data, quick()).unwrap();
    inst.create_library("bench", None).unwrap();
    // About a kilometre around each point, so that no two photos are at one place.
    synth_at(&src, 0, assets, |n| {
        let (lat, lon) = points[n as usize % points.len()];
        let off = |k: u32| f64::from(n.wrapping_mul(k) % 2001) / 100_000.0 - 0.01;
        (lat + off(7919), lon + off(104_729))
    });
    println!("imported {} assets", inst.import("bench", &src).unwrap().assets);
    drop(inst);

    // Flushing as `serve` does.
    let inst = Instance::open(&data, Env::default()).unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let t = Instant::now();
    let borders = Borders::open(file).unwrap();
    println!("opened the border file in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let (mut finding, mut slowest, mut storing, mut longest) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let (mut after, mut done, mut named) = (String::new(), 0u32, 0u32);
    loop {
        let page = reader.positions_to_look(Looked::Places, borders.id(), &after, PAGE).unwrap();
        let Some(last) = page.last() else { break };
        after = last.asset_id.clone();
        let mut found = Vec::new();
        for position in page {
            let t = Instant::now();
            let placed = borders.find(position.lat, position.lon).unwrap();
            let secs = t.elapsed().as_secs_f64();
            finding += secs;
            slowest = slowest.max(secs);
            named += u32::from(placed.town.is_some());
            found.push((position, placed));
        }
        done += found.len() as u32;
        let t = Instant::now();
        inst.places_put(&found).unwrap();
        let secs = t.elapsed().as_secs_f64();
        storing += secs;
        longest = longest.max(secs);
    }
    println!(
        "looked up {done} positions ({named} in a town) in {finding:.1} s, the slowest {:.1} ms; stored them in {storing:.1} s, the longest page {:.1} ms",
        slowest * 1e3,
        longest * 1e3
    );
    let (mut removing, mut longest, mut removed) = (0.0f64, 0.0f64, 0);
    loop {
        let t = Instant::now();
        let some = inst.looked_clear(Looked::Places, PAGE).unwrap();
        let secs = t.elapsed().as_secs_f64();
        if some == 0 {
            break;
        }
        removed += some;
        removing += secs;
        longest = longest.max(secs);
    }
    println!(
        "removed {removed} in {removing:.1} s, the longest page {:.1} ms",
        longest * 1e3
    );
    drop((reader, viewer, inst));
    std::fs::remove_dir_all(&dir).unwrap();
}
