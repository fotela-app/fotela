//! Making one backup: the cut (quick, where nothing else writes) and the push
//! (slow, anywhere). Brief 05.

use super::{Progress, no_restic, own_snapshots, tool_error};
use crate::{Error, Instance, Result, failpoint};
use fotela_protocol::{BackupDoc, BackupTags, ContentHash, InstanceId, LibraryId, Part, Slug};
use fotela_store::backup::{BackupSource, BackupTool, Cut, Repo, Run, ToolError, Wrong};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// A file that should be in the backup and is not, or not as it should be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// The library's slug.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    pub file: String,
    /// `missing`, `damaged` or `unreadable`.
    pub wrong: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub backup_id: String,
    pub complete: bool,
    pub problems: Vec<Problem>,
    pub bytes_added: u64,
    pub seconds: u64,
    /// Slugs of the libraries whose files this backup does not hold.
    pub not_covered: Vec<String>,
    /// Files of external libraries that are missing, changed or unreadable:
    /// the person's doing, they do not make the backup incomplete.
    pub external: Vec<Problem>,
}

/// What a push is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Files,
    External,
    Cut,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Step::Files => "files",
            Step::External => "external",
            Step::Cut => "cut",
        }
    }
}

/// The cut, taken, with what the push needs besides: nothing in it touches the index or the instance.
pub struct Begun {
    cut: Cut,
    source: BackupSource,
    tool_dir: Option<PathBuf>,
    doc: BackupDoc,
    instance: InstanceId,
    backup_id: String,
    /// Purged content by library, and how often each was.
    purged: BTreeMap<LibraryId, Vec<(ContentHash, u32)>>,
    slugs: BTreeMap<LibraryId, String>,
    external: Vec<External>,
    accept_gone: bool,
}

/// An external library whose files may go into the backup.
struct External {
    id: LibraryId,
    slug: Slug,
    /// What its snapshots are called.
    part: Slug,
}

#[allow(dead_code, reason = "never called: that it compiles is the check")]
fn begun_can_go_to_another_thread() {
    fn send<T: Send>() {}
    send::<Begun>();
}

impl Instance {
    /// Take the cut. Quick; call where nothing writes (the command line, or
    /// the writer thread). Every failure is `Error::Rejected`.
    pub fn backup_begin(&self) -> Result<Begun> {
        let rejected = |e: &dyn std::fmt::Display| Error::Rejected(e.to_string());
        self.writable().map_err(|e| rejected(&e))?;
        let doc = self
            .backup_doc()
            .map_err(|e| rejected(&e))?
            .ok_or_else(|| Error::Rejected("no backup is set up; set one up with `fotela backup set <dir>`".into()))?;
        // A cache, never part of a backup, also when it lies in the data directory.
        let cut = self.store.take_cut(&self.cache_dir.join("db")).map_err(|e| rejected(&e))?;
        failpoint::hit("backup.cut_taken");
        let source = self.store.backup_source().map_err(|e| rejected(&e))?;
        let mut purged = BTreeMap::new();
        let mut slugs = BTreeMap::new();
        let mut external = Vec::new();
        for lib in self.libraries() {
            let id = &lib.library_id;
            let of = fotela_index::purges(self.index().conn(), id).map_err(|e| rejected(&e))?;
            let of = of
                .into_iter()
                .filter_map(|(hash, times)| Some((ContentHash::parse(&hash).ok()?, times)));
            purged.insert(id.clone(), of.collect());
            slugs.insert(id.clone(), lib.slug.as_str().to_owned());
            if lib.external_root.is_some() {
                external.push(External {
                    id: id.clone(),
                    slug: lib.slug.clone(),
                    part: super::part_of(lib, self.doc.mode),
                });
            }
        }
        Ok(Begun {
            cut,
            source,
            tool_dir: self.env.storage.backup_tool.clone(),
            doc,
            instance: self.doc.instance_id.clone(),
            backup_id: InstanceId::from_u128(self.env.new_id()).to_string(),
            purged,
            slugs,
            external,
            accept_gone: false,
        })
    }
}

impl Begun {
    /// Leave out the check for sidecars an earlier backup has and this
    /// directory has not, for this one backup.
    pub fn accept_gone(mut self, accept: bool) -> Begun {
        self.accept_gone = accept;
        self
    }

    pub fn backup_id(&self) -> &str {
        &self.backup_id
    }

    /// Push files, then the cut. The backup exists once the cut is in; it is
    /// complete when nothing was wrong with any file.
    pub fn run(self, progress: &(dyn Fn(Step, Progress) + Sync), stop: &AtomicBool) -> Result<Report> {
        let started = Instant::now();
        let Begun {
            cut,
            source,
            tool_dir,
            doc,
            instance,
            backup_id,
            purged,
            slugs,
            external,
            accept_gone,
        } = self;
        let dir = doc.dir.clone();
        let failed = |e: ToolError| tool_error(&dir, e);
        let tool = BackupTool::find(tool_dir.as_deref()).ok_or_else(no_restic)?;
        let repo = Repo::new(tool, Path::new(&doc.dir), doc.password.as_deref());

        let id = repo.id().map_err(failed)?;
        if id != doc.repo_id {
            return Err(Error::Environment(format!(
                "backup folder {dir}: it holds another repository than the one fotela set up; nothing was written"
            )));
        }
        repo.unlock().map_err(failed)?;
        let earlier = own_snapshots(&repo, &dir, &instance)?;
        let newest_of = |part: &Part| earlier.iter().rev().find(|(_, t)| &t.part == part).map(|(s, _)| s.id.clone());
        let tags = |part: Part, complete: Option<bool>| {
            BackupTags {
                instance: instance.clone(),
                backup: backup_id.clone(),
                part,
                complete,
                copies: None,
            }
            .to_tags()
        };

        let set = source.files(&cut)?;
        let files_parent = newest_of(&Part::Files);
        let files_run = Run {
            tags: tags(Part::Files, None),
            parent: files_parent.as_deref(),
            progress: &|p| progress(Step::Files, p),
            stop,
        };
        let pushed = source.push_files(&repo, &set, &files_run).map_err(failed)?;
        failpoint::hit("backup.files_pushed");

        let show = |library: &Option<LibraryId>| library.as_ref().and_then(|id| slugs.get(id).cloned());
        let mut problems: Vec<Problem> = pushed
            .problems
            .iter()
            .map(|p| Problem {
                library: show(&p.library),
                asset_id: p.asset_id.clone(),
                file: p.file.clone(),
                wrong: p.wrong.name().to_owned(),
            })
            .collect();

        // Metadata the last complete backup had: gone because of a purge, or lost.
        let last_complete = newest_complete(&earlier);
        let last_files = last_complete.and_then(|backup| {
            earlier
                .iter()
                .find(|(_, t)| t.backup == backup && t.part == Part::Files)
                .map(|(s, _)| s.id.clone())
        });
        if let (false, Some(snapshot)) = (accept_gone, last_files) {
            for gone in source.gone(&repo, &snapshot, &set, &purged).map_err(failed)? {
                problems.push(Problem {
                    library: show(&gone.library),
                    asset_id: None,
                    file: gone.file,
                    wrong: Wrong::Missing.name().to_owned(),
                });
            }
        }

        // The files of external libraries, one snapshot each, when asked for.
        let mut external_problems = Vec::new();
        let mut external_bytes = 0;
        let mut not_covered = Vec::new();
        for External { id: lib, slug, part } in &external {
            if !doc.external {
                not_covered.push(slug.as_str().to_owned());
                continue;
            }
            let part = Part::External(part.clone());
            let parent = newest_of(&part);
            let run = Run {
                tags: tags(part, None),
                parent: parent.as_deref(),
                progress: &|p| progress(Step::External, p),
                stop,
            };
            match source.push_external(&repo, lib, &set, &run).map_err(failed)? {
                None => not_covered.push(slug.as_str().to_owned()),
                // Not one of its files is there: an empty mount point, most likely.
                Some(done) if done.pushed.is_none() && !done.problems.is_empty() => {
                    not_covered.push(slug.as_str().to_owned());
                }
                Some(done) => {
                    external_bytes += done.pushed.map_or(0, |p| p.bytes_added);
                    external_problems.extend(done.problems.iter().map(|p| Problem {
                        library: Some(slug.as_str().to_owned()),
                        asset_id: p.asset_id.clone(),
                        file: p.file.clone(),
                        wrong: p.wrong.name().to_owned(),
                    }));
                }
            }
            failpoint::hit("backup.external_pushed");
        }

        let complete = problems.is_empty();
        let cut_parent = newest_of(&Part::Cut);
        let cut_run = Run {
            tags: tags(Part::Cut, Some(complete)),
            parent: cut_parent.as_deref(),
            progress: &|p| progress(Step::Cut, p),
            stop,
        };
        let cut_pushed = source.push_cut(&repo, &cut, &cut_run).map_err(failed)?;
        failpoint::hit("backup.cut_pushed");

        Ok(Report {
            backup_id,
            complete,
            problems,
            bytes_added: pushed.pushed.map_or(0, |p| p.bytes_added) + external_bytes + cut_pushed.bytes_added,
            seconds: started.elapsed().as_secs(),
            not_covered,
            external: external_problems,
        })
    }
}

/// The newest complete backup (the highest id).
fn newest_complete(snapshots: &[(fotela_store::backup::Snapshot, BackupTags)]) -> Option<String> {
    snapshots
        .iter()
        .filter(|(_, t)| t.part == Part::Cut && t.complete == Some(true))
        .map(|(_, t)| t.backup.clone())
        .max()
}
