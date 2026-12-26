//! `fotela search status|install|index|query|clear`: search by description
//! while no server runs (the semantic-search change). The model pack is
//! installed into the cache folder (`db/models/`) by the `fotela-search`
//! helper, which checks every file's SHA-256; the vectors are kept under
//! `derived/`, as `serve` keeps them. Nothing here touches the journal.

use crate::{Failure, env, print};
use clap::Subcommand;
use fotela_core::search::{
    Embedded, Filters, HelperInfo, LibraryVectors, PackInfo, Page, SearchEngine, SearchHelper, VectorSpace, search,
};
use fotela_core::{Instance, Viewer};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum SearchCommand {
    /// The model packs the helper knows, which is installed, and how many photos of each library
    /// have their vector.
    Status,
    /// Install a model pack from its files (each is checked against its SHA-256), for a computer
    /// that does not download it.
    Install {
        #[arg(value_name = "FILE", required = true)]
        files: Vec<PathBuf>,
    },
    /// Give every photo of the library its vector, as the server does in the background, and say
    /// how far it came.
    Index {
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Threads for the model; by default half the processors.
        #[arg(long, value_name = "N")]
        threads: Option<usize>,
    },
    /// The photos of the library that best match a description, the best first.
    Query {
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Taken on this day or later (YYYY-MM-DD).
        #[arg(long, value_name = "DATE")]
        from: Option<String>,
        /// Taken on this day or earlier (YYYY-MM-DD).
        #[arg(long, value_name = "DATE")]
        to: Option<String>,
        /// With this person's face.
        #[arg(long, value_name = "PERSON_ID")]
        person: Option<String>,
        /// In this album.
        #[arg(long, value_name = "ALBUM_ID")]
        album: Option<String>,
        /// With this tag.
        #[arg(long)]
        tag: Option<String>,
        /// Favourites only.
        #[arg(long)]
        favorite: bool,
        /// How many photos at most.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        text: String,
    },
    /// Remove the vectors of the library's photos under every model; they are made again.
    Clear {
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
}

#[derive(Serialize)]
struct Status {
    /// Why search cannot be used here, when it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<String>,
    packs: Vec<PackInfo>,
    /// The identity of the pack in use, once it passed its check.
    #[serde(skip_serializing_if = "Option::is_none")]
    identity: Option<String>,
    libraries: Vec<LibraryStatus>,
}

#[derive(Serialize)]
struct LibraryStatus {
    library: String,
    /// Photos with their vector under `identity`; absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    done: Option<u64>,
    total: u64,
}

#[derive(Serialize)]
struct Indexed {
    library: String,
    identity: String,
    /// Photos given their vector in this run.
    embedded: u64,
    /// Photos no picture could be made of (a missing original, a file that does not decode).
    unreadable: u64,
    /// Photos the helper failed on twice; they are tried again next time.
    failed: u64,
    done: u64,
    total: u64,
}

#[derive(Serialize)]
struct Found {
    asset_id: String,
    score: f32,
}

#[derive(Serialize)]
struct Answer {
    library: String,
    found: Vec<Found>,
    /// Photos the filters allow that have no vector yet.
    waiting: u64,
    /// How many of `found`, the first, are likely matches.
    likely: u64,
}

fn helper(inst: &Instance) -> Result<SearchHelper, Failure> {
    crate::search::helper_of(inst)
        .map_err(Failure::Usage)?
        .ok_or_else(|| Failure::Usage("there is no folder to look for fotela-search in".into()))
}

/// Refuses `pack` on a computer with less memory than it needs, by what the helper said of it. Not
/// where photo workers look at the photos: the helper then loads only what reads texts.
fn refuse_too_small(inst: &Instance, hello: &HelperInfo, pack: &PackInfo) -> Result<(), Failure> {
    let Some(minimum) = crate::search::too_little_memory(hello.memory, &pack.id) else {
        return Ok(());
    };
    let workers = inst.worker_settings().map_err(|e| Failure::Usage(e.to_string()))?;
    if hello.shared || !workers.is_empty() {
        return Ok(());
    }
    Err(Failure::Usage(crate::search::too_small(&pack.name, minimum, hello.memory)))
}

/// How many photos of every library have a vector under `identity`.
fn vectors_under(inst: &Instance, viewer: &Viewer, identity: &str, dim: usize) -> Result<u64, Failure> {
    let dim = u16::try_from(dim).map_err(|_| Failure::Usage("the model's vectors are too long".into()))?;
    let space = VectorSpace::new(identity, dim).map_err(|e| Failure::Data(e.to_string()))?;
    let mut count = 0;
    for doc in inst.libraries() {
        count += viewer.vector_count(&doc.library_id, &space)?;
    }
    Ok(count)
}

/// Whether a photo of any library has a vector of `pack`, of a pipeline before it too.
fn begun(inst: &Instance, viewer: &Viewer, pack: &PackInfo) -> Result<bool, Failure> {
    for identity in std::iter::once(&pack.identity).chain(&pack.previous) {
        if vectors_under(inst, viewer, identity, pack.dim)? > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn unusable(why: impl std::fmt::Display) -> Failure {
    Failure::Usage(format!("search cannot be used here: {why}"))
}

/// The pack searches are answered with, as `serve` chooses it, checked (a few seconds).
fn engine(inst: &Instance, viewer: &Viewer, packs: &[PackInfo]) -> Result<SearchEngine, Failure> {
    // Vectors that cannot be read count as none: they are made again.
    let vectors = |identity: &str, dim| vectors_under(inst, viewer, identity, dim).unwrap_or(0);
    let (pack, identity) = crate::search::answers_in(inst, packs, &vectors);
    helper(inst)?.works_as(&pack, identity.as_deref()).map_err(unusable)
}

fn space_of(engine: &SearchEngine) -> Result<VectorSpace, Failure> {
    let dim = u16::try_from(engine.dim()).map_err(|_| Failure::Usage("the model's vectors are too long".into()))?;
    VectorSpace::new(engine.identity(), dim).map_err(|e| Failure::Data(e.to_string()))
}

pub fn run(command: SearchCommand, json: bool, data: Option<PathBuf>) -> Result<bool, Failure> {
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
    match command {
        SearchCommand::Status => {
            let found = helper(&inst).and_then(|h| h.packs().map_err(|f| Failure::Usage(f.message)));
            let (packs, unavailable, engine) = match found {
                Err(Failure::Usage(why) | Failure::Data(why)) => (Vec::new(), Some(why), None),
                Ok(packs) => match engine(&inst, &viewer, &packs) {
                    Ok(engine) => (packs, None, Some(engine)),
                    Err(Failure::Usage(why) | Failure::Data(why)) => (packs, Some(why), None),
                },
            };
            let reader = viewer.reader()?;
            let mut libraries = Vec::new();
            for doc in inst.libraries() {
                let mut vectors = None;
                if let Some(engine) = &engine {
                    vectors = Some(LibraryVectors::open(&viewer, doc.library_id.clone(), &space_of(engine)?)?);
                }
                let (done, total) = match vectors.as_mut() {
                    Some(v) => {
                        v.refresh(&reader)?;
                        let (done, total) = v.progress();
                        (Some(done), total)
                    }
                    None => (None, fotela_core::search::photos(&reader, &doc.library_id)?),
                };
                libraries.push(LibraryStatus {
                    library: doc.slug.as_str().to_owned(),
                    done,
                    total,
                });
            }
            let status = Status {
                unavailable,
                packs,
                identity: engine.as_ref().map(|e| e.identity().to_owned()),
                libraries,
            };
            print(json, &status, || {
                for pack in &status.packs {
                    let state = if pack.installed { "installed" } else { "not installed" };
                    println!(
                        "{} ({}): {state}, {:.1} GB, {}",
                        pack.name,
                        pack.id,
                        pack.size as f64 / 1e9,
                        pack.licence
                    );
                }
                match &status.identity {
                    Some(identity) => println!("search uses {identity}"),
                    None => println!("search cannot be used: {}", status.unavailable.as_deref().unwrap_or("")),
                }
                for l in &status.libraries {
                    match l.done {
                        Some(done) => println!("{}: {done} of {} photos have their vector", l.library, l.total),
                        None => println!("{}: {} photos", l.library, l.total),
                    }
                }
            });
            Ok(true)
        }
        SearchCommand::Install { files } => {
            let helper = helper(&inst)?;
            // Refused before anything is copied. A helper elsewhere says itself where to install.
            if !helper.is_remote()
                && let Ok(hello) = helper.hello()
                && let Some(pack) = hello.packs.iter().find(|p| p.made_of(&files))
            {
                refuse_too_small(&inst, &hello, pack)?;
            }
            let id = helper
                .install(&files)
                .map_err(|why| Failure::Usage(format!("the pack was not installed: {why}")))?;
            print(json, &serde_json::json!({ "installed": id }), || println!("{id} installed"));
            Ok(true)
        }
        SearchCommand::Index { library, threads } => {
            // Before the model is loaded: a pack below its minimum is not begun with.
            let helper = helper(&inst)?;
            let hello = helper.hello().map_err(unusable)?;
            let chosen = crate::search::chosen_in(&inst);
            // The chosen pack's vectors, also while a switch runs. Where it is not installed yet,
            // after an upgrade, those of the one that answers.
            let engine = match hello.packs.iter().find(|p| p.id == chosen && p.installed) {
                Some(pack) => {
                    if !begun(&inst, &viewer, pack)? {
                        refuse_too_small(&inst, &hello, pack)?;
                    }
                    helper.works(&chosen).map_err(unusable)?
                }
                None => engine(&inst, &viewer, &hello.packs)?,
            };
            if engine.texts_only() {
                return Err(Failure::Usage(
                    "the search helper is shared and takes no photos: photos are given their vectors by a worker".into(),
                ));
            }
            let threads =
                threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(1).max(1));
            engine
                .set_threads(threads)
                .map_err(|why| Failure::Usage(format!("search cannot be used here: {why}")))?;
            let lib = viewer.library_id(&library)?;
            let reader = viewer.reader()?;
            let mut vectors = LibraryVectors::open(&viewer, lib, &space_of(&engine)?)?;
            vectors.refresh(&reader)?;
            let tty = !json && std::io::stderr().is_terminal();
            let (mut embedded, mut unreadable, mut failed, mut tries) = (0, 0, 0, 0);
            loop {
                let (done, total) = vectors.progress();
                if tty {
                    eprint!("\r{done} of {total} photos   ");
                }
                match vectors.embed(&viewer, &reader, &engine)? {
                    Embedded::Nothing => break,
                    Embedded::Stored => {
                        embedded += 1;
                        tries = 0;
                    }
                    Embedded::Unreadable(_) => {
                        unreadable += 1;
                        tries = 0;
                    }
                    Embedded::Gone => tries = 0,
                    Embedded::Helper(why) => {
                        if tty {
                            eprintln!();
                        }
                        eprintln!("search: {why}");
                        tries += 1;
                        if tries >= 2 {
                            vectors.skip();
                            failed += 1;
                            tries = 0;
                        }
                    }
                }
            }
            if tty {
                eprintln!();
            }
            let (done, total) = vectors.progress();
            let report = Indexed {
                library,
                identity: engine.identity().to_owned(),
                embedded,
                unreadable,
                failed,
                done,
                total,
            };
            print(json, &report, || {
                println!(
                    "{} photos given their vector; {} of {} photos done under {}",
                    report.embedded, report.done, report.total, report.identity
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
        SearchCommand::Query {
            library,
            from,
            to,
            person,
            album,
            tag,
            favorite,
            limit,
            text,
        } => {
            let packs = helper(&inst)?.packs().map_err(unusable)?;
            let engine = engine(&inst, &viewer, &packs)?;
            let lib = viewer.library_id(&library)?;
            let query = engine
                .text(&text)
                .map_err(|why| Failure::Usage(format!("the description cannot be used: {why}")))?;
            let filters = Filters {
                from,
                to,
                person,
                album,
                tag,
                favorite,
            };
            let reader = viewer.reader()?;
            let limit = limit.clamp(1, 1000);
            let page = Page {
                after: None,
                size: limit,
                limit,
            };
            let ranked = search(&viewer, &reader, &lib, (&space_of(&engine)?, &query), &filters, &page)?;
            let answer = Answer {
                library,
                found: ranked
                    .hits
                    .into_iter()
                    .map(|(asset_id, score)| Found { asset_id, score })
                    .collect(),
                waiting: ranked.waiting,
                likely: ranked.likely,
            };
            print(json, &answer, || {
                for (i, f) in answer.found.iter().enumerate() {
                    if i as u64 == answer.likely {
                        println!("-- less likely matches --");
                    }
                    println!("{:.3}  {}", f.score, f.asset_id);
                }
                if answer.waiting > 0 {
                    println!("{} photos have no vector yet: `fotela search index`", answer.waiting);
                }
            });
            Ok(true)
        }
        SearchCommand::Clear { library } => {
            let removed = viewer.clear_search(&library)?;
            print(json, &serde_json::json!({ "library": library, "removed": removed }), || {
                println!("the vectors of {removed} models removed; they are made again")
            });
            Ok(true)
        }
    }
}
