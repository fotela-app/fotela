//! `fotela faces status|detect|clear --library <slug>`: the faces found on a
//! library's photos, while no server runs (the face-clustering change). What
//! is found is kept under `derived/`, as `serve` keeps it; names and answers
//! are in the journal and none of these commands touches them.

use crate::{Failure, env, print};
use clap::Subcommand;
use fotela_core::faces::{FaceEngine, FaceModel, LibraryFaces, Looked, this_helper};
use fotela_core::{Instance, Viewer};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum FacesCommand {
    /// Whether faces are on, the model, and how many photos have been looked at under it.
    Status {
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
    /// Look at every photo not looked at yet under the library's model, as the server does in
    /// the background, and say how far it came.
    Detect {
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
    /// Remove what was found on the library's photos under every model; it is found again.
    /// Names and answers are kept.
    Clear {
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
}

#[derive(Serialize)]
struct Status {
    library: String,
    enabled: bool,
    model: String,
    /// The model's version on this machine; absent when it cannot be used.
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    /// Why the model cannot be used.
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<String>,
    /// Photos whose faces are kept under `version`, of `total`; absent
    /// without a version. A photo no picture can be made of is not one: it
    /// is tried again at each run.
    #[serde(skip_serializing_if = "Option::is_none")]
    looked_at: Option<u64>,
    total: u64,
}

#[derive(Serialize)]
struct Detected {
    library: String,
    version: String,
    /// Photos looked at in this run.
    looked_at: u64,
    /// Faces found on them.
    faces: u64,
    /// Photos no picture could be made of (a missing original, a file that does not decode).
    unreadable: u64,
    /// Photos the helper failed on twice; they are tried again next time.
    failed: u64,
    done: u64,
    total: u64,
}

/// The library's model, or why it has none this build knows.
fn model_of(recorded: Option<&str>) -> Result<FaceModel, Failure> {
    let name = recorded.unwrap_or(FaceModel::SFace.name());
    FaceModel::ALL
        .into_iter()
        .find(|m| m.name() == name)
        .ok_or_else(|| Failure::Usage(format!("the library's face model {name:?} is not one this fotela knows")))
}

/// The helper beside this program with the models there and the downloaded ones, checked (about a
/// second).
fn engine(downloaded: &fotela_core::FaceModelsFolder) -> Result<FaceEngine, String> {
    this_helper()
        .ok_or_else(|| "there is no folder to look for fotela-faces in".to_owned())?
        .with_more_models(downloaded.for_helper())
        .works()
}

pub fn run(command: FacesCommand, json: bool, data: Option<PathBuf>) -> Result<bool, Failure> {
    let data = data.ok_or_else(|| Failure::Usage("no data directory: pass --data <DIR> or set FOTELA_DATA".into()))?;
    // Not read-only: the index may be missing or behind, and only an open for
    // writing brings it up to date.
    let inst = Instance::open(&data, env()?)?;
    if !json {
        for note in inst.recovery_notes() {
            eprintln!("recovery: {note}");
        }
    }
    let viewer = Viewer::beside(&inst)?;
    let downloaded = inst.face_models_folder();
    match command {
        FacesCommand::Status { library } => {
            let settings = viewer.face_settings(&library)?;
            let name = settings.model.clone().unwrap_or_else(|| FaceModel::SFace.name().to_owned());
            let lib = viewer.library_id(&library)?;
            let reader = viewer.reader()?;
            let (version, unavailable) = match model_of(settings.model.as_deref()) {
                Err(Failure::Usage(why) | Failure::Data(why)) => (None, Some(why)),
                Ok(model) => match engine(&downloaded) {
                    Err(why) => (None, Some(why)),
                    Ok(engine) => match engine.version(model) {
                        Some(v) => (Some(v.to_owned()), None),
                        None => (
                            None,
                            Some(format!("{} did not pass its check, or its file is missing", model.name())),
                        ),
                    },
                },
            };
            let (looked_at, total) = match (&version, model_of(settings.model.as_deref())) {
                (Some(v), Ok(model)) => {
                    let mut faces = LibraryFaces::new(lib, model, v);
                    faces.refresh(&viewer, &reader)?;
                    let (done, total) = faces.progress();
                    (Some(done), total)
                }
                _ => (None, fotela_core::faces::candidates(&reader, &lib)?),
            };
            let status = Status {
                library,
                enabled: settings.enabled,
                model: name,
                version,
                unavailable,
                looked_at,
                total,
            };
            print(json, &status, || {
                let on = if status.enabled { "on" } else { "off" };
                println!("faces are {on} in {}, model {}", status.library, status.model);
                match (&status.version, status.looked_at) {
                    (Some(version), Some(done)) => println!("{done} of {} photos looked at under {version}", status.total),
                    _ => println!(
                        "{} photos; the model cannot be used here: {}",
                        status.total,
                        status.unavailable.as_deref().unwrap_or("")
                    ),
                }
            });
            Ok(true)
        }
        FacesCommand::Detect { library } => {
            let settings = viewer.face_settings(&library)?;
            let model = model_of(settings.model.as_deref())?;
            let engine = engine(&downloaded).map_err(|why| Failure::Usage(format!("faces cannot be found here: {why}")))?;
            let version = engine
                .version(model)
                .ok_or_else(|| {
                    Failure::Usage(format!(
                        "faces cannot be found here: {} did not pass its check, or its file is missing",
                        model.name()
                    ))
                })?
                .to_owned();
            let lib = viewer.library_id(&library)?;
            let reader = viewer.reader()?;
            let mut faces = LibraryFaces::new(lib, model, &version);
            faces.refresh(&viewer, &reader)?;
            let tty = !json && std::io::stderr().is_terminal();
            let (mut looked_at, mut found, mut unreadable, mut failed, mut tries) = (0, 0, 0, 0, 0);
            loop {
                let (done, total) = faces.progress();
                if tty {
                    eprint!("\r{done} of {total} photos   ");
                }
                match faces.look(&viewer, &reader, &engine)? {
                    Looked::Nothing => break,
                    Looked::Stored(n) => {
                        looked_at += 1;
                        found += n as u64;
                        tries = 0;
                    }
                    Looked::Unreadable(_) => {
                        unreadable += 1;
                        tries = 0;
                    }
                    Looked::Gone => tries = 0,
                    Looked::Helper(why) => {
                        if tty {
                            eprintln!();
                        }
                        eprintln!("faces: {why}");
                        tries += 1;
                        if tries >= 2 {
                            faces.skip();
                            failed += 1;
                            tries = 0;
                        }
                    }
                }
            }
            if tty {
                eprintln!();
            }
            let (done, total) = faces.progress();
            let report = Detected {
                library,
                version,
                looked_at,
                faces: found,
                unreadable,
                failed,
                done: done - failed,
                total,
            };
            print(json, &report, || {
                println!(
                    "{} photos looked at, {} faces found; {} of {} photos done under {}",
                    report.looked_at, report.faces, report.done, report.total, report.version
                );
                if report.unreadable > 0 {
                    println!("{} photos could not be read", report.unreadable);
                }
                if report.failed > 0 {
                    println!(
                        "the helper failed on {} photos; they are tried again next time",
                        report.failed
                    );
                }
            });
            Ok(true)
        }
        FacesCommand::Clear { library } => {
            let removed = viewer.clear_faces(&library)?;
            inst.face_matches_clear(&viewer.library_id(&library)?)?;
            print(json, &serde_json::json!({ "library": library, "removed": removed }), || {
                println!("{removed} entries removed; faces are found again")
            });
            Ok(true)
        }
    }
}
