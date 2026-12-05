//! Getting a data directory back from a backup (`fotela backup restore`).
//! Brief 08.
//!
//! Nothing half-restored may be taken for a data directory, so the order is
//! fixed: the files go into the target, the cut into `<target>/.restoring/`,
//! and only then is the cut moved into place by renames, `instance.json` last.
//! Until that file is there no command opens the folder. `watch.json` never
//! gets to the root: a copy that began importing from, and deleting out of,
//! the original's watched folders would do harm; it is set aside as
//! `watch.json.restored` and listed. Nor does the `[serve]` table of
//! `config.toml`: a copy restored on another computer would listen where the
//! original did, perhaps for every device on the network, or not start at
//! all. It is set aside as `config.toml.restored`, and the copy listens on
//! the default until told otherwise (OpenSpec `admin-console`, U4).
//!
//! The target is a folder this command makes (or an empty one it is given), so
//! it is not yet a data directory and is handled here with plain file calls.

use super::{overlaps, tool_error};
use crate::{Error, Instance, Result, VerifyOptions, VerifyReport, failpoint, io_err};
use fotela_protocol::{InstanceId, Slug};
use fotela_store::backup::{BackupTool, Repo, ToolError, complete_restored};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Where the cut is restored to first, inside the target.
const RESTORING: &str = ".restoring";
const WATCH: &str = "watch.json";
const WATCH_ASIDE: &str = "watch.json.restored";
const CONFIG: &str = "config.toml";
const CONFIG_ASIDE: &str = "config.toml.restored";
const INSTANCE: &str = "instance.json";

/// What `restore` is asked for.
pub struct RestoreOptions {
    /// The backup folder.
    pub from: PathBuf,
    /// The new data directory: absent, or an empty folder.
    pub target: PathBuf,
    /// A backup id; the newest backup when absent.
    pub at: Option<String>,
    /// Where the files of external libraries go, each into a folder named for its library.
    pub external_to: Option<PathBuf>,
    pub password: Option<String>,
    /// Hash every original when verifying.
    pub full: bool,
}

/// A watched folder of the original, set aside in the copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Watched {
    pub dir: String,
    /// The library's slug, when the copy has such a library.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    pub delete_after_import: bool,
}

/// `fotela backup restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    pub backup_id: String,
    pub time: String,
    pub complete: bool,
    /// When this one is incomplete: the newest complete backup of the same data directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest_complete: Option<String>,
    /// Watched folders of the original: not active in the copy.
    pub watched: Vec<Watched>,
    /// Whether the original's listening setting (the `[serve]` table of
    /// `config.toml`) was set aside in `config.toml.restored`; the copy
    /// listens on the default.
    pub listening_set_aside: bool,
    /// Slugs of the external libraries whose files were restored.
    pub external: Vec<String>,
    /// Slugs of external libraries whose files are in the backup and were not asked for.
    pub external_not_restored: Vec<String>,
    pub verify: VerifyReport,
}

#[derive(Deserialize)]
struct WatchDocShape {
    #[serde(default)]
    folders: Vec<crate::watch::WatchFolder>,
}

/// The path as the file system will have it, also when its last parts do not exist yet.
fn resolved(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut here = absolute.as_path();
    loop {
        if let Ok(mut found) = fs::canonicalize(here) {
            found.extend(tail.iter().rev());
            return found;
        }
        match (here.parent(), here.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_owned());
                here = parent;
            }
            _ => return absolute,
        }
    }
}

/// A folder that does not exist or is empty (nothing is ignored).
fn must_be_empty(path: &Path, what: &str) -> Result<()> {
    let shown = path.display();
    match fs::metadata(path) {
        Ok(meta) if meta.is_dir() => {
            if fs::read_dir(path).map_err(io_err(path))?.next().is_some() {
                return Err(Error::Rejected(format!(
                    "{shown} is not empty: {what} must be a folder that does not exist yet or is empty. If an earlier restore was interrupted, remove the folder and try again"
                )));
            }
            Ok(())
        }
        Ok(_) => Err(Error::Rejected(format!("{shown} exists and is not a folder"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(path)(e)),
    }
}

/// What to say when restic fails once something was written.
fn half_way(target: &Path, dir: &str, e: ToolError) -> Error {
    match e {
        ToolError::Stopped => tool_error(dir, e),
        e => Error::Environment(format!(
            "backup folder {dir}: {e}; the restore stopped half way, so {} is not a data directory: remove that folder (and the external folders that were being filled) and try again",
            target.display()
        )),
    }
}

/// Everything below `from` into `to` by renames, folders merged. `skip` names
/// entries of the top level that wait for the end.
fn move_into(from: &Path, to: &Path, skip: &[&str]) -> Result<()> {
    fs::create_dir_all(to).map_err(io_err(to))?;
    let mut entries: Vec<_> = fs::read_dir(from)
        .map_err(io_err(from))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(io_err(from))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name.to_str().is_some_and(|n| skip.contains(&n)) {
            continue;
        }
        let (source, dest) = (entry.path(), to.join(&name));
        let kind = entry.file_type().map_err(io_err(&source))?;
        if kind.is_dir() {
            move_into(&source, &dest, &[])?;
            fs::remove_dir(&source).map_err(io_err(&source))?;
        } else {
            if dest.exists() {
                return Err(Error::Environment(format!(
                    "{} is already there while restoring; remove the folder and try again",
                    dest.display()
                )));
            }
            fs::rename(&source, &dest).map_err(io_err(&source))?;
        }
    }
    Ok(())
}

/// Restore a backup into a new data directory, open it (which builds the
/// index) and verify it. Every refusal comes before anything is created.
pub fn restore(env: crate::Env, options: RestoreOptions) -> Result<RestoreReport> {
    let RestoreOptions {
        from,
        target,
        at,
        external_to,
        password,
        full,
    } = options;
    let tool_dir = env.storage.backup_tool.clone();
    let cache_root = env.storage.cache_root.clone();
    let shown = from.display().to_string();

    // The folder is opened, with its password, before anything is looked at.
    let listing = super::list(tool_dir.as_deref(), &from, password.as_deref())?;
    let chosen = match &at {
        Some(id) => listing.backups.iter().find(|b| &b.backup_id == id).ok_or_else(|| {
            Error::Rejected(format!(
                "there is no backup {id} in {shown} that can be restored (it may not exist, or it was never finished and has no cut)"
            ))
        })?,
        None => {
            let instances: BTreeSet<&str> = listing.backups.iter().map(|b| b.instance.as_str()).collect();
            if instances.len() > 1 {
                return Err(Error::Rejected(format!(
                    "{shown} holds backups of more than one data directory: name one with --at <backup id> (see `fotela backup list`)"
                )));
            }
            listing
                .backups
                .first()
                .ok_or_else(|| Error::Rejected(format!("{shown} holds no backup that can be restored")))?
        }
    };
    let instance = InstanceId::parse(&chosen.instance)
        .map_err(|_| Error::Damaged(format!("backup {} names no usable data directory", chosen.backup_id)))?;
    let snapshot_of = |wanted: &str| chosen.parts.iter().find(|p| p.part == wanted).map(|p| p.snapshot.clone());
    let files = snapshot_of("files");
    let Some(cut) = snapshot_of("cut") else {
        return Err(Error::Damaged(format!("backup {} has no cut", chosen.backup_id)));
    };
    let mut external_parts: Vec<(Slug, String)> = Vec::new();
    for part in &chosen.parts {
        if let Some(slug) = part.part.strip_prefix("external:") {
            let slug =
                Slug::parse(slug).map_err(|_| Error::Damaged(format!("backup {} names a library badly", chosen.backup_id)))?;
            external_parts.push((slug, part.snapshot.clone()));
        }
    }

    let target_path = resolved(&target);
    let from_path = resolved(&from);
    must_be_empty(&target, "the new data directory")?;
    if overlaps(&target_path, &from_path) {
        return Err(Error::Rejected(format!(
            "{}: the new data directory and the backup folder must not contain one another",
            target.display()
        )));
    }
    if let Some(external) = &external_to {
        must_be_empty(external, "--external-to")?;
        let external_path = resolved(external);
        if overlaps(&external_path, &from_path) {
            return Err(Error::Rejected(format!(
                "{}: --external-to and the backup folder must not contain one another",
                external.display()
            )));
        }
        if overlaps(&external_path, &target_path) {
            return Err(Error::Rejected(format!(
                "{}: --external-to and the new data directory must not contain one another",
                external.display()
            )));
        }
    }
    // The copy has the original's instance id, and so would use its index.
    if let Some(cache) = &cache_root {
        let theirs = cache.join(instance.to_string());
        if theirs.exists() {
            return Err(Error::Environment(format!(
                "{} already exists: a copy of this data directory would use the index of the one that is there. Give the copy another FOTELA_CACHE",
                theirs.display()
            )));
        }
    }

    let tool = BackupTool::find(tool_dir.as_deref()).ok_or_else(super::no_restic)?;
    let repo = Repo::new(tool, &from, password.as_deref());
    let stop = AtomicBool::new(false);
    let half = |e| half_way(&target, &shown, e);

    // Files first: nothing there looks like a data directory.
    if let Some(files) = &files {
        repo.restore(files, &target, &stop).map_err(half)?;
    }
    // The files of external libraries, each into a folder of its own; before the
    // folder can look like a data directory.
    let mut external = Vec::new();
    let mut external_not_restored = Vec::new();
    for (slug, snapshot) in &external_parts {
        match &external_to {
            Some(dir) => {
                repo.restore(snapshot, &dir.join(slug.as_str()), &stop).map_err(half)?;
                external.push(slug.as_str().to_owned());
            }
            None => external_not_restored.push(slug.as_str().to_owned()),
        }
    }

    failpoint::hit("backup.restored_files");

    let restoring = target.join(RESTORING);
    fs::create_dir_all(&restoring).map_err(io_err(&restoring))?;
    repo.restore(&cut, &restoring, &stop).map_err(half)?;
    let watch_doc = restoring.join(WATCH);
    let watch_aside = restoring.join(WATCH_ASIDE);
    let mut folders = Vec::new();
    if watch_doc.is_file() {
        let bytes = fs::read(&watch_doc).map_err(io_err(&watch_doc))?;
        if let Ok(doc) = serde_json::from_slice::<WatchDocShape>(&bytes) {
            folders = doc.folders;
        }
        fs::rename(&watch_doc, &watch_aside).map_err(io_err(&watch_doc))?;
    }
    let config_doc = restoring.join(CONFIG);
    let mut listening_set_aside = false;
    if config_doc.is_file() {
        let bytes = fs::read(&config_doc).map_err(io_err(&config_doc))?;
        if let Some((kept, aside)) = crate::config::set_serve_aside(&bytes) {
            // Aside first: until `config.toml` is rewritten the setting is in both.
            let config_aside = restoring.join(CONFIG_ASIDE);
            fs::write(&config_aside, aside).map_err(io_err(&config_aside))?;
            fs::write(&config_doc, kept).map_err(io_err(&config_doc))?;
            listening_set_aside = true;
        }
    }
    failpoint::hit("backup.restored_cut");

    // `instance.json` last: it is what makes the folder a data directory.
    move_into(&restoring, &target, &[INSTANCE])?;
    let instance_doc = restoring.join(INSTANCE);
    if instance_doc.is_file() {
        fs::rename(&instance_doc, target.join(INSTANCE)).map_err(io_err(&instance_doc))?;
    }
    fs::remove_dir(&restoring).map_err(io_err(&restoring))?;
    complete_restored(&target)?;

    // Opening builds the index; `FOTELA_CACHE` applies.
    let inst = Instance::open(&target, env)?;
    let verify = inst.verify(None, VerifyOptions { full })?;
    let watched = folders
        .into_iter()
        .map(|f| Watched {
            library: inst
                .libraries()
                .iter()
                .find(|l| l.library_id == f.library_id)
                .map(|l| l.slug.as_str().to_owned()),
            dir: f.dir,
            delete_after_import: f.delete_after_import,
        })
        .collect();
    Ok(RestoreReport {
        backup_id: chosen.backup_id.clone(),
        time: chosen.time.clone(),
        complete: chosen.complete,
        newest_complete: listing
            .backups
            .iter()
            .find(|b| !chosen.complete && b.complete && b.instance == chosen.instance)
            .map(|b| b.backup_id.clone()),
        watched,
        listening_set_aside,
        external,
        external_not_restored,
        verify,
    })
}
