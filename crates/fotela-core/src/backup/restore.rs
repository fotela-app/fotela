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
//! Where the originals lie as copies beside restic's files, they are brought into the new data
//! directory after restic's files, under the folder's claim ([`Busy`]), and no storage is asked.
//! Or they go to a storage (`restore_storage.rs`), once the metadata is in place. There they go
//! from restic's files too, which are then brought out without them.
//!
//! The target is a folder this command makes (or an empty one it is given), so
//! it is not yet a data directory and is handled here with plain file calls.

use super::restore_storage::{self, Chosen, InStorage, Source, Whose, Work};
use super::{Claim, Listed, Listing, Progress, Shared, overlaps, tool_error};
use crate::config::{originals_settings_in, with_originals};
use crate::{Error, Instance, Result, VerifyOptions, VerifyReport, failpoint, io_err};
use fotela_protocol::{CopyState, InstanceDoc, InstanceId, LibraryId, Mode, ORIGINALS_LIST, OriginalsList, Slug};
use fotela_store::backup::{
    BackupTool, Busy, Copies, CopyDone, Repo, Restoring, ToolError, complete_restored, keep_storage_key, set_aside,
};
use fotela_store::s3::Access;
use fotela_store::{KEYRING, Keys, StoreError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Where the cut is restored to first, inside the target.
const RESTORING: &str = ".restoring";
const WATCH: &str = "watch.json";
const WATCH_ASIDE: &str = "watch.json.restored";
const CONFIG: &str = "config.toml";
const CONFIG_ASIDE: &str = "config.toml.restored";
const INSTANCE: &str = "instance.json";
pub(super) const LOST_COPIES: &str = "this restore stood still for so long that another program took the folder over";

/// Where the originals of a restored data directory go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginalsTo {
    Disk,
    Storage(ToStorage),
    /// An empty folder in the storage somebody typed, with its key, which the new data directory
    /// keeps.
    Typed(Access),
}

/// A storage for the originals.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToStorage {
    /// None: the one the backup names.
    pub place: Option<OriginalsPlace>,
    /// The file with its key. None: the one the backup names.
    pub key_file: Option<PathBuf>,
    /// The folder is used although a server has it, which then stops.
    pub take_over: bool,
}

/// What about a storage has to be changed for a restore into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// Nothing answers at the address.
    Silent,
    Address,
    Region,
    Bucket,
    /// Somebody's originals are in the folder.
    Used,
    Folder,
    Key,
    /// It replaces files that are there: another storage is needed.
    Replaces,
}

/// A restore that was refused: nothing was made, here or in the storage.
#[derive(Debug)]
pub struct Refused {
    /// None: it is not about the storage, or nothing somebody typed is wrong.
    pub at: Option<At>,
    pub error: Error,
}

impl From<Error> for Refused {
    fn from(error: Error) -> Self {
        Refused { at: None, error }
    }
}

impl From<StoreError> for Refused {
    fn from(error: StoreError) -> Self {
        Error::from(error).into()
    }
}

impl From<Refused> for Error {
    fn from(refused: Refused) -> Self {
        refused.error
    }
}

/// A restore that began and did not end well.
#[derive(Debug)]
pub struct NotMade {
    pub error: Error,
    /// The folder in the storage is this restore's, and what was sent stays there.
    pub sent: bool,
    /// The storage stopped answering.
    pub silent: bool,
}

impl From<Error> for NotMade {
    fn from(error: Error) -> Self {
        NotMade {
            error,
            sent: false,
            silent: false,
        }
    }
}

impl From<StoreError> for NotMade {
    fn from(error: StoreError) -> Self {
        Error::from(error).into()
    }
}

impl From<NotMade> for Error {
    fn from(not_made: NotMade) -> Self {
        not_made.error
    }
}

/// See [`OriginalsSettings`](crate::config::OriginalsSettings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalsPlace {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub folder: String,
}

impl OriginalsPlace {
    pub(super) fn of(access: &Access) -> Self {
        OriginalsPlace {
            endpoint: access.endpoint.clone(),
            region: access.region.clone(),
            bucket: access.bucket.clone(),
            folder: access.folder.clone(),
        }
    }
}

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
    /// The keys of the data directory that is served, for a copy of one that is encrypted: the
    /// copy opens with its passphrase. Without them the passphrase of the day of the backup is
    /// asked for, by [`crate::Env::passphrase`].
    pub keys: Option<Keys>,
    /// What is asked for is the recovery code.
    pub recovery_code: bool,
    /// Hash every original when verifying.
    pub full: bool,
    /// None: nobody said.
    pub originals: Option<OriginalsTo>,
}

/// What a backup has, for asking before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub backup_id: String,
    pub encrypted: bool,
    /// Its originals lie as copies beside restic's files.
    pub copies: bool,
    /// The originals it has and their bytes, whether they are copies or in restic's files; zero
    /// for a plain one without copies.
    pub originals: u64,
    pub bytes: u64,
    /// The original kept its originals in a storage.
    pub had_storage: bool,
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
    /// Whether its search helper (the `[search_helper]` table) was: the copy
    /// uses the one beside it.
    pub search_helper_set_aside: bool,
    /// Whether its photo workers (the `[[workers]]` tables) were: the copy
    /// sends its photos nowhere.
    pub workers_set_aside: bool,
    /// Whether what whoever ran the original had fixed (the `[fixed]` table)
    /// was: an administrator of the copy can change every setting.
    pub fixed_set_aside: bool,
    /// Whether the socket of whoever ran the original (the `[operator]` table)
    /// was: the copy answers on none.
    pub operator_set_aside: bool,
    /// Whether the original's sign-in service (the `[sign_in]` table) was: an
    /// account tied to it signs in to the copy once it has a password.
    pub sign_in_set_aside: bool,
    /// Whether the storage of its originals (the `[originals]` table) was: the
    /// copy keeps them in its own data directory, or in another storage.
    pub originals_set_aside: bool,
    /// The storage they are in now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_storage: Option<InStorage>,
    /// Originals that came back with other bytes than the photo's, each as the library's id and
    /// the copy's name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub originals_damaged: Vec<String>,
    /// Originals the backup has no copy of.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub originals_missing: Vec<String>,
    /// Slugs of the external libraries whose files were restored.
    pub external: Vec<String>,
    /// Slugs of external libraries whose files are in the backup and were not asked for.
    pub external_not_restored: Vec<String>,
    /// Why the copy was not opened and checked; `verify` then says nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_checked: Option<String>,
    pub verify: VerifyReport,
}

/// How a restore is followed and stopped, and what a server asks of one.
pub struct Copying<'a> {
    /// Told the bytes while files come out, then the originals while they are
    /// checked (`files_done` of `files_total`, and no bytes).
    pub progress: &'a (dyn Fn(Progress) + Sync),
    /// Told that it waits so long now, for the server that had the folder in the storage to stop.
    pub waiting: &'a (dyn Fn(Duration) + Sync),
    pub stop: &'a AtomicBool,
}

#[derive(Deserialize)]
struct WatchDocShape {
    #[serde(default)]
    folders: Vec<crate::watch::WatchFolder>,
}

/// The path as the file system will have it, also when its last parts do not exist yet.
pub(super) fn resolved(path: &Path) -> PathBuf {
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
pub(super) fn must_be_empty(path: &Path, what: &str) -> Result<()> {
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
        e => not_finished(target, dir, &e),
    }
}

pub(super) fn not_finished(target: &Path, dir: &str, why: &dyn std::fmt::Display) -> Error {
    Error::Environment(format!(
        "backup folder {dir}: {why}; the restore stopped half way, so {} is not a data directory: remove that folder (and the external folders that were being filled) and try again",
        target.display()
    ))
}

/// The backup that was asked for, or else the newest.
fn choose<'a>(listing: &'a Listing, at: Option<&str>, shown: &str) -> Result<&'a Listed> {
    match at {
        Some(id) => listing.backups.iter().find(|b| b.backup_id == id).ok_or_else(|| {
            Error::Rejected(format!(
                "there is no backup {id} in {shown} that can be restored (it may not exist, or it was never finished and has no cut)"
            ))
        }),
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
                .ok_or_else(|| Error::Rejected(format!("{shown} holds no backup that can be restored")))
        }
    }
}

fn cut_of(chosen: &Listed) -> Result<String> {
    let cut = chosen.parts.iter().find(|p| p.part == "cut");
    cut.map(|p| p.snapshot.clone())
        .ok_or_else(|| Error::Damaged(format!("backup {} has no cut", chosen.backup_id)))
}

/// The list of the copies beside restic's files; none for a backup whose originals are in restic.
fn list_of(repo: &Repo, dir: &str, backup_id: &str, cut: &str, stop: &AtomicBool) -> Result<Option<OriginalsList>> {
    let sizes = repo
        .list_sizes(cut, &[format!("/{ORIGINALS_LIST}")], stop)
        .map_err(|e| tool_error(dir, e))?;
    let Some((_, size)) = sizes.first() else {
        return Ok(None);
    };
    let bytes = repo.read(cut, ORIGINALS_LIST, stop).map_err(|e| tool_error(dir, e))?;
    // One that was cut off would leave originals out without a word.
    if bytes.len() as u64 != *size {
        return Err(Error::Damaged(format!(
            "backup {backup_id}: {ORIGINALS_LIST} came out with another length"
        )));
    }
    Ok(Some(OriginalsList::parse(&bytes)?))
}

/// How many copies a list has, and their bytes.
fn copies_of(list: &OriginalsList) -> (u64, u64) {
    let there = list.0.iter().filter(|one| one.state != CopyState::Absent);
    // The lengths come from a file: no sum of them may panic.
    there.fold((0, 0), |(n, bytes), one| (n + 1, bytes.saturating_add(one.len)))
}

/// The libraries of a backup, by the names of their folders. One without a photo is in no list.
fn libraries_of(repo: &Repo, dir: &str, cut: &str) -> Result<BTreeSet<LibraryId>> {
    let files = repo.list_files(cut, "/meta").map_err(|e| tool_error(dir, e))?;
    let folders = files.iter().filter_map(|name| name.split('/').nth(1));
    Ok(folders.filter_map(|folder| LibraryId::parse(folder).ok()).collect())
}

/// Which storage the originals would go to, and whose the folder there is. Changes nothing.
fn look_at_storage(
    repo: &Repo,
    dir: &str,
    cut: &str,
    asked: &restore_storage::Asked<'_>,
) -> std::result::Result<Chosen, Refused> {
    let config = (repo.list_files(cut, &format!("/{CONFIG}"))).map_err(|e| tool_error(dir, e))?;
    let had = match config.is_empty() {
        true => None,
        false => {
            let bytes = (repo.read(cut, CONFIG, &AtomicBool::new(false))).map_err(|e| tool_error(dir, e))?;
            // One that cannot be read is set aside whole.
            originals_settings_in(&bytes).unwrap_or(None)
        }
    };
    restore_storage::look(asked, had, &libraries_of(repo, dir, cut)?)
}

/// The same for asking a person before the restore. The restore looks again.
pub fn restore_storage_look(env: &crate::Env, options: &RestoreOptions, to: &ToStorage) -> Result<Whose> {
    restore_storage::may_have_a_storage(env)?;
    let tool_dir = env.storage.backup_tool.as_deref();
    let shown = options.from.display().to_string();
    let listing = super::list(tool_dir, &options.from, options.password.as_deref())?;
    let cut = cut_of(choose(&listing, options.at.as_deref(), &shown)?)?;
    let tool = BackupTool::find(tool_dir).ok_or_else(super::no_restic)?;
    let repo = Repo::new(tool, &options.from, options.password.as_deref());
    let asked = restore_storage::Asked::Named(to);
    Ok(look_at_storage(&repo, &shown, &cut, &asked)?.whose().clone())
}

/// What the backup that would be restored has. Writes nothing.
pub fn restore_look(env: &crate::Env, options: &RestoreOptions) -> Result<Asked> {
    let tool_dir = env.storage.backup_tool.as_deref();
    let shown = options.from.display().to_string();
    let listing = super::list(tool_dir, &options.from, options.password.as_deref())?;
    let chosen = choose(&listing, options.at.as_deref(), &shown)?;
    let cut = cut_of(chosen)?;
    let tool = BackupTool::find(tool_dir).ok_or_else(super::no_restic)?;
    let repo = Repo::new(tool, &options.from, options.password.as_deref());
    let stop = AtomicBool::new(false);
    let read = |name| repo.read(&cut, name, &stop).map_err(|e| tool_error(&shown, e));
    let list = list_of(&repo, &shown, &chosen.backup_id, &cut, &stop)?;
    let encrypted = InstanceDoc::parse(&read(INSTANCE)?)?.mode != Mode::Plain;
    // Without a list only the question about a storage counts them, which a plain one never gets.
    let (originals, bytes) = match &list {
        Some(list) => copies_of(list),
        None if encrypted => originals_in(&repo, &shown, chosen, &stop)?,
        None => (0, 0),
    };
    let config = repo
        .list_files(&cut, &format!("/{CONFIG}"))
        .map_err(|e| tool_error(&shown, e))?;
    let had_storage = !config.is_empty() && crate::config::set_aside(&read(CONFIG)?).is_some_and(|set| set.originals);
    Ok(Asked {
        backup_id: chosen.backup_id.clone(),
        encrypted,
        copies: list.is_some(),
        originals,
        bytes,
        had_storage,
    })
}

/// How many originals a backup without a list has among restic's files, and their bytes.
pub(super) fn originals_in(repo: &Repo, dir: &str, chosen: &Listed, stop: &AtomicBool) -> Result<(u64, u64)> {
    let Some(files) = chosen.parts.iter().find(|p| p.part == "files") else {
        return Ok((0, 0));
    };
    let found = repo
        .list_sizes(&files.snapshot, &["/originals".into()], stop)
        .map_err(|e| tool_error(dir, e))?;
    Ok((found.len() as u64, found.iter().map(|(_, size)| size).sum()))
}

/// The originals that came back damaged, and those the backup has no copy of.
#[derive(Default)]
struct Lacking {
    damaged: Vec<String>,
    missing: Vec<String>,
}

/// The claim on the folder's copies, and how often it is looked whether it still holds.
struct Holding<'a> {
    busy: &'a Busy,
    look: Duration,
}

/// Brings the copies of the list to their places in the new data directory. `progress` is told
/// the bytes copied so far.
fn bring_originals(
    copies: &Copies,
    claim: Holding<'_>,
    list: &OriginalsList,
    target: &Path,
    dir: &str,
    stop: &AtomicBool,
    progress: &dyn Fn(u64),
) -> Result<Lacking> {
    let failed = |e: StoreError| not_finished(target, dir, &e);
    let mut lacking = Lacking::default();
    let (mut done, mut looked) = (0, Instant::now());
    for one in &list.0 {
        let label = format!("{} {}", one.library, one.name);
        let (blake3, listed_damaged) = match &one.state {
            CopyState::Whole(blake3) => (blake3, false),
            CopyState::Damaged(blake3) => (blake3, true),
            CopyState::Absent => {
                lacking.missing.push(label);
                continue;
            }
        };
        let mut lost = None;
        let copied = copies.bring_out(&one.library, &one.name, target, blake3, &mut |bytes| {
            done += bytes;
            progress(done);
            if looked.elapsed() >= claim.look {
                looked = Instant::now();
                match claim.busy.is_ours() {
                    Ok(true) => {}
                    Ok(false) => {
                        lost = Some(not_finished(target, dir, &LOST_COPIES));
                    }
                    Err(e) => lost = Some(failed(e)),
                }
            }
            lost.is_none() && !stop.load(Ordering::SeqCst)
        });
        match copied.map_err(failed)? {
            None => return Err(lost.unwrap_or_else(|| tool_error(dir, ToolError::Stopped))),
            Some(CopyDone::Missing) => lacking.missing.push(label),
            Some(CopyDone::Damaged { .. }) => lacking.damaged.push(label),
            Some(CopyDone::Whole { .. }) if listed_damaged => lacking.damaged.push(label),
            Some(CopyDone::Whole { .. }) => {}
        }
    }
    copies.sync().map_err(failed)?;
    Ok(lacking)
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

/// The keys of an encrypted backup, from what the person types; `None` for a plain one. Read
/// before anything is written, so that a wrong passphrase costs nothing.
fn ask_for_keys(
    repo: &Repo,
    dir: &str,
    cut: &str,
    target: &Path,
    recovery_code: bool,
    env: &crate::Env,
    stop: &AtomicBool,
) -> Result<Option<Keys>> {
    let read = |name| repo.read(cut, name, stop).map_err(|e| tool_error(dir, e));
    if InstanceDoc::parse(&read(INSTANCE)?)?.mode == Mode::Plain {
        return match recovery_code {
            true => Err(Error::Rejected(
                "this backup is not encrypted and has no recovery code".into(),
            )),
            false => Ok(None),
        };
    }
    let keyring = read(KEYRING)?;
    let ask = env
        .passphrase
        .as_ref()
        .ok_or_else(|| Error::Environment("this backup is encrypted, and nothing here can ask for its passphrase".into()))?;
    match Keys::restored(target, &keyring, &ask()?, recovery_code) {
        Err(StoreError::WrongPassphrase) if !recovery_code => Err(Error::Environment(
            "that passphrase does not open this backup, which needs the one from the day it was made; the recovery code opens it too, with --recovery-code".into(),
        )),
        keys => Ok(Some(keys?)),
    }
}

/// The name of the library whose files are in the part `part` of an encrypted backup, which is its id.
fn name_in_backup(repo: &Repo, dir: &str, cut: &str, keys: &Keys, part: &Slug, stop: &AtomicBool) -> Result<Slug> {
    let id = LibraryId::parse(&part.as_str().to_ascii_uppercase())
        .map_err(|_| Error::Damaged(format!("the backup names the library {} badly", part.as_str())))?;
    let file = repo
        .read(cut, &format!("meta/{id}/library.json"), stop)
        .map_err(|e| tool_error(dir, e))?;
    Ok(keys.library_doc(&id, &file)?.slug)
}

/// Restore a backup into a new data directory, open it (which builds the
/// index) and verify it. Every refusal comes before anything is created.
pub fn restore(env: crate::Env, options: RestoreOptions) -> Result<RestoreReport> {
    restore_with(
        env,
        options,
        &Copying {
            progress: &|_| {},
            waiting: &|_| {},
            stop: &AtomicBool::new(false),
        },
    )
}

/// As [`restore`], followed and stopped. A copy that was stopped is not a
/// data directory unless it was only being checked.
pub fn restore_with(env: crate::Env, options: RestoreOptions, how: &Copying<'_>) -> Result<RestoreReport> {
    Ok(prepare(env, options, &Claim::default(), how.stop)?.make(how)?)
}

/// A restore of which everything that can be refused has been asked. Nothing is made yet, here or
/// in the storage, and the copies of the backup are held for it.
pub struct Prepared {
    env: crate::Env,
    from: PathBuf,
    /// The backup folder, as it is told.
    shown: String,
    target: PathBuf,
    external_to: Option<PathBuf>,
    full: bool,
    chosen: Listed,
    newest_complete: Option<String>,
    repo: Repo,
    files: Option<String>,
    cut: String,
    /// The files of external libraries: the library's name, and the snapshot.
    external_parts: Vec<(Slug, String)>,
    list: Option<OriginalsList>,
    keys: Option<Keys>,
    storage: Option<Chosen>,
    busy: Option<Shared>,
}

/// Asks everything that can be refused. `claim`: what holds the copies of the backup folder.
pub(super) fn prepare(
    env: crate::Env,
    options: RestoreOptions,
    claim: &Claim,
    stop: &AtomicBool,
) -> std::result::Result<Prepared, Refused> {
    let RestoreOptions {
        from,
        target,
        at,
        external_to,
        password,
        keys,
        recovery_code,
        full,
        originals,
    } = options;
    if let Some(OriginalsTo::Storage(_) | OriginalsTo::Typed(_)) = &originals {
        restore_storage::may_have_a_storage(&env)?;
    }
    let tool_dir = env.storage.backup_tool.clone();
    let cache_root = env.storage.cache_root.clone();
    let shown = from.display().to_string();

    // The folder is opened, with its password, before anything is looked at.
    let listing = super::list(tool_dir.as_deref(), &from, password.as_deref())?;
    let chosen = choose(&listing, at.as_deref(), &shown)?;
    let instance = InstanceId::parse(&chosen.instance)
        .map_err(|_| Error::Damaged(format!("backup {} names no usable data directory", chosen.backup_id)))?;
    let snapshot_of = |wanted: &str| chosen.parts.iter().find(|p| p.part == wanted).map(|p| p.snapshot.clone());
    let files = snapshot_of("files");
    let cut = cut_of(chosen)?;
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
        ))
        .into());
    }
    if let Some(external) = &external_to {
        must_be_empty(external, "--external-to")?;
        let external_path = resolved(external);
        if overlaps(&external_path, &from_path) {
            return Err(Error::Rejected(format!(
                "{}: --external-to and the backup folder must not contain one another",
                external.display()
            ))
            .into());
        }
        if overlaps(&external_path, &target_path) {
            return Err(Error::Rejected(format!(
                "{}: --external-to and the new data directory must not contain one another",
                external.display()
            ))
            .into());
        }
    }
    // The copy has the original's instance id, and so would use its index.
    if let Some(cache) = &cache_root {
        let theirs = cache.join(instance.to_string());
        if theirs.exists() {
            return Err(Error::Environment(format!(
                "{} already exists: a copy of this data directory would use the index of the one that is there. Give the copy another FOTELA_CACHE",
                theirs.display()
            ))
            .into());
        }
    }

    let tool = BackupTool::find(tool_dir.as_deref()).ok_or_else(super::no_restic)?;
    let repo = Repo::new(tool, &from, password.as_deref());
    let list = list_of(&repo, &shown, &chosen.backup_id, &cut, stop)?;
    if list.is_some() && originals.is_none() {
        return Err(Error::Rejected(
            "this backup has its originals beside it: say where they go, --originals disk or --originals storage".into(),
        )
        .into());
    }
    let keys = match keys {
        Some(keys) => Some(keys.for_copy(&target)?),
        None => ask_for_keys(&repo, &shown, &cut, &target, recovery_code, &env, stop)?,
    };
    if let Some(keys) = &keys {
        for (name, _) in &mut external_parts {
            *name = name_in_backup(&repo, &shown, &cut, keys, name, stop)?;
        }
        external_parts.sort();
    }
    let asked = match &originals {
        Some(OriginalsTo::Storage(to)) => Some((restore_storage::Asked::Named(to), to.take_over)),
        Some(OriginalsTo::Typed(access)) => Some((restore_storage::Asked::Typed(access), false)),
        Some(OriginalsTo::Disk) | None => None,
    };
    let storage = match asked {
        Some(_) if keys.is_none() => {
            return Err(Error::Rejected(
                "only an encrypted data directory keeps its originals in a storage, and this backup is not encrypted".into(),
            )
            .into());
        }
        Some((asked, take_over)) => {
            let chosen = look_at_storage(&repo, &shown, &cut, &asked)?;
            chosen.try_out(take_over)?;
            Some(chosen)
        }
        None => None,
    };
    // The last refusal: a prune elsewhere must not remove copies that are being brought out.
    let busy = match &list {
        Some(_) => match claim.take(&from, "restore")? {
            Ok(shared) => Some(shared),
            Err(held) => return Err(super::held(&shown, &held).into()),
        },
        None => None,
    };
    let newest_complete = (listing.backups.iter())
        .find(|b| !chosen.complete && b.complete && b.instance == chosen.instance)
        .map(|b| b.backup_id.clone());
    Ok(Prepared {
        chosen: chosen.clone(),
        newest_complete,
        env,
        from,
        shown,
        target,
        external_to,
        full,
        repo,
        files,
        cut,
        external_parts,
        list,
        keys,
        storage,
        busy,
    })
}

impl Prepared {
    pub fn make(self, how: &Copying<'_>) -> std::result::Result<RestoreReport, NotMade> {
        let Prepared {
            env,
            from,
            shown,
            target,
            external_to,
            full,
            chosen,
            newest_complete,
            repo,
            files,
            cut,
            external_parts,
            list,
            keys,
            storage,
            mut busy,
        } = self;
        let stop = how.stop;
        let durable = env.tuning.durable;
        let cache_root = env.storage.cache_root.clone();
        let bytes_of = |snapshot: &str| {
            (chosen.parts.iter())
                .find(|p| p.snapshot == snapshot)
                .and_then(|p| p.bytes)
                .unwrap_or(0)
        };
        let total: u64 = files.iter().map(|s| bytes_of(s)).sum::<u64>()
            + external_parts
                .iter()
                .filter(|_| external_to.is_some())
                .map(|(_, s)| bytes_of(s))
                .sum::<u64>();
        let total = total.saturating_add(list.as_ref().map_or(0, |list| copies_of(list).1));
        let before = std::cell::Cell::new(0u64);
        // `counted`: how much of the total that snapshot is, with `only` less than all of it.
        let bring = |snapshot: &str, into: &Path, only: Option<&[String]>, counted: u64| {
            let base = before.get();
            let done = repo.restore_with(
                snapshot,
                into,
                &Restoring {
                    only,
                    progress: &|p| {
                        (how.progress)(Progress {
                            bytes_done: base + p.bytes_done,
                            bytes_total: total.max(base + p.bytes_total),
                            ..Progress::default()
                        })
                    },
                    stop,
                },
            );
            before.set(base + counted);
            done
        };
        let half = |e| half_way(&target, &shown, e);

        // Files first: nothing there looks like a data directory. Originals that go to a storage stay
        // in restic until they are sent, and are told as there only then.
        if let Some(files) = &files {
            if list.is_none() && storage.is_some() {
                let meta = repo.list_sizes(files, &["/meta".into()], stop).map_err(half)?;
                let meta_bytes = meta.iter().map(|(_, size)| size).sum();
                bring(files, &target, Some(&["meta".into()]), meta_bytes).map_err(half)?;
            } else {
                bring(files, &target, None, bytes_of(files)).map_err(half)?;
            }
        }
        // The files of external libraries, each into a folder of its own; before the
        // folder can look like a data directory.
        let mut external = Vec::new();
        let mut external_not_restored = Vec::new();
        for (slug, snapshot) in &external_parts {
            match &external_to {
                Some(dir) => {
                    bring(snapshot, &dir.join(slug.as_str()), None, bytes_of(snapshot)).map_err(half)?;
                    external.push(slug.as_str().to_owned());
                }
                None => external_not_restored.push(slug.as_str().to_owned()),
            }
        }

        failpoint::hit("backup.restored_files");

        let mut lacking = Lacking::default();
        let base = before.get();
        let progress = |done: u64| {
            (how.progress)(Progress {
                bytes_done: base + done,
                bytes_total: total.max(base + done),
                ..Progress::default()
            })
        };
        if let (Some(list), None) = (&list, &storage)
            && let Some(busy) = busy.take()
        {
            let copies = Copies::at(&from, durable);
            let claim = Holding {
                busy: busy.busy(),
                look: Duration::from_millis(env.tuning.restore_look_ms),
            };
            lacking = bring_originals(&copies, claim, list, &target, &shown, stop, &progress)?;
            // The originals are in place: a pruning may go on while the copy is checked.
            drop(busy);
            failpoint::hit("backup.originals_restored");
        }

        let restoring = target.join(RESTORING);
        fs::create_dir_all(&restoring).map_err(io_err(&restoring))?;
        repo.restore(&cut, &restoring, stop).map_err(half)?;
        let watched = set_aside(&restoring, keys.as_ref(), WATCH, WATCH_ASIDE)?;
        let folders = watched
            .and_then(|bytes| serde_json::from_slice::<WatchDocShape>(&bytes).ok())
            .map(|doc| doc.folders)
            .unwrap_or_default();
        let config_doc = restoring.join(CONFIG);
        let (mut listening_set_aside, mut search_helper_set_aside) = (false, false);
        let (mut workers_set_aside, mut fixed_set_aside, mut operator_set_aside) = (false, false, false);
        let (mut sign_in_set_aside, mut originals_set_aside) = (false, false);
        if config_doc.is_file() {
            let mut bytes = fs::read(&config_doc).map_err(io_err(&config_doc))?;
            if storage.as_ref().is_some_and(|chosen| chosen.same) {
                // Not set aside: it is written again below.
                bytes = with_originals(&bytes, None)?;
                fs::write(&config_doc, &bytes).map_err(io_err(&config_doc))?;
            }
            if let Some(set) = crate::config::set_aside(&bytes) {
                // Aside first: until `config.toml` is rewritten the setting is in both.
                let config_aside = restoring.join(CONFIG_ASIDE);
                fs::write(&config_aside, set.aside).map_err(io_err(&config_aside))?;
                fs::write(&config_doc, set.kept).map_err(io_err(&config_doc))?;
                (listening_set_aside, search_helper_set_aside) = (set.serve, set.search_helper);
                (workers_set_aside, fixed_set_aside, operator_set_aside) = (set.workers, set.fixed, set.operator);
                (sign_in_set_aside, originals_set_aside) = (set.sign_in, set.originals);
            }
        }
        if let Some(chosen) = &storage {
            let bytes = match config_doc.is_file() {
                true => fs::read(&config_doc).map_err(io_err(&config_doc))?,
                false => Vec::new(),
            };
            let bytes = with_originals(&bytes, Some(&chosen.settings))?;
            fs::write(&config_doc, bytes).map_err(io_err(&config_doc))?;
        }
        failpoint::hit("backup.restored_cut");

        // `instance.json` last: it is what makes the folder a data directory.
        move_into(&restoring, &target, &[INSTANCE, ORIGINALS_LIST])?;
        if let Some(keys) = &keys {
            keys.save()?;
            if let Some(access) = storage.as_ref().and_then(Chosen::to_keep) {
                keep_storage_key(&target, keys, access)?;
            }
        }
        let mut in_storage = None;
        if let (Some(chosen), Some(keys)) = (&storage, &keys) {
            // Given back once all is sent.
            let claim = busy.take();
            let originals = match (&list, &claim) {
                (Some(list), Some(shared)) => Source::Copies {
                    from: &from,
                    list,
                    busy: shared.busy(),
                },
                _ => Source::Restic {
                    repo: &repo,
                    snapshot: files.as_deref(),
                    scratch: &restoring,
                },
            };
            let sent = restore_storage::send(
                &Work {
                    target: &target,
                    env: &env,
                    keys,
                    shown: &shown,
                    originals,
                    how,
                    progress: &progress,
                },
                chosen,
            )?;
            lacking = Lacking {
                damaged: sent.damaged,
                missing: sent.missing,
            };
            in_storage = Some(sent.report);
        }
        let finish = || -> Result<()> {
            // Of the backup, and no document of a data directory.
            let listed = restoring.join(ORIGINALS_LIST);
            if listed.is_file() {
                fs::remove_file(&listed).map_err(io_err(&listed))?;
            }
            complete_restored(&target, keys.as_ref())?;
            // What makes it a data directory, so all that one needs is there by now.
            let instance_doc = restoring.join(INSTANCE);
            if instance_doc.is_file() {
                let bytes = fs::read(&instance_doc).map_err(io_err(&instance_doc))?;
                let mut doc = InstanceDoc::parse(&bytes)?;
                if std::mem::replace(&mut doc.originals_elsewhere, storage.is_some()) != storage.is_some() {
                    fs::write(&instance_doc, doc.to_bytes()).map_err(io_err(&instance_doc))?;
                }
                fs::rename(&instance_doc, target.join(INSTANCE)).map_err(io_err(&instance_doc))?;
            }
            Ok(())
        };
        // The folder in the storage stays this one's, whatever fails now.
        let sent = in_storage.is_some();
        let failed = |error: Error| NotMade {
            silent: error.is_storage_away(),
            sent,
            error,
        };
        finish().map_err(|e| match &in_storage {
            Some(sent) => failed(restore_storage::not_finished_after_sending(&target, sent, &e)),
            None => failed(e),
        })?;
        failpoint::hit("restore.instance_written");
        fs::remove_dir(&restoring).map_err(|e| failed(io_err(&restoring)(e)))?;

        // Opening builds the index; `FOTELA_CACHE` applies.
        let kind = fotela_store::fs_kind(&target).map_err(|e| failed(io_err(&target)(e)))?;
        let (inst, not_checked) = if cache_root.is_none() && !kind.is_local() {
            // Its index may not live there, so it cannot be opened from here.
            let why = format!("{} is not on a local disk", target.display());
            (None, Some(why))
        } else {
            (Some(Instance::open_restored(&target, env, keys).map_err(failed)?), None)
        };
        let verify = match &inst {
            Some(inst) => check(inst, full, how).map_err(failed)?,
            None => VerifyReport::default(),
        };
        let watched = folders
            .into_iter()
            .map(|f| Watched {
                library: (inst.iter())
                    .flat_map(|inst| inst.libraries())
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
            newest_complete,
            watched,
            listening_set_aside,
            search_helper_set_aside,
            workers_set_aside,
            fixed_set_aside,
            operator_set_aside,
            sign_in_set_aside,
            originals_set_aside,
            in_storage,
            originals_damaged: lacking.damaged,
            originals_missing: lacking.missing,
            external,
            external_not_restored,
            not_checked,
            verify,
        })
    }
}

fn check(inst: &Instance, full: bool, how: &Copying<'_>) -> Result<VerifyReport> {
    let mut run = inst.verify_begin(None, VerifyOptions { full })?;
    while run.step(inst)? {}
    loop {
        if how.stop.load(Ordering::SeqCst) {
            return Err(Error::Environment(
                "stopped while the copy was being checked; the copy itself is whole".into(),
            ));
        }
        let more = run.read();
        let (files_done, files_total) = run.progress();
        (how.progress)(Progress {
            files_done,
            files_total,
            ..Progress::default()
        });
        if !more {
            break;
        }
    }
    run.finish(inst)
}
