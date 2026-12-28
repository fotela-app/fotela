//! Restoring a library whose originals go to a storage: they are sent there straight from their
//! copies in the backup folder, or come out of restic a batch at a time, so the new server needs
//! no room for them.
//!
//! Another server may have the folder in the storage. It is taken over before anything is sent, as
//! nothing may be sent into a folder that somebody still deletes from. So everything that can fail
//! without that is tried first ([`Chosen::try_out`]).

use super::originals::Desk;
use super::restore::{At, Copying, LOST_COPIES, NotMade, OriginalsPlace, Refused, ToStorage, not_finished};
use super::tool_error;
use crate::config::{OriginalsSettings, checked_originals};
use crate::instance::{no_storage, open_store};
use crate::{Env, Error, OriginalsChoice, Result, failpoint};
use fotela_protocol::{ContentHash, CopyState, LibraryId, Locator, OriginalsList};
use fotela_store::backup::{Busy, Copies, CopySent, Original, Repo, Restoring, Scratch};
use fotela_store::s3::{Access, Cause, Client, Fault, Part, Patience, check_that_none_is_replaced};
use fotela_store::{BlobStore, Fence, InFolder, Keys, ORIGINALS_KEY, Owner, Storage, StoreError, Stores};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const SENT_AT_ONCE: usize = 4;
const ASKED_AT_ONCE: usize = 8;
/// So often is asked for what the server that had the folder deletes. It has stopped by then.
const ROUNDS: usize = 3;
/// At most this many files, or about this many bytes, come out of restic at a time.
const BATCH_FILES: usize = 64;
const BATCH_BYTES: u64 = 256 << 20;
const STEP: Duration = Duration::from_millis(50);

/// The originals of a data directory that was restored into a storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InStorage {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub folder: String,
    pub sent: u64,
    pub sent_bytes: u64,
    /// Those that were there before.
    pub there: u64,
    /// Originals there that no photo of the backup has: most are newer than it.
    pub newer: u64,
    /// Another server had the folder, or an earlier restore.
    pub taken_over: bool,
    /// Those that are not there, as the backup has none that is whole.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_sent: Vec<NotSent>,
}

/// An original that did not come out of the backup.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct NotSent {
    /// The library's slug.
    pub library: String,
    pub file: String,
    /// `damaged` or `missing`, in the backup.
    pub wrong: &'static str,
}

/// Whose the folder in the storage is, as far as a restore may use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whose {
    Nobodys,
    /// A server has it, or a restore that stopped early. How many libraries are there, and how many
    /// of them the backup does not have.
    Somebodys {
        libraries: usize,
        unknown: usize,
    },
}

/// The storage that was chosen, and what was found out about it. Nothing there has changed.
pub(super) struct Chosen {
    pub settings: OriginalsSettings,
    /// It is the one the backup's `config.toml` names.
    pub same: bool,
    /// Typed on the page: its key goes into the new data directory.
    pub typed: bool,
    access: Access,
    whose: Whose,
}

impl Chosen {
    /// The key for the new data directory, when it has to keep it itself.
    pub fn to_keep(&self) -> Option<&Access> {
        self.typed.then_some(&self.access)
    }
}

fn refused(at: At, why: String) -> Refused {
    Refused {
        at: Some(at),
        error: Error::Rejected(why),
    }
}

/// A fault of the storage, by what somebody has to change.
fn at_fault(cause: Option<Cause>) -> Option<At> {
    match cause? {
        Cause::NoAnswer => Some(At::Silent),
        Cause::Key => Some(At::Key),
        Cause::NoBucket => Some(At::Bucket),
        Cause::Full | Cause::Clock | Cause::Strange => None,
    }
}

fn faulty(fault: &Fault, error: impl FnOnce(String) -> Error) -> Refused {
    Refused {
        at: at_fault(Cause::of(fault)),
        error: error(fault.to_string()),
    }
}

fn shown(settings: &OriginalsSettings) -> String {
    format!("folder {} in bucket {}", settings.folder, settings.bucket)
}

fn counted(libraries: usize) -> String {
    match libraries {
        1 => "one library".into(),
        n => format!("{n} libraries"),
    }
}

/// Before anything else is asked, by the person or by the storage.
pub(super) fn may_have_a_storage(env: &Env) -> Result<()> {
    match env.storage.originals {
        OriginalsChoice::Refused => Err(Error::Environment(
            "this version of fotela cannot restore into a storage yet".into(),
        )),
        _ => Ok(()),
    }
}

/// What nothing has to be asked for to refuse.
pub(super) fn can_be_asked(access: &Access) -> std::result::Result<(), Refused> {
    let Some((part, why)) = access.wrong() else {
        return Ok(());
    };
    let at = match part {
        Part::Endpoint => At::Address,
        Part::Region => At::Region,
        Part::Bucket => At::Bucket,
        Part::Folder => At::Folder,
        Part::Key => At::Key,
    };
    Err(refused(at, why))
}

/// The settings for what was typed on the page.
fn settle_typed(access: &Access) -> std::result::Result<OriginalsSettings, Refused> {
    can_be_asked(access)?;
    let settings = OriginalsSettings {
        endpoint: access.endpoint.clone(),
        region: access.region.clone(),
        bucket: access.bucket.clone(),
        folder: access.folder.clone(),
        key_file: ORIGINALS_KEY.into(),
        waiting_gb: None,
    };
    Ok(checked_originals(&settings)?)
}

/// Whether the two folders are one, or one is in the other.
pub(super) fn meet(a: &OriginalsPlace, b: &OriginalsPlace) -> bool {
    // The usual port may be written or left out.
    let host = |place: &OriginalsPlace| {
        let address = place.endpoint.trim_end_matches('/').to_ascii_lowercase();
        let usual = if address.starts_with("https://") { ":443" } else { ":80" };
        address.strip_suffix(usual).map(str::to_owned).unwrap_or(address)
    };
    let within = |a: &str, b: &str| format!("{a}/").starts_with(&format!("{b}/"));
    host(a) == host(b) && a.bucket == b.bucket && (within(&a.folder, &b.folder) || within(&b.folder, &a.folder))
}

/// The settings that were asked for. `had`: those in the backup.
fn settle(to: &ToStorage, had: Option<OriginalsSettings>) -> Result<(OriginalsSettings, bool)> {
    let rejected = |why: String| Err(Error::Rejected(why));
    let key_file = match (&to.key_file, &to.place, &had) {
        (Some(file), ..) => std::path::absolute(file).map_err(crate::io_err(file))?,
        (None, Some(_), _) => return rejected("name the file with the storage's key: --key-file".into()),
        (None, None, Some(had)) if had.has_key_inside() => {
            return rejected(
                "the key of the storage was typed on the page of the original and is in no backup: name a file that has it with --key-file".into(),
            );
        }
        (None, None, Some(had)) if had.key_file.is_file() => had.key_file.clone(),
        (None, None, Some(had)) => {
            return rejected(format!(
                "the key of the storage is not in the backup, and {} is not here: name the file that has it with --key-file",
                had.key_file.display()
            ));
        }
        (None, None, None) => PathBuf::new(),
    };
    let settings = match (&to.place, &had) {
        (
            Some(OriginalsPlace {
                endpoint,
                region,
                bucket,
                folder,
            }),
            _,
        ) => OriginalsSettings {
            endpoint: endpoint.clone(),
            region: region.clone(),
            bucket: bucket.clone(),
            folder: folder.clone(),
            key_file,
            waiting_gb: None,
        },
        (None, Some(had)) => OriginalsSettings { key_file, ..had.clone() },
        (None, None) => {
            return rejected(
                "this backup names no storage: say which one with --endpoint, --bucket, --folder and --key-file".into(),
            );
        }
    };
    let place = |s: &OriginalsSettings| {
        (
            s.endpoint.trim_end_matches('/').to_owned(),
            s.bucket.clone(),
            s.folder.clone(),
        )
    };
    let same = had.as_ref().filter(|had| place(had) == place(&settings));
    let waiting_gb = same.and_then(|had| had.waiting_gb);
    let same = same.is_some();
    // As it will be read from `config.toml`: what cannot be is refused now.
    let settings = checked_originals(&OriginalsSettings { waiting_gb, ..settings })?;
    Ok((settings, same))
}

/// `ours`: the libraries of the backup.
fn whose(found: &InFolder, ours: &BTreeSet<LibraryId>, shown: &str) -> std::result::Result<Whose, Refused> {
    let unknown = found.libraries.iter().filter(|id| !ours.contains(id)).count();
    let libraries = found.libraries.len();
    if libraries > 0 && unknown == libraries {
        let why = format!(
            "the {shown} has the originals of {}, and none of it is in this backup: it belongs to another data directory, or the name is mistyped. Nothing is restored there",
            counted(libraries)
        );
        return Err(refused(At::Used, why));
    }
    match &found.strange {
        _ if libraries > 0 || found.has_owner => Ok(Whose::Somebodys { libraries, unknown }),
        Some(name) => Err(refused(
            At::Folder,
            format!(
                "the {shown} has files that are not fotela's ({name}): name an empty folder, or one of this backup's libraries"
            ),
        )),
        None => Ok(Whose::Nobodys),
    }
}

/// Which storage: one that is named with a file for its key, or one that was typed with it.
pub(super) enum Asked<'a> {
    Named(&'a ToStorage),
    Typed(&'a Access),
}

/// Settles which storage it is and looks whose the folder there is. Changes nothing.
pub(super) fn look(
    asked: &Asked<'_>,
    had: Option<OriginalsSettings>,
    ours: &BTreeSet<LibraryId>,
) -> std::result::Result<Chosen, Refused> {
    let (settings, same, access) = match asked {
        Asked::Named(to) => {
            let (settings, same) = settle(to, had)?;
            let key = Access::read_key(&settings.key_file).map_err(|why| Refused {
                at: Some(At::Key),
                error: no_storage(why),
            })?;
            let access = settings.access(key);
            (settings, same, access)
        }
        Asked::Typed(access) => (settle_typed(access)?, false, (*access).clone()),
    };
    let mut chosen = Chosen {
        settings,
        same,
        typed: matches!(asked, Asked::Typed(_)),
        access,
        whose: Whose::Nobodys,
    };
    let client = chosen.client()?;
    // Asked first for itself: why it fails is told apart only here.
    let away = |why| Error::Store(StoreError::Unreachable(why));
    client.list_top().map_err(|fault| faulty(&fault, away))?;
    let found = Storage::new(client).look()?;
    chosen.whose = whose(&found, ours, &shown(&chosen.settings))?;
    Ok(chosen)
}

impl Chosen {
    pub fn whose(&self) -> &Whose {
        &self.whose
    }

    fn client(&self) -> Result<Client> {
        let patience = match self.typed {
            true => Patience::of_a_person(),
            false => Patience::default(),
        };
        Client::new(self.access.clone(), patience).map_err(|why| match self.typed {
            true => Error::Environment(why),
            false => no_storage(why),
        })
    }

    /// The last that is asked of the storage before anything is made: whether the folder may be
    /// taken, and whether the storage replaces files. The files for that are removed again.
    pub fn try_out(&self, take_over: bool) -> std::result::Result<(), Refused> {
        let shown = shown(&self.settings);
        if let Whose::Somebodys { libraries, unknown } = self.whose
            && !take_over
        {
            let what = match (libraries, unknown) {
                (0, _) => "has no originals, but a server that was just set up or a restore that stopped early has it".into(),
                (n, 0) => format!(
                    "has the originals of {} of this backup, and another server may use it",
                    counted(n)
                ),
                (n, more) => format!(
                    "has the originals of {}, {more} of them not in this backup, and another server may use it",
                    counted(n)
                ),
            };
            let why = format!("the {shown} {what}. With --take-over it is used all the same, and that server stops");
            return Err(refused(At::Used, why));
        }
        match check_that_none_is_replaced(&self.client()?) {
            Ok(None) => {
                failpoint::hit("restore.storage_tried");
                Ok(())
            }
            Ok(Some(found)) => Err(Refused {
                at: match found.cause {
                    None | Some(Cause::Strange) => Some(At::Replaces),
                    cause => at_fault(cause),
                },
                error: Error::Environment(format!("the storage cannot keep originals: {} {}", found.what, found.detail)),
            }),
            Err(fault) => Err(faulty(&fault, Error::Environment)),
        }
    }
}

/// What a restore into a storage works with, once the metadata is in the new data directory.
pub(super) struct Work<'a> {
    /// The new data directory.
    pub target: &'a Path,
    pub env: &'a Env,
    pub keys: &'a Keys,
    /// The backup folder's name.
    pub shown: &'a str,
    pub originals: Source<'a>,
    pub how: &'a Copying<'a>,
    /// Told the bytes that are there by now.
    pub progress: &'a (dyn Fn(u64) + Sync),
}

/// Where the originals come from.
#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    /// The copies beside restic's files.
    Copies {
        /// The backup folder.
        from: &'a Path,
        list: &'a OriginalsList,
        /// The claim on the copies, which restic's files need none of.
        busy: &'a Busy,
    },
    /// Restic's snapshot of the data directory, which has them among its other files.
    Restic {
        repo: &'a Repo,
        /// None: the backup has no files, and so no original.
        snapshot: Option<&'a str>,
        /// Where a batch comes out.
        scratch: &'a Path,
    },
}

pub(super) struct Sent {
    pub report: InStorage,
    pub damaged: Vec<String>,
    pub missing: Vec<String>,
}

/// Takes the folder over and has every original of the restored sidecars there.
pub(super) fn send(work: &Work<'_>, chosen: &Chosen) -> std::result::Result<Sent, NotMade> {
    let failed = |e: Error| NotMade {
        silent: e.is_storage_away(),
        sent: false,
        error: not_finished(work.target, work.shown, &e),
    };
    let opened = || -> Result<_> {
        let stores = open_store(work.target, work.target, work.env, Fence::new(), Some(work.keys.clone()))?;
        let all = stores.backup_source()?.originals_beside()?;
        Ok((stores, all))
    };
    let (stores, all) = opened().map_err(failed)?;
    // Two photos may share an original.
    let all: BTreeMap<_, _> = (all.into_iter())
        .map(|one| ((one.library.clone(), one.locator.clone()), one))
        .collect();
    let sender = Sender {
        stores,
        work,
        halt: AtomicBool::new(false),
        lost: Mutex::default(),
        looked: Mutex::new(Instant::now()),
        claimed: AtomicBool::new(false),
        anothers: AtomicBool::new(false),
        done: Mutex::default(),
    };
    let taken_over = chosen.whose != Whose::Nobodys;
    if !taken_over {
        // Makes it this one's, unless somebody was faster since it was looked at.
        sender.still_ours(true).map_err(|why| match why.is_storage_away() {
            // It may have written that before it went silent, and is then no empty folder any more.
            true => NotMade {
                silent: true,
                sent: true,
                error: stopped_half_way(work.target, &shown(&chosen.settings), false, &why),
            },
            false => failed(why),
        })?;
        sender.claimed.store(true, Ordering::SeqCst);
        failpoint::hit("restore.taken_over");
    }
    sender.all(all, chosen, taken_over).map_err(|why| {
        let anothers = sender.anothers.load(Ordering::SeqCst);
        let mine = sender.claimed.load(Ordering::SeqCst) && !anothers;
        let (target, shown) = (work.target.display(), shown(&chosen.settings));
        let stopped = format!("{why}; the restore stopped half way, so {target} is not a data directory");
        let error = if mine {
            stopped_half_way(work.target, &shown, taken_over, &why)
        } else if anothers {
            Error::Environment(format!(
                "{stopped}. Whoever has the {shown} now keeps it, and what was sent stays there. If that was not meant, {AGAIN}, which stops that server"
            ))
        } else {
            Error::Environment(format!(
                "{stopped}. Nothing was sent, but the {shown} may have been taken over already: {AGAIN}, or, should the server that had it have stopped, give the folder back to it with {BACK}"
            ))
        };
        NotMade {
            silent: why.is_storage_away(),
            sent: mine,
            error,
        }
    })
}

const AGAIN: &str = "restore again into an empty folder with the same options and --take-over";
const BACK: &str = "`fotela originals take-over` there";

/// A failure once the folder is this restore's, and no data directory is made.
fn stopped_half_way(target: &Path, shown: &str, taken_over: bool, why: &Error) -> Error {
    let old = match taken_over {
        true => format!(", or give the folder back to the server that had it, which has stopped or is about to, with {BACK}"),
        false => String::new(),
    };
    Error::Environment(format!(
        "{why}; the restore stopped half way, so {} is not a data directory, and the {shown} is that one's now. What was sent stays there: {AGAIN}{old}",
        target.display()
    ))
}

/// The same for what fails after [`send`].
pub(super) fn not_finished_after_sending(target: &Path, sent: &InStorage, why: &Error) -> Error {
    let shown = format!("folder {} in bucket {}", sent.folder, sent.bucket);
    stopped_half_way(target, &shown, sent.taken_over, why)
}

type Key = (LibraryId, Locator);

struct Sender<'a> {
    stores: Stores,
    work: &'a Work<'a>,
    /// Told to stop, or something was lost.
    halt: AtomicBool,
    lost: Mutex<Option<Error>>,
    /// When it was last asked whether the folders are still this restore's.
    looked: Mutex<Instant>,
    /// The folder is this restore's. Before that, the server that has it is the owner, and no
    /// reason to stop.
    claimed: AtomicBool,
    /// It was, and somebody else has it now.
    anothers: AtomicBool,
    /// The bytes that are there.
    done: Mutex<u64>,
}

impl Sender<'_> {
    fn all(&self, all: BTreeMap<Key, Original>, chosen: &Chosen, taken_over: bool) -> Result<Sent> {
        if taken_over {
            self.patiently(|| self.stores.take_over())?;
            self.claimed.store(true, Ordering::SeqCst);
            failpoint::hit("restore.taken_over");
            self.let_the_other_see()?;
            self.still_ours(true)?;
        }

        let mut lengths = BTreeMap::new();
        for library in self.stores.libraries()?.iter().map(|lib| &lib.library_id) {
            if self.stores.has_storage(library) {
                let listed = self.patiently(|| self.stores.lengths(library))?;
                lengths.extend(listed.into_iter().map(|(loc, len)| ((library.clone(), loc), len)));
            }
        }
        let newer = lengths.keys().filter(|key| !all.contains_key(key)).count() as u64;
        let is_there = |key: &Key, one: &Original| lengths.get(key) == Some(&Some(one.size));
        let (there, lacking): (Vec<_>, Vec<_>) = all.iter().partition(|(key, one)| is_there(key, one));
        let (there, lacking): (Vec<&Original>, Vec<&Original>) = (
            there.into_iter().map(|e| e.1).collect(),
            lacking.into_iter().map(|e| e.1).collect(),
        );
        self.count(there.iter().map(|one| one.sealed).sum());

        let mut became = Became::default();
        let mut whole = there.clone();
        whole.extend(self.send(&lacking, &mut became, true)?);
        let mut there = there;
        if taken_over {
            let gone = self.ask_for_each(whole, &mut became)?;
            // The listing named them, and they were not there.
            there.retain(|one| !gone.contains(&(&one.library, &one.locator)));
        }
        failpoint::hit("restore.originals_sent");
        self.still_ours(true)?;

        // The storage may have had it from there: only reading it would tell, as `--full` does.
        let not_sent = self.not_sent(&became)?;
        let mut damaged = became.damaged;
        damaged.extend(self.listed_damaged(&there)?);
        Ok(Sent {
            report: InStorage {
                endpoint: chosen.settings.endpoint.clone(),
                region: chosen.settings.region.clone(),
                bucket: chosen.settings.bucket.clone(),
                folder: chosen.settings.folder.clone(),
                sent: became.sent,
                sent_bytes: became.sent_bytes,
                there: there.len() as u64,
                newer,
                taken_over,
                not_sent,
            },
            damaged: damaged.into_iter().collect(),
            missing: became.missing.into_iter().collect(),
        })
    }

    fn label(&self, one: &Original) -> Result<String> {
        Ok(format!("{} {}", one.library, self.stores.copy_name(&one.locator)?))
    }

    /// The same originals as a person knows them.
    fn not_sent(&self, became: &Became) -> Result<Vec<NotSent>> {
        let libraries = self.stores.libraries()?;
        let mut found: Vec<_> = (became.not_sent.iter())
            .map(|((library, locator), wrong)| NotSent {
                library: (libraries.iter())
                    .find(|lib| lib.library_id == *library)
                    .map_or_else(|| library.to_string(), |lib| lib.slug.to_string()),
                file: locator.to_string(),
                wrong,
            })
            .collect();
        found.sort();
        Ok(found)
    }

    fn listed_damaged(&self, there: &[&Original]) -> Result<Vec<String>> {
        let Source::Copies { list, .. } = self.work.originals else {
            return Ok(Vec::new());
        };
        let damaged: BTreeSet<String> = (list.0.iter())
            .filter(|one| matches!(one.state, CopyState::Damaged(_)))
            .map(|one| format!("{} {}", one.library, one.name))
            .collect();
        let labels = there.iter().map(|one| self.label(one)).collect::<Result<Vec<_>>>()?;
        Ok(labels.into_iter().filter(|label| damaged.contains(label)).collect())
    }

    /// Sends them, and gives those that are in the storage now. `counted`: their bytes are still to
    /// be told as there.
    fn send<'o>(&self, lacking: &[&'o Original], became: &mut Became, counted: bool) -> Result<Vec<&'o Original>> {
        match self.work.originals {
            Source::Copies { from, .. } => {
                let copies = Copies::at(from, self.work.env.tuning.durable);
                self.send_from(&copies, lacking, became, counted)
            }
            Source::Restic { repo, snapshot, scratch } => {
                let (mut whole, mut rest) = (Vec::new(), lacking);
                while !rest.is_empty() {
                    let mut bytes = 0;
                    let fits = rest.iter().take(BATCH_FILES).take_while(|one| {
                        bytes += one.sealed;
                        bytes <= BATCH_BYTES
                    });
                    // One that is larger than that is a batch of its own.
                    let (batch, after) = rest.split_at(fits.count().max(1));
                    rest = after;
                    let room = Scratch::new(scratch)?;
                    if let Some(snapshot) = snapshot {
                        self.bring_out(repo, snapshot, batch, &room)?;
                    }
                    // Nothing here has to outlast a crash.
                    let copies = Copies::at(room.folder(), false);
                    whole.extend(self.send_from(&copies, batch, became, counted)?);
                }
                Ok(whole)
            }
        }
    }

    /// Brings originals out of restic into `room`. One the snapshot lacks is no error.
    fn bring_out(&self, repo: &Repo, snapshot: &str, batch: &[&Original], room: &Scratch) -> Result<()> {
        let names = (batch.iter())
            .map(|one| Ok(Scratch::copy_place(&one.library, &self.stores.copy_name(&one.locator)?)))
            .collect::<Result<Vec<_>>>()?;
        // One worker, so that what stops the sending ends restic too.
        let mut ran = self.at_once(&[()], 1, |()| {
            Ok(Some(repo.restore_with(
                snapshot,
                room.folder(),
                &Restoring {
                    only: Some(&names),
                    progress: &|_| {},
                    stop: &self.halt,
                },
            )))
        })?;
        ran.remove(0).map_err(|e| tool_error(self.work.shown, e))
    }

    fn send_from<'o>(
        &self,
        copies: &Copies,
        lacking: &[&'o Original],
        became: &mut Became,
        counted: bool,
    ) -> Result<Vec<&'o Original>> {
        let sent = self.at_once(lacking, SENT_AT_ONCE, |one| {
            let hash: &ContentHash = &one.hash;
            let sent = self.stores.send_copy(copies, &one.library, &one.locator, hash, &self.halt)?;
            if matches!(sent, Some(CopySent::Sent { .. })) {
                failpoint::hit("restore.original_sent");
                if counted {
                    self.count(one.sealed);
                }
            }
            Ok(sent)
        })?;
        let mut whole = Vec::new();
        for (one, sent) in lacking.iter().zip(sent) {
            let key = || (one.library.clone(), one.locator.clone());
            match sent {
                CopySent::Sent { len } => {
                    became.sent += 1;
                    became.sent_bytes += len;
                    whole.push(*one);
                }
                CopySent::Damaged => {
                    became.damaged.insert(self.label(one)?);
                    became.not_sent.insert(key(), "damaged");
                }
                CopySent::Missing => {
                    became.missing.insert(self.label(one)?);
                    became.not_sent.insert(key(), "missing");
                }
            }
        }
        Ok(whole)
    }

    /// A listing may still name what the server that had the folder has just deleted, so each is
    /// asked for by itself, and sent when it is not there.
    /// Gives those that were not there.
    fn ask_for_each<'o>(
        &self,
        mut whole: Vec<&'o Original>,
        became: &mut Became,
    ) -> Result<BTreeSet<(&'o LibraryId, &'o Locator)>> {
        let mut were_gone = BTreeSet::new();
        for _ in 0..ROUNDS {
            let found = self.at_once(&whole, ASKED_AT_ONCE, |one| {
                let there = match self.stores.stat(&one.library, &one.locator) {
                    Err(e) if e.is_damage() => None,
                    there => there?,
                };
                Ok(Some(there.is_some_and(|there| there.len == one.size)))
            })?;
            let gone: Vec<_> = whole
                .iter()
                .zip(found)
                .filter(|(_, there)| !there)
                .map(|(one, _)| *one)
                .collect();
            if gone.is_empty() {
                return Ok(were_gone);
            }
            were_gone.extend(gone.iter().map(|one| (&one.library, &one.locator)));
            // Counted when they were first there.
            whole = self.send(&gone, became, false)?;
        }
        Err(Error::Environment(
            "originals that were sent are gone from the storage again: something else deletes from the folder".into(),
        ))
    }

    fn count(&self, bytes: u64) {
        // Told in the order it is added up, so that it never goes backwards.
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        *done += bytes;
        (self.work.progress)(*done);
    }

    /// The server that had the folder looks once a minute whose it is.
    fn let_the_other_see(&self) -> Result<()> {
        let wait = Duration::from_millis(self.work.env.tuning.restore_wait_ms);
        (self.work.how.waiting)(wait);
        let until = Instant::now() + wait;
        while Instant::now() < until {
            self.look()?;
            std::thread::sleep(STEP.min(until.saturating_duration_since(Instant::now())));
        }
        Ok(())
    }

    /// Whether to go on. Asks once a minute whether the folders are still this restore's.
    fn look(&self) -> Result<()> {
        if self.work.how.stop.load(Ordering::SeqCst) {
            return Err(Error::Environment("stopped".into()));
        }
        let mut looked = self.looked.lock().unwrap();
        if looked.elapsed() < Duration::from_millis(self.work.env.tuning.restore_look_ms) {
            return Ok(());
        }
        *looked = Instant::now();
        drop(looked);
        if let Source::Copies { busy, .. } = self.work.originals
            && !busy.is_ours()?
        {
            return Err(Error::Environment(LOST_COPIES.into()));
        }
        if !self.claimed.load(Ordering::SeqCst) {
            return Ok(());
        }
        match self.still_ours(false) {
            // Those who send meet that too, and wait.
            Err(Error::Store(StoreError::Unreachable(_))) => Ok(()),
            other => other,
        }
    }

    fn still_ours(&self, patiently: bool) -> Result<()> {
        let owner = match patiently {
            true => self.patiently(|| self.stores.owner())?,
            false => self.stores.owner()?,
        };
        match owner {
            Owner::This => Ok(()),
            Owner::Another => {
                self.anothers.store(true, Ordering::SeqCst);
                Err(Error::Environment(
                    "another server has taken over the folder in the storage".into(),
                ))
            }
        }
    }

    /// Asks again when the storage does not answer.
    fn patiently<T: Send>(&self, ask: impl Fn() -> fotela_store::Result<T> + Sync) -> Result<T> {
        let mut got = self.at_once(&[()], 1, |()| ask().map(Some))?;
        Ok(got.remove(0))
    }

    /// Does `each` of `all`, several at a time, and gives what became of them, in order. `None`: it
    /// was stopped. A storage that does not answer is asked again, a few times with a pause.
    fn at_once<A: Copy + Sync, T: Send>(
        &self,
        all: &[A],
        most: usize,
        each: impl Fn(A) -> fotela_store::Result<Option<T>> + Sync,
    ) -> Result<Vec<T>> {
        let pause = Duration::from_millis(self.work.env.tuning.originals_pause_ms);
        let desk = Desk::new(pause, all.iter().map(|_| None).collect());
        let over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            // Beside those who work: one large original may take longer than the minute.
            let watcher = scope.spawn(|| {
                while !over.load(Ordering::SeqCst) {
                    if let Err(e) = self.look() {
                        self.lost.lock().unwrap().get_or_insert(e);
                        self.halt.store(true, Ordering::SeqCst);
                        return;
                    }
                    std::thread::sleep(STEP);
                }
            });
            let workers: Vec<_> = (0..most.min(all.len()))
                .map(|_| scope.spawn(|| self.worker(all, &each, &desk)))
                .collect();
            let ended: Vec<_> = workers.into_iter().map(|worker| worker.join()).collect();
            // Before a panic goes on: the scope would wait for the watcher for ever.
            over.store(true, Ordering::SeqCst);
            let _ = watcher.join();
            if let Some(panicked) = ended.into_iter().find_map(std::result::Result::err) {
                std::panic::resume_unwind(panicked);
            }
        });
        if let Some(lost) = self.lost.lock().unwrap().take() {
            return Err(lost);
        }
        let got = desk.end()?;
        (got.into_iter().collect::<Option<Vec<T>>>()).ok_or_else(|| Error::Environment("stopped".into()))
    }

    fn worker<A: Copy, T>(
        &self,
        all: &[A],
        each: &(impl Fn(A) -> fotela_store::Result<Option<T>> + Sync),
        desk: &Desk<Option<T>>,
    ) {
        while let Some(n) = desk.next() {
            loop {
                desk.wait(&self.halt);
                if self.halt.load(Ordering::SeqCst) || desk.is_over(true) {
                    return;
                }
                match each(all[n]) {
                    Ok(done) => {
                        desk.worked();
                        desk.lock().got[n] = done;
                        break;
                    }
                    Err(e @ StoreError::Unreachable(_)) => {
                        desk.failed();
                        let mut state = desk.lock();
                        if state.away {
                            state.fatal.get_or_insert(e.into());
                            return;
                        }
                    }
                    Err(e) => {
                        desk.lock().fatal.get_or_insert(e.into());
                        return;
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Became {
    sent: u64,
    sent_bytes: u64,
    damaged: BTreeSet<String>,
    missing: BTreeSet<String>,
    not_sent: BTreeMap<Key, &'static str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_the_same_one_with_the_usual_port_written_or_left_out() {
        let at = |endpoint: &str, folder: &str| OriginalsPlace {
            endpoint: endpoint.into(),
            region: "auto".into(),
            bucket: "photos".into(),
            folder: folder.into(),
        };
        assert!(meet(&at("https://S3.example:443/", "a/b"), &at("https://s3.example", "a")));
        assert!(meet(&at("http://localhost:80", "a"), &at("http://localhost", "a")));
        assert!(!meet(&at("https://s3.example:8443", "a"), &at("https://s3.example", "a")));
        assert!(!meet(&at("https://s3.example", "ab"), &at("https://s3.example", "a")));
    }
}
