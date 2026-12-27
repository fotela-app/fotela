//! A backup of the data directory into a restic repository in a folder
//! (design: OpenSpec `backup-local-directory`). Brief 05.
//!
//! Setting one up and its cut are quick and run where nothing else writes (the
//! command line, or the writer thread); the slow part, [`Begun::run`], touches
//! neither the index nor the [`Instance`] and runs anywhere.
//!
//! `backup.json` names the folder and holds the password, so on Unix the store
//! writes it readable by its owner only.

mod keep;
mod lists;
mod originals;
mod push;
mod put_back;
mod restore;
mod restore_storage;

use crate::{Error, Instance, OriginalsChoice, Result, Tuning, io_err};
use fotela_protocol::backup::{BACKUP_DOC, BACKUP_VERSION, BackupTags, Part};
use fotela_protocol::{BackupDoc, InstanceId, LibraryDoc, Mode, Slug};
pub use fotela_store::backup::Progress;
use fotela_store::backup::{BackupTool, Busy, Copies, Held, Repo, Snapshot, Taken, ToolError};
use fotela_store::s3::Access;
use fotela_store::{DocScope, Keys};
pub use keep::{Backup, Figures, Kept, Listed, ListedPart, Listing, Plan, Pruned, Reason, Verified, list, plan, prune, verify};
pub use originals::{Ahead, Copied, ToFetch};
pub use push::{Begun, Problem, Report, Step};
pub use put_back::{Look, Lost, PutBack, look};
pub use restore::{
    Asked, At, Copying, NotMade, OriginalsPlace, OriginalsTo, Prepared, Refused, RestoreOptions, RestoreReport, ToStorage,
    Watched, restore, restore_look, restore_storage_look, restore_with,
};
pub use restore_storage::{InStorage, NotSent, Whose};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

/// What a person is told about the backup that is set up. Never the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub dir: String,
    pub password: bool,
    pub external: bool,
}

enum Near {
    Own(&'static str),
    External(String),
    Watched(String),
}

/// What a backup folder must keep clear of.
pub struct FolderRules {
    clear: Vec<(Near, PathBuf)>,
}

impl FolderRules {
    /// The folder as it can be used, or why not: it is a folder, and neither
    /// is, contains nor lies inside the data directory, the cache, the folder
    /// of an external library or a watched folder; it is empty, or holds a
    /// repository. It is never created. What a repository holds is looked at by
    /// [`prepare`].
    pub fn check(&self, dir: &Path) -> Result<PathBuf> {
        let (canonical, _) = canonical_folder(dir)?;
        let shown = dir.display();
        for (near, path) in &self.clear {
            if overlaps(&canonical, &canonical_or(path)) {
                return Err(Error::Rejected(match near {
                    Near::Own(what) => format!("{shown}: the backup folder and {what} must not contain one another"),
                    Near::External(slug) => format!("{shown} overlaps the folder of the external library {slug}"),
                    Near::Watched(dir) => format!("{shown} overlaps the watched folder {dir}"),
                }));
            }
        }
        let names = visible(&canonical).map_err(rejected)?;
        if !names.is_empty() && !(names.iter().any(|n| n == "config") && names.iter().any(|n| n == "keys")) {
            return Err(Error::Rejected(format!(
                "{shown} is not empty and is not a backup repository"
            )));
        }
        Ok(canonical)
    }

    /// Where a copy of a backup may be made from a running server: a folder
    /// that is empty or not there yet, in one that is, and that neither is,
    /// contains nor lies inside what the server reads or writes. A copy below
    /// a watched folder would be imported, and one in an external library's
    /// folder would write there. Nothing is created.
    pub fn check_copy(&self, dir: &Path) -> Result<PathBuf> {
        let shown = dir.display();
        if !dir.is_absolute() {
            return Err(Error::Rejected(format!("{shown} is not an absolute path")));
        }
        // A folder that is missing higher up is a disk that is not there, or a slip.
        if !dir.is_dir() && !dir.parent().is_some_and(Path::is_dir) {
            return Err(Error::Rejected(format!("{shown}: the folder it would be in is not there")));
        }
        if !dir.exists() && dir.symlink_metadata().is_ok() {
            return Err(Error::Rejected(format!("{shown} is a link to something that is not there")));
        }
        restore::must_be_empty(dir, "the folder for the copy")?;
        let path = restore::resolved(dir);
        for (near, other) in &self.clear {
            if overlaps(&path, &canonical_or(other)) {
                return Err(Error::Rejected(match near {
                    Near::Own(what) => format!("{shown}: the copy and {what} must not contain one another"),
                    Near::External(slug) => format!("{shown} overlaps the folder of the external library {slug}"),
                    Near::Watched(dir) => format!("{shown} overlaps the watched folder {dir}"),
                }));
            }
        }
        Ok(path)
    }

    /// Where the operator's socket may be made: in a folder that is there and
    /// is not inside what the server reads or writes. A folder that holds the
    /// data directory as well is fine. Nothing is created.
    pub fn check_socket(&self, socket: &Path) -> Result<()> {
        let shown = socket.display();
        let folder = socket.parent().unwrap_or(Path::new("/"));
        let folder = match std::fs::canonicalize(folder) {
            Ok(folder) if folder.is_dir() => folder,
            _ => return Err(Error::Rejected(format!("{shown}: the folder it would be in is not there"))),
        };
        for (near, path) in &self.clear {
            if folder.starts_with(canonical_or(path)) {
                return Err(Error::Rejected(match near {
                    Near::Own(what) => format!("{shown} is inside {what}"),
                    Near::External(slug) => format!("{shown} is inside the folder of the external library {slug}"),
                    Near::Watched(dir) => format!("{shown} is inside the watched folder {dir}"),
                }));
            }
        }
        Ok(())
    }
}

/// What `backup.json` holds, for [`prepare_known`] alone: it has no way to be
/// shown, so the password in it cannot leave by accident.
pub struct Recorded {
    dir: String,
    repo_id: String,
    password: Option<String>,
}

/// What a backup is to be, for [`prepare_known`].
#[derive(Clone, Copy, Default)]
pub struct Setup<'a> {
    pub password: Option<&'a str>,
    /// The files of external libraries too.
    pub external: bool,
    /// Of an encrypted data directory.
    pub encrypted: bool,
}

/// The newest backup that has its cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Newest {
    pub backup_id: String,
    pub time: String,
    pub complete: bool,
}

impl Newest {
    fn of(cut: &Snapshot, tags: &BackupTags) -> Newest {
        Newest {
            backup_id: tags.backup.clone(),
            time: utc(&cut.time),
            complete: tags.complete == Some(true),
        }
    }
}

/// `fotela backup status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupStatus {
    pub dir: String,
    pub password: bool,
    pub external: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<Newest>,
    /// The newest backup was complete, and copies of originals that it needs are gone since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lacks_copies: bool,
    /// Why the folder could not be read, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

const NO_RESTIC: &str = "this build came without restic, so no backup can be made";
/// Not part of a repository, and not a reason to call a folder non-empty.
const IGNORED: [&str; 2] = [".DS_Store", "lost+found"];

pub(crate) fn no_restic() -> Error {
    Error::Environment(NO_RESTIC.into())
}

/// What restic's trouble is called, naming the folder and never the password.
pub(crate) fn tool_error(dir: &str, e: ToolError) -> Error {
    match e {
        ToolError::Stopped => Error::Environment("the backup was stopped".into()),
        e => Error::Environment(format!("backup folder {dir}: {e}")),
    }
}

fn rejected(e: impl std::fmt::Display) -> Error {
    Error::Rejected(e.to_string())
}

/// What the snapshots of an external library's files are called: its name, or its id where the
/// name is encrypted, since the tags of a snapshot are not.
fn part_of(lib: &LibraryDoc, mode: Mode) -> Slug {
    match mode {
        Mode::Plain => lib.slug.clone(),
        Mode::Encrypted => Slug::parse(&lib.library_id.as_str().to_ascii_lowercase()).expect("an id is short enough"),
    }
}

/// Whether the part called `part` in a backup is of `lib`.
pub fn is_part_of(part: &str, lib: &LibraryDoc) -> bool {
    [Mode::Plain, Mode::Encrypted]
        .iter()
        .any(|mode| part_of(lib, *mode).as_str() == part)
}

/// The photos of external libraries are not encrypted, and all else in the backup of an encrypted
/// data directory is: they go into it only under a password.
fn covered(external: bool, password: Option<&str>) -> Result<()> {
    if external && password.is_none() {
        return Err(Error::Rejected(
            "the photos of external libraries are not encrypted: they can go into this backup only when it has a password, which is set with a new backup folder"
                .into(),
        ));
    }
    Ok(())
}

/// Whether one path equals, contains or lies inside the other.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What is in the folder besides what is ignored.
fn visible(dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io_err(dir))? {
        let name = entry.map_err(io_err(dir))?.file_name().to_string_lossy().into_owned();
        if !IGNORED.contains(&name.as_str()) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn canonical_folder(dir: &Path) -> Result<(PathBuf, String)> {
    let shown = dir.display();
    let canonical = match std::fs::canonicalize(dir) {
        Ok(path) if path.is_dir() => path,
        _ => return Err(Error::Rejected(format!("{shown}: not a folder that can be read"))),
    };
    let Some(text) = canonical.to_str().map(str::to_owned) else {
        return Err(Error::Rejected(format!("{shown}: the folder's path is not valid UTF-8")));
    };
    Ok((canonical, text))
}

impl Instance {
    pub(crate) fn backup_doc(&self) -> Result<Option<BackupDoc>> {
        let Some(bytes) = self.meta().get_doc(&DocScope::Instance, BACKUP_DOC)? else {
            return Ok(None);
        };
        BackupDoc::parse(&bytes)
            .map(Some)
            .map_err(|e| Error::Damaged(format!("{BACKUP_DOC} cannot be read: {e}")))
    }

    /// Where this data directory is backed up, if anywhere. Works on a read-only instance.
    pub fn backup(&self) -> Result<Option<View>> {
        Ok(self.backup_doc()?.map(|doc| View {
            dir: doc.dir,
            password: doc.password.is_some(),
            external: doc.external,
        }))
    }

    /// The id of this data directory, which its backups are tagged with.
    pub fn backup_instance(&self) -> InstanceId {
        self.doc.instance_id.clone()
    }

    /// What `backup.json` holds, to be handed to [`prepare_known`].
    pub fn backup_recorded(&self) -> Result<Option<Recorded>> {
        Ok(self.backup_doc()?.map(|doc| Recorded {
            dir: doc.dir,
            repo_id: doc.repo_id,
            password: doc.password,
        }))
    }

    /// The folder as it can be used, or why not: see [`FolderRules::check`].
    pub fn backup_check_folder(&self, dir: &Path) -> Result<PathBuf> {
        self.backup_folder_rules()?.check(dir)
    }

    /// What a backup folder must keep clear of, to be checked elsewhere: looking
    /// at a folder on a share that hangs must not hold the writer up.
    pub fn backup_folder_rules(&self) -> Result<FolderRules> {
        let mut clear = vec![
            (Near::Own("the data directory"), self.root.clone()),
            (Near::Own("the cache folder"), self.cache_dir.clone()),
        ];
        if let Some(cache) = &self.env.storage.cache_root {
            clear.push((Near::Own("the cache folder"), cache.clone()));
        }
        for lib in self.libraries() {
            if let Some(root) = &lib.external_root {
                clear.push((Near::External(lib.slug.to_string()), PathBuf::from(root)));
            }
        }
        for watched in self.watch_folders().map_err(rejected)? {
            clear.push((Near::Watched(watched.dir.clone()), PathBuf::from(watched.dir)));
        }
        Ok(FolderRules { clear })
    }

    /// What a copy of a backup, or the operator's socket, must keep clear of: the same, and the
    /// backup folder.
    pub fn copy_folder_rules(&self) -> Result<FolderRules> {
        let mut rules = self.backup_folder_rules()?;
        if let Some(doc) = self.backup_doc().map_err(rejected)? {
            rules.clear.push((Near::Own("the backup folder"), doc.dir.into()));
        }
        Ok(rules)
    }

    /// Write `backup.json`; on Unix only its owner can read it.
    pub fn backup_record(&self, doc: &BackupDoc) -> Result<()> {
        self.writable().map_err(rejected)?;
        if self.keys().is_some() {
            covered(doc.external, doc.password.as_deref())?;
        }
        if doc.v != BACKUP_VERSION {
            return Err(Error::Rejected(format!("{BACKUP_DOC}: version {} is not known", doc.v)));
        }
        if !Path::new(&doc.dir).is_absolute() {
            return Err(Error::Rejected("the backup folder must be given as an absolute path".into()));
        }
        self.meta().put_doc(&DocScope::Instance, BACKUP_DOC, &doc.to_bytes())?;
        Ok(())
    }

    /// Stop backing up; the backup in the folder stays. `false` when none was set up.
    pub fn backup_unset(&self) -> Result<bool> {
        self.writable().map_err(rejected)?;
        if self.meta().get_doc(&DocScope::Instance, BACKUP_DOC)?.is_none() {
            return Ok(false);
        }
        self.meta().delete_doc(&DocScope::Instance, BACKUP_DOC)?;
        Ok(true)
    }

    /// The backup that is set up, if any, for looking at on another thread.
    pub fn backup_target(&self) -> Result<Option<Target>> {
        let own = crate::config::originals_settings_at(&self.root)?;
        Ok(self.backup_doc()?.map(|doc| Target {
            tool_dir: self.env.storage.backup_tool.clone(),
            memory_dir: self.env.storage.memory_dir.clone(),
            instance: self.doc.instance_id.clone(),
            keys: self.keys(),
            originals: self.env.storage.originals,
            own: own.map(|own| OriginalsPlace {
                endpoint: own.endpoint,
                region: own.region,
                bucket: own.bucket,
                folder: own.folder,
            }),
            tuning: self.env.tuning.clone(),
            doc,
            claim: Claim::default(),
        }))
    }

    /// The backup that is set up and the newest backup in it.
    pub fn backup_status(&self) -> Result<Option<BackupStatus>> {
        let Some(doc) = self.backup_doc()? else {
            return Ok(None);
        };
        let mut status = BackupStatus {
            dir: doc.dir.clone(),
            password: doc.password.is_some(),
            external: doc.external,
            newest: None,
            lacks_copies: false,
            problem: None,
        };
        let instance = &self.doc.instance_id;
        let tool_dir = self.env.storage.backup_tool.as_deref();
        let looked = looking(tool_dir, &doc).and_then(|repo| {
            let Some((snapshot, tags)) = newest_cut(&repo, instance, &doc)? else {
                return Ok(());
            };
            let newest = status.newest.insert(Newest::of(&snapshot, &tags));
            if newest.complete {
                status.lacks_copies = !is_whole(&repo, &doc, snapshot, tags)?;
            }
            Ok(())
        });
        if let Err(e) = looked {
            status.problem = Some(e.to_string());
        }
        Ok(Some(status))
    }
}

/// The snapshots of this instance, oldest first, with their tags.
pub(crate) fn own_snapshots(
    repo: &Repo,
    dir: &str,
    instance: &InstanceId,
) -> Result<Vec<(fotela_store::backup::Snapshot, BackupTags)>> {
    let all = repo.snapshots().map_err(|e| tool_error(dir, e))?;
    Ok(all
        .into_iter()
        .filter_map(|s| {
            let tags = BackupTags::parse(&s.tags)?;
            (&tags.instance == instance).then_some((s, tags))
        })
        .collect())
}

/// Why the copies of originals in the folder cannot be worked on now.
fn held(dir: &str, held: &Held) -> Error {
    let what = match held.what.as_str() {
        "" => "another program".to_owned(),
        what => format!("another program ({what})"),
    };
    let since = held.since.map_or(String::new(), |at| {
        format!(" since {}", fotela_protocol::Timestamp::from_unix_seconds(at))
    });
    Error::Rejected(format!(
        "backup folder {dir}: {what} has been working on the originals there{since}; if it was killed, try again ten minutes after that"
    ))
}

/// A time restic wrote, as fotela writes times; as it is when it cannot be read.
fn utc(time: &str) -> String {
    match time.parse::<jiff::Timestamp>() {
        Ok(t) => fotela_protocol::Timestamp::from_unix_seconds(t.as_second()).to_string(),
        Err(_) => time.to_owned(),
    }
}

/// What restic this build came with, for a person; `None` without one.
pub fn included(tool_dir: Option<&Path>) -> Option<String> {
    BackupTool::find(tool_dir).map(|t| t.describe())
}

/// The backup that is set up, for looking at without the instance.
#[derive(Clone)]
pub struct Target {
    tool_dir: Option<PathBuf>,
    memory_dir: Option<PathBuf>,
    instance: InstanceId,
    /// What a copy of an encrypted data directory is opened with: nobody is there to be asked.
    keys: Option<Keys>,
    originals: OriginalsChoice,
    /// The storage this library has its originals in.
    own: Option<OriginalsPlace>,
    tuning: Tuning,
    doc: BackupDoc,
    claim: Claim,
}

/// The claim on the folder's copies ([`Busy`]) that a backup and a putting back or a copy of one
/// server share: neither moves or removes a copy the other reads. It is given back with the later of the two.
/// Whoever does remove some, and every other program, is kept out as ever.
#[derive(Clone, Default)]
struct Claim(Arc<Mutex<Slot>>);

/// The claim as it is held, and by how many.
type Slot = Option<(Arc<Busy>, usize)>;

/// One holder's part of a [`Claim`].
struct Shared {
    claim: Claim,
    /// `None` only while it is dropped.
    busy: Option<Arc<Busy>>,
}

impl Claim {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `Err` inside: who has it.
    fn take(&self, dir: impl AsRef<Path>, what: &str) -> Result<std::result::Result<Shared, Held>> {
        let mut slot = self.slot();
        let shared = |busy: Arc<Busy>| Shared {
            claim: self.clone(),
            busy: Some(busy),
        };
        if let Some((busy, holders)) = slot.as_mut()
            && busy.is_ours()?
        {
            *holders += 1;
            return Ok(Ok(shared(busy.clone())));
        }
        Ok(match Busy::take(dir.as_ref(), what)? {
            Taken::Got(busy) => {
                let busy = Arc::new(busy);
                *slot = Some((busy.clone(), 1));
                Ok(shared(busy))
            }
            Taken::Held(held) => Err(held),
        })
    }
}

impl Shared {
    /// For what works in the copies. It must not outlive this.
    fn busy(&self) -> &Arc<Busy> {
        self.busy.as_ref().expect("there until it is dropped")
    }
}

impl Drop for Shared {
    /// The last one gives the folder back before the claim is free for another to ask: who came in
    /// between would find the file not yet `done`, and be refused.
    fn drop(&mut self) {
        let mut slot = self.claim.slot();
        let Some(mine) = self.busy.take() else { return };
        // Another claim is there when this one was lost and the folder taken anew.
        if let Some((busy, holders)) = slot.as_mut()
            && Arc::ptr_eq(busy, &mine)
        {
            *holders -= 1;
            let last = *holders == 0;
            drop(mine);
            if last {
                *slot = None;
            }
        }
    }
}

impl Target {
    /// The newest backup in the folder. Runs restic, and waits as long as the folder does.
    pub fn newest(&self) -> Result<Option<Newest>> {
        newest(self.tool_dir.as_deref(), &self.instance, &self.doc)
    }

    /// Whether every copy that the newest backup calls whole is there: it counts as complete only
    /// then, whatever it was when it was made. False without a backup.
    pub fn newest_is_whole(&self) -> Result<bool> {
        let repo = self.look_only()?;
        match newest_cut(&repo, &self.instance, &self.doc)? {
            Some((snapshot, tags)) => is_whole(&repo, &self.doc, snapshot, tags),
            None => Ok(false),
        }
    }

    pub fn dir(&self) -> &Path {
        Path::new(&self.doc.dir)
    }

    /// The originals beside restic's files, to be read.
    fn copies(&self) -> Copies {
        Copies::at(self.dir(), false)
    }

    /// The repository that was set up, for reading only.
    fn look_only(&self) -> Result<Repo> {
        looking(self.tool_dir.as_deref(), &self.doc)
    }

    /// This instance's backups that can be restored, newest first.
    pub fn backups(&self) -> Result<Vec<Listed>> {
        let mut found = keep::listing(&self.look_only()?, &self.doc.dir)?.backups;
        found.retain(|b| b.instance == self.instance.as_str());
        for backup in &mut found {
            backup.time = utc(&backup.time);
        }
        Ok(found)
    }

    /// The bytes of the files in the backup folder, also what an interrupted
    /// backup left there.
    pub fn bytes(&self) -> Result<u64> {
        fn below(dir: &Path) -> std::io::Result<u64> {
            let mut sum = 0;
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let meta = match entry.metadata() {
                    Ok(meta) => meta,
                    // A backup that runs, or a prune, took it away.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                sum += if meta.is_dir() { below(&entry.path())? } else { meta.len() };
            }
            Ok(sum)
        }
        below(self.dir()).map_err(io_err(self.dir()))
    }

    /// Whether a copy may keep its originals in a storage.
    pub fn may_copy_into_storage(&self) -> bool {
        self.keys.is_some() && self.originals != OriginalsChoice::Refused
    }

    /// The bytes of the originals in `backup`. Runs restic for one that has them among restic's files.
    pub fn originals_bytes(&self, backup: &Listed) -> Result<u64> {
        match backup.originals_bytes {
            Some(bytes) => Ok(bytes),
            None => Ok(restore::originals_in(&self.look_only()?, &self.doc.dir, backup, &AtomicBool::new(false))?.1),
        }
    }

    /// Asks everything that can be refused of a copy: restoring a backup into a new data directory
    /// beside the one that is being served. The copies are held together with a backup of this
    /// server. Waits for the storage, when there is one.
    pub fn prepare_copy(&self, to: CopyTo<'_>, stop: &AtomicBool) -> std::result::Result<Prepared, Refused> {
        if let Some(access) = &to.storage {
            restore_storage::can_be_asked(access)?;
        }
        if let (Some(access), Some(own)) = (&to.storage, &self.own)
            && restore_storage::meet(&OriginalsPlace::of(access), own)
        {
            return Err(Refused {
                at: Some(At::Used),
                error: Error::Rejected("this library has its own originals in that folder of the storage".into()),
            });
        }
        // The running server's own cache folder is this instance's: the copy
        // keeps its index in itself, whatever FOTELA_CACHE and FOTELA_LOCK say.
        let env = crate::Env {
            storage: crate::StorageOptions {
                backup_tool: self.tool_dir.clone(),
                memory_dir: self.memory_dir.clone(),
                command: Some("backup restore".into()),
                originals: self.originals,
                ..Default::default()
            },
            tuning: self.tuning.clone(),
            ..Default::default()
        };
        // It may be another repository by now: a disk that was swapped.
        self.look_only()?;
        let options = RestoreOptions {
            from: self.dir().to_path_buf(),
            target: to.target.to_path_buf(),
            at: Some(to.at.to_owned()),
            external_to: to.external_to.map(Path::to_path_buf),
            password: self.doc.password.clone(),
            keys: self.keys.clone(),
            recovery_code: false,
            // Reading everything back from a storage would take as long as sending it, and may cost.
            full: to.storage.is_none(),
            originals: Some(to.storage.map_or(OriginalsTo::Disk, OriginalsTo::Typed)),
        };
        restore::prepare(env, options, &self.claim, stop)
    }
}

/// A copy that is asked for.
pub struct CopyTo<'a> {
    /// The backup's id.
    pub at: &'a str,
    pub target: &'a Path,
    /// See [`RestoreOptions::external_to`].
    pub external_to: Option<&'a Path>,
    /// Where its originals go, when not into the new data directory.
    pub storage: Option<Access>,
}

/// The repository `doc` names, for reading only; refused when the folder holds another.
fn looking(tool_dir: Option<&Path>, doc: &BackupDoc) -> Result<Repo> {
    let tool = BackupTool::find(tool_dir).ok_or_else(no_restic)?;
    // A look writes nothing: `serve` looks when it starts, and the folder may
    // be read-only or about to be used by a backup.
    let repo = Repo::new(tool, Path::new(&doc.dir), doc.password.as_deref()).look_only();
    let id = repo.id().map_err(|e| tool_error(&doc.dir, e))?;
    if id != doc.repo_id {
        return Err(Error::Environment(format!(
            "backup folder {}: it holds another repository than the one fotela set up",
            doc.dir
        )));
    }
    Ok(repo)
}

/// The cut of this instance's newest backup, the one with the highest id.
fn newest_cut(repo: &Repo, instance: &InstanceId, doc: &BackupDoc) -> Result<Option<(Snapshot, BackupTags)>> {
    Ok(own_snapshots(repo, &doc.dir, instance)?
        .into_iter()
        .filter(|(_, t)| t.part == Part::Cut)
        .max_by(|a, b| a.1.backup.cmp(&b.1.backup)))
}

/// Whether every copy that the list of this cut calls whole is there.
fn is_whole(repo: &Repo, doc: &BackupDoc, snapshot: Snapshot, tags: BackupTags) -> Result<bool> {
    let dir = Path::new(&doc.dir);
    let mut one = [(
        snapshot,
        Some(BackupTags {
            complete: Some(true),
            ..tags
        }),
    )];
    lists::Lists::read(repo, dir, &one)?.judge(&Copies::at(dir, true), &mut one)?;
    Ok(one[0].1.as_ref().is_some_and(|tags| tags.complete == Some(true)))
}

fn newest(tool_dir: Option<&Path>, instance: &InstanceId, doc: &BackupDoc) -> Result<Option<Newest>> {
    let repo = looking(tool_dir, doc)?;
    Ok(newest_cut(&repo, instance, doc)?.map(|(snapshot, tags)| Newest::of(&snapshot, &tags)))
}

/// Off the writer thread: open the repository in the folder, or make one in an
/// empty folder. A repository without snapshots is taken only when `recorded`
/// (what `backup.json` holds, if anything) names its id. Without a `password`,
/// the recorded one is used for the recorded folder, when a repository is
/// already there; it is never used for another folder.
pub fn prepare_known(
    env_tool: Option<&Path>,
    instance: &InstanceId,
    dir: &Path,
    setup: Setup<'_>,
    recorded: Option<&Recorded>,
) -> Result<BackupDoc> {
    let Setup {
        password,
        external,
        encrypted,
    } = setup;
    let tool = BackupTool::find(env_tool).ok_or_else(no_restic)?;
    let (canonical, text) = canonical_folder(dir)?;
    let empty = visible(&canonical)?.is_empty();
    let kept = recorded
        .filter(|r| !empty && r.dir == text)
        .and_then(|r| r.password.as_deref());
    let password = password.filter(|p| !p.is_empty()).or(kept);
    if encrypted {
        covered(external, password)?;
    }
    let repo = Repo::new(tool, &canonical, password);
    let repo_id = if empty {
        repo.init().map_err(|e| tool_error(&text, e))?
    } else {
        let id = repo.id().map_err(|e| match e {
            // About what was asked for, unlike the other ways restic fails.
            ToolError::WrongPassword if password.is_none() => {
                Error::Rejected("this backup has a password, and none was given".into())
            }
            ToolError::WrongPassword => Error::Rejected("the backup password is wrong".into()),
            e => tool_error(&text, e),
        })?;
        let snapshots = repo.snapshots().map_err(|e| tool_error(&text, e))?;
        for snapshot in &snapshots {
            if !BackupTags::parse(&snapshot.tags).is_some_and(|t| &t.instance == instance) {
                return Err(Error::Rejected(format!(
                    "{text} holds a backup that is not of this data directory, so fotela will not write into it"
                )));
            }
        }
        if snapshots.is_empty() && recorded.is_none_or(|r| r.repo_id != id) {
            return Err(Error::Rejected(format!(
                "{text} holds a backup repository without a backup in it, so fotela cannot tell whose it is; if it is from an interrupted set-up, empty the folder"
            )));
        }
        id
    };
    Ok(BackupDoc {
        v: BACKUP_VERSION,
        dir: text,
        repo_id,
        external,
        password: password.map(str::to_owned),
        extra: Default::default(),
    })
}

/// [`prepare_known`] for a folder nothing is recorded about.
pub fn prepare(
    env_tool: Option<&Path>,
    instance: &InstanceId,
    dir: &Path,
    password: Option<&str>,
    external: bool,
) -> Result<BackupDoc> {
    let setup = Setup {
        password,
        external,
        encrypted: false,
    };
    prepare_known(env_tool, instance, dir, setup, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outsider(dir: &Path) -> bool {
        matches!(Busy::take(dir, "prune").unwrap(), Taken::Got(_))
    }

    #[test]
    fn a_shared_claim_keeps_others_out_until_the_later_of_the_two_gives_it_back() {
        let folder = tempfile::tempdir().unwrap();
        let (dir, claim) = (folder.path(), Claim::default());
        let text = dir.to_str().unwrap();
        for first_goes_first in [true, false] {
            let first = claim.take(text, "put-back").unwrap().ok().unwrap();
            let second = claim.take(text, "backup").unwrap().ok().unwrap();
            let (one, other) = match first_goes_first {
                true => (first, second),
                false => (second, first),
            };
            drop(one);
            assert!(!outsider(dir));
            drop(other);
            assert!(outsider(dir));
        }
    }

    #[test]
    fn a_claim_taken_while_the_other_holder_gives_it_back_is_not_refused() {
        let folder = tempfile::tempdir().unwrap();
        let (text, claim) = (folder.path().to_str().unwrap(), Claim::default());
        std::thread::scope(|scope| {
            for what in ["put-back", "backup"] {
                let claim = &claim;
                scope.spawn(move || {
                    for _ in 0..200 {
                        let taken = claim.take(text, what).unwrap();
                        assert!(taken.is_ok(), "{what} was refused: {}", taken.err().unwrap().what);
                    }
                });
            }
        });
    }
}
