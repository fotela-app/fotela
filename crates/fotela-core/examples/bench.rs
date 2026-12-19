//! Scale measurements for P0 (design doc §8.2, §12).
//!
//!   cargo run --release -p fotela-core --example bench -- synth <dir> <count>
//!       write <count> small synthetic photos below <dir>
//!   cargo run --release -p fotela-core --example bench -- rebuild <assets> <ops>
//!       import <assets> synthetic photos into a scratch instance (without
//!       flushing, to get there quickly), append <ops> journal records, then
//!       time a full index rebuild

use fotela_core::{Env, Instance, Tuning};
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_protocol::Op;
use std::path::Path;
use std::time::Instant;

fn synth(dir: &Path, from: u32, count: u32) {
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
            gps: Some((22.0 + (n % 100) as f64 / 100.0, 114.0)),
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
        _ => eprintln!("usage: bench synth <dir> <count> | bench rebuild <assets> <ops>"),
    }
}
