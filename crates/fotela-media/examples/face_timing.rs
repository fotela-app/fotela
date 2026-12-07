//! How long finding and describing the faces of one picture takes, with a
//! helper started for each picture (as before `fotela-faces serve`) and with
//! one helper kept running.
//!
//! ```sh
//! cargo build --release -p fotela-faces
//! FOTELA_FACES_DIR=$PWD/target/release cargo run --release -p fotela-media --example face_timing [runs]
//! ```
//!
//! For each model and picture: the median, least and most milliseconds over
//! `runs` (default 20) runs of `detect`, cold (a new helper each time) and
//! warm (the same helper, after one run that built its plans).

use fotela_media::faces::{DIR_ENV, FaceModel, FaceSession, KNOWN_FACES, helper_in};
use image::RgbImage;
use std::time::Instant;

fn spread(mut ms: Vec<f64>) -> String {
    ms.sort_by(f64::total_cmp);
    format!("{:6.1} ({:5.1} to {:5.1})", ms[ms.len() / 2], ms[0], ms[ms.len() - 1])
}

fn main() {
    let runs: usize = std::env::args().nth(1).map_or(20, |n| n.parse().expect("runs is a number"));
    let helper = helper_in(std::env::var_os(DIR_ENV).as_deref(), std::env::current_exe().ok().as_deref())
        .expect("set FOTELA_FACES_DIR to the folder holding fotela-faces");
    let mut pictures: Vec<(String, RgbImage)> = KNOWN_FACES
        .iter()
        .map(|k| (k.file.to_owned(), image::load_from_memory(k.jpeg).unwrap().into_rgb8()))
        .collect();
    let apollo = pictures[3].1.clone();
    let big = image::imageops::resize(&apollo, 1440, 1132, image::imageops::FilterType::Triangle);
    pictures.push(("apollo11.jpg at 1440 x 1132".into(), big));
    println!("{runs} runs each; milliseconds per picture, median (least to most)");
    println!(
        "{:<10} {:<28} {:>5} {:>24} {:>24}",
        "model", "picture", "faces", "a helper per picture", "one helper kept"
    );
    for model in FaceModel::ALL {
        if !helper.has(model) {
            println!("{}: its file is missing", model.name());
            continue;
        }
        let mut kept = FaceSession::new(helper.clone());
        for (name, picture) in &pictures {
            let mut cold = Vec::new();
            for _ in 0..runs {
                let started = Instant::now();
                FaceSession::new(helper.clone()).detect(picture, model).unwrap();
                cold.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            let faces = kept.detect(picture, model).unwrap().faces.len();
            let mut warm = Vec::new();
            for _ in 0..runs {
                let started = Instant::now();
                kept.detect(picture, model).unwrap();
                warm.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            println!(
                "{:<10} {:<28} {:>5} {:>24} {:>24}",
                model.name(),
                name,
                faces,
                spread(cold),
                spread(warm)
            );
        }
    }
}
