//! `verify` (design doc §8.1): compare what is on disk with what should be.
//! Strictly read-only.
//!
//! A verify is a [`VerifyRun`] in steps (OpenSpec `admin-console`, D7), so
//! that a server runs it as a job beside its writes: [`Instance::verify_begin`]
//! and one [`VerifyRun::step`] per library run on the writer thread (the
//! sidecars, the journal, the index counts, a plain library's originals by
//! size, the orphans: what must be read in one go to be consistent);
//! [`VerifyRun::read`] looks at the originals that need it apart from the
//! instance (an external library's folder, those in a storage, and every
//! original that is hashed: originals never change once written); [`VerifyRun::finish`], on
//! the writer again, reports what reading found only for an original its
//! sidecar still lists, so that one purged meanwhile is not a finding, and
//! compares the index with a rebuild. `fotela verify` runs the same steps in
//! one thread: there is one verify.

use crate::accounts::ACCOUNTS_SHOWN;
use crate::rebuild::read_sidecar;
use crate::rebuild::{self, PurgeFiles};
use crate::{Error, Instance, Result};
use fotela_index::{self as index, Index};
use fotela_protocol::journal::JOURNAL_VERSION;
use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Locator, Record, SegmentHeader, SidecarFile, SidecarKey};
use fotela_store::{BlobStore, DocScope, StoreError, Stores};
use std::collections::{HashMap, HashSet};
use std::io::Read;

/// Originals looked at in one [`VerifyRun::read`] at most ...
const PART_BLOBS: usize = 64;
/// ... or about this many bytes of them hashed.
const PART_BYTES: u64 = 256 << 20;

#[derive(Debug, Clone, Copy, Default)]
pub struct VerifyOptions {
    /// Hash every blob (instead of a rotating 1% sample) and compare the
    /// index with a fresh rebuild.
    pub full: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Issue {
    pub library: String,
    /// A stable, machine-readable code such as `missing-blob`.
    pub kind: &'static str,
    /// The locator, sidecar key or journal segment concerned.
    pub subject: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct VerifyReport {
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    pub sidecars: u64,
    pub blobs: u64,
    pub blobs_hashed: u64,
    pub journal_records: u64,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }

    /// What was looked at and what was found, in the words `fotela verify` ends with.
    pub fn summary(&self) -> String {
        format!(
            "{} sidecars, {} originals ({} hashed), {} journal records: {} errors, {} warnings",
            self.sidecars,
            self.blobs,
            self.blobs_hashed,
            self.journal_records,
            self.errors.len(),
            self.warnings.len()
        )
    }
}

/// What the journal pass learned.
struct JournalFacts {
    last_seq: u64,
    /// Assets the journal says were purged.
    purged: HashSet<String>,
}

struct Sink<'a> {
    report: &'a mut VerifyReport,
    library: String,
}

impl Sink<'_> {
    fn error(&mut self, kind: &'static str, subject: impl ToString, detail: impl Into<String>) {
        self.report.errors.push(issue(&self.library, kind, subject, detail));
    }
    fn warning(&mut self, kind: &'static str, subject: impl ToString, detail: impl Into<String>) {
        self.report.warnings.push(issue(&self.library, kind, subject, detail));
    }
    /// An original no sidecar lists. `left`: what purges could not remove.
    fn orphan(&mut self, locator: &Locator, left: &HashSet<Locator>) {
        self.error(
            "orphan-original",
            locator,
            if left.contains(locator) {
                "what is left of a purge: the file could not be removed; the next emptying of the trash tries again"
            } else {
                "no sidecar lists this file; re-run the import that was interrupted, or `fotela repair --adopt-orphans`"
            },
        );
    }
}

fn issue(library: &str, kind: &'static str, subject: impl ToString, detail: impl Into<String>) -> Issue {
    Issue {
        library: library.to_owned(),
        kind,
        subject: subject.to_string(),
        detail: detail.into(),
    }
}

/// The originals of one library that [`VerifyRun::read`] looks at.
struct ToRead {
    slug: String,
    id: LibraryId,
    place: Place,
    blobs: Vec<ToLook>,
}

/// Where the originals of a library are, and so what [`VerifyRun::read`] has
/// left to do besides hashing.
enum Place {
    /// In the data directory: their sizes and orphans were looked at on the writer.
    Here,
    /// In an external library's folder: whether it can be reached first, and
    /// then each file's size.
    Folder,
    /// In a storage: their sizes and orphans, from one listing.
    Storage {
        referenced: HashSet<Locator>,
        /// Filled when it is this library's turn.
        listed: HashMap<Locator, Option<u64>>,
    },
}

struct ToLook {
    key: SidecarKey,
    locator: Locator,
    content_hash: ContentHash,
    size: u64,
    /// Read it whole and compare its hash; otherwise only its size.
    hash: bool,
}

/// What reading found: reported by [`VerifyRun::finish`] only if the sidecar
/// still lists the original.
struct Suspect {
    lib: LibraryId,
    key: SidecarKey,
    locator: Locator,
    content_hash: ContentHash,
    issue: Issue,
}

/// A verify under way (module docs).
pub struct VerifyRun {
    options: VerifyOptions,
    /// Only one library was asked for: the index is not compared with a rebuild.
    only: bool,
    /// A different slice of the library is hashed each day, so that a daily
    /// run covers everything in a hundred days.
    today: i64,
    /// Set when the index is merely waiting for the recovery a writer
    /// performs at start; comparing it with a rebuild would be pointless.
    pending: bool,
    /// Still to check on the writer.
    libraries: Vec<LibraryDoc>,
    /// Read off the writer: by library, the next from `(library, original)`.
    reading: Vec<ToRead>,
    at: (usize, usize),
    done: u64,
    total: u64,
    suspects: Vec<Suspect>,
    /// Originals in a storage that no sidecar listed when the steps ran, by library.
    unlisted: Vec<(LibraryId, String, Vec<Locator>)>,
    /// Its own stores, for reading apart from the instance.
    stores: Stores,
    report: VerifyReport,
}

impl Instance {
    /// Verify everything, or only the library `only`: every step of a
    /// [`VerifyRun`], in this thread.
    pub fn verify(&self, only: Option<&str>, options: VerifyOptions) -> Result<VerifyReport> {
        let mut run = self.verify_begin(only, options)?;
        while run.step(self)? {}
        while run.read() {}
        run.finish(self)
    }

    /// Begin a verify of every library, or only of `only`. Reads the account
    /// document, and opens the stores the run reads originals through.
    pub fn verify_begin(&self, only: Option<&str>, options: VerifyOptions) -> Result<VerifyRun> {
        let mut report = VerifyReport::default();
        // The account document belongs to no library: checked whatever `only` is.
        match self.accounts() {
            Ok(_) => {}
            Err(Error::Damaged(why)) => report.errors.push(issue("", "accounts-unreadable", ACCOUNTS_SHOWN, why)),
            Err(e) => return Err(e),
        }
        let libraries: Vec<LibraryDoc> = match only {
            Some(slug) => vec![self.library(slug)?.clone()],
            None => self.libraries.clone(),
        };
        let mut pending = false;
        if self.epoch_stale && self.index.is_some() {
            let detail = format!("{}; it is rebuilt on the next start", crate::instance::EPOCH_STALE);
            report.warnings.push(issue("", "index-stale", self.index_subject(), detail));
            pending = true;
        }
        Ok(VerifyRun {
            options,
            only: only.is_some(),
            today: self.env.clock.now().unix_seconds().div_euclid(86_400),
            pending,
            libraries,
            reading: Vec::new(),
            at: (0, 0),
            done: 0,
            total: 0,
            suspects: Vec::new(),
            unlisted: Vec::new(),
            stores: self.stores_beside()?,
            report,
        })
    }

    /// Sidecars against originals, and originals against sidecars, as far
    /// as it is done on the writer. Returns the number of asset sidecars,
    /// and what [`VerifyRun::read`] is to look at.
    fn verify_files(
        &self,
        lib: &LibraryDoc,
        options: VerifyOptions,
        today: i64,
        purged: &HashSet<String>,
        sink: &mut Sink,
    ) -> Result<(u64, ToRead)> {
        let id = &lib.library_id;
        let mut referenced: HashSet<Locator> = HashSet::new();
        let mut ids: HashMap<String, String> = HashMap::new();
        let mut hashes: HashMap<ContentHash, String> = HashMap::new();
        let mut assets = 0u64;
        let external = !self.blobs().capabilities(id).writable;
        let stored = self.stores().has_storage(id);
        let mut to_read = ToRead {
            slug: lib.slug.to_string(),
            id: id.clone(),
            place: if external { Place::Folder } else { Place::Here },
            blobs: Vec::new(),
        };
        for key in self.meta().list_sidecars(id)? {
            let key = key?;
            let Some(file) = read_sidecar(self.meta(), id, &key)? else {
                continue;
            };
            sink.report.sidecars += 1;
            let file = match file {
                Ok(f) => f,
                Err(e) => {
                    sink.error("bad-sidecar", &key, e);
                    continue;
                }
            };
            if let Some(other) = ids.insert(file.asset_id().to_string(), key.to_string()) {
                sink.error(
                    "duplicate-asset-id",
                    &key,
                    format!("asset id {} is also used by {other}", file.asset_id()),
                );
            }
            let SidecarFile::Asset(sidecar) = file else { continue };
            if purged.contains(sidecar.asset_id.as_str()) {
                // The purge is in the journal but its files are not all gone:
                // the process died half-way. Whatever is left is on its way out.
                sink.warning(
                    "unfinished-purge",
                    &key,
                    "this asset was purged; the next start removes what is left of it",
                );
                referenced.extend(sidecar.blobs.iter().map(|b| b.locator.clone()));
                continue;
            }
            assets += 1;
            for blob in &sidecar.blobs {
                sink.report.blobs += 1;
                referenced.insert(blob.locator.clone());
                if let Some(other) = hashes.insert(blob.content_hash.clone(), key.to_string())
                    && other != key.as_str()
                {
                    sink.error(
                        "duplicate-content",
                        &blob.locator,
                        format!("the same content is also listed by {other}"),
                    );
                }
                let prefix = u64::from_str_radix(blob.content_hash.prefix(8), 16).unwrap_or(0) as i64;
                let look = ToLook {
                    key: key.clone(),
                    locator: blob.locator.clone(),
                    content_hash: blob.content_hash.clone(),
                    size: blob.size,
                    hash: options.full || prefix % 100 == today.rem_euclid(100),
                };
                // An external library's folder and a storage are looked at off the writer.
                if !external && !stored {
                    match self.blobs().stat(id, &blob.locator) {
                        Ok(Some(stat)) if stat.len == blob.size => {}
                        Ok(Some(stat)) => {
                            sink.error(
                                "size-mismatch",
                                &blob.locator,
                                format!("{} bytes on disk, {} in the sidecar", stat.len, blob.size),
                            );
                            continue;
                        }
                        Ok(None) => {
                            sink.error("missing-blob", &blob.locator, format!("listed by sidecar {key}"));
                            continue;
                        }
                        Err(e) => {
                            sink.error("bad-locator", &blob.locator, e.to_string());
                            continue;
                        }
                    }
                }
                if external || stored || look.hash {
                    to_read.blobs.push(look);
                }
            }
        }
        // An external library has no orphans: a file no sidecar lists is not indexed yet.
        if stored {
            to_read.place = Place::Storage {
                referenced,
                listed: HashMap::new(),
            };
        } else if !external {
            let mut leftovers: Option<HashSet<Locator>> = None;
            for locator in self.blobs().list(id)? {
                let locator = locator?;
                if !referenced.contains(&locator) {
                    let left = leftovers.get_or_insert_with(|| crate::trash::leftover_locators(self, id));
                    sink.orphan(&locator, left);
                }
            }
        }
        Ok((assets, to_read))
    }

    /// Segment chain and record numbering. Returns the last sequence number.
    fn verify_journal(&self, lib: &LibraryDoc, sink: &mut Sink) -> Result<JournalFacts> {
        let mut purged = HashSet::new();
        let info = match self.meta().journal_info(&lib.library_id) {
            Ok(info) => info,
            Err(e) => {
                sink.error("bad-journal", "journal", e.to_string());
                return Ok(JournalFacts { last_seq: 0, purged });
            }
        };
        let mut expected_seq = 1u64;
        let mut previous: Option<(String, String, u64)> = None;
        let mut unknown_ops = 0u64;
        for (i, segment) in info.segments.iter().enumerate() {
            let is_last = i + 1 == info.segments.len();
            let read = match self.meta().journal_segment(&lib.library_id, &segment.name) {
                Ok(Some(read)) => read,
                Ok(None) => {
                    sink.error("bad-journal", &segment.name, "segment disappeared while verifying");
                    continue;
                }
                Err(e) => {
                    sink.error("bad-journal", &segment.name, e.to_string());
                    continue;
                }
            };
            let mut lines: Vec<&[u8]> = read.text.split(|b| *b == b'\n').collect();
            lines.pop();
            if read.torn {
                if is_last {
                    sink.warning(
                        "torn-journal-tail",
                        &segment.name,
                        "an unfinished record at the end; the next writer removes it",
                    );
                } else {
                    sink.error("bad-journal", &segment.name, "a sealed segment ends in an unfinished record");
                }
            }
            let header = match lines.first().map(|l| SegmentHeader::parse(l)) {
                Some(Ok(h)) => h,
                _ => {
                    sink.error("bad-journal", &segment.name, "missing or unreadable segment header");
                    continue;
                }
            };
            if header.first_seq != segment.first_seq || header.first_seq != expected_seq {
                sink.error(
                    "journal-gap",
                    &segment.name,
                    format!("starts at record {} where {expected_seq} was expected", header.first_seq),
                );
                expected_seq = header.first_seq;
            }
            match (&previous, &header.prev) {
                (None, None) => {}
                (Some((name, digest, records)), Some(prev)) => {
                    if &prev.name != name || prev.records != *records || prev.last_seq + 1 != header.first_seq {
                        sink.error(
                            "journal-chain",
                            &segment.name,
                            format!("its header does not describe the segment before it ({name})"),
                        );
                    } else if &prev.blake3 != digest {
                        sink.error("journal-chain", name, "a sealed segment was modified after it was sealed");
                    }
                }
                (None, Some(prev)) => sink.error(
                    "journal-gap",
                    &segment.name,
                    format!("the earlier segment {} is missing", prev.name),
                ),
                (Some(_), None) => sink.error(
                    "journal-chain",
                    &segment.name,
                    "its header does not link to the segment before it",
                ),
            }
            let records = &lines[1..];
            for (n, line) in records.iter().enumerate() {
                let last_line = is_last && n + 1 == records.len();
                match Record::parse(line) {
                    Ok(record) => {
                        if record.seq != expected_seq {
                            sink.error(
                                "journal-gap",
                                &segment.name,
                                format!("record {} found where {expected_seq} was expected", record.seq),
                            );
                        }
                        match record.parsed_op() {
                            Ok(Some(fotela_protocol::Op::AssetPurge { asset, .. })) => {
                                purged.insert(asset);
                            }
                            Ok(Some(_)) => {}
                            Ok(None) => unknown_ops += 1,
                            Err(e) => sink.warning("invalid-op", format!("record {}", record.seq), e.to_string()),
                        }
                    }
                    Err(_) if last_line => {
                        sink.warning(
                            "torn-journal-tail",
                            &segment.name,
                            "an unfinished record at the end; the next writer removes it",
                        );
                        break;
                    }
                    Err(e) => sink.error("bad-journal", &segment.name, format!("record {expected_seq}: {e}")),
                }
                expected_seq += 1;
                sink.report.journal_records += 1;
            }
            previous = Some((segment.name.clone(), read.digest.to_string(), records.len() as u64));
        }
        if unknown_ops > 0 {
            sink.warning(
                "unknown-op",
                "journal",
                format!("{unknown_ops} records hold operations this version (journal v{JOURNAL_VERSION}) does not know; they are skipped"),
            );
        }
        Ok(JournalFacts {
            last_seq: expected_seq - 1,
            purged,
        })
    }

    /// Returns `true` if the index is behind in a way the next writer fixes
    /// by itself when it starts.
    fn verify_index_counts(&self, lib: &LibraryDoc, asset_sidecars: u64, last_seq: u64, sink: &mut Sink) -> Result<bool> {
        let scope = DocScope::Library(lib.library_id.clone());
        // Said whether or not there is an index: it is about the sidecars.
        let merging = self.meta().get_doc(&scope, crate::instance::MERGING)?.is_some();
        if merging {
            sink.warning(
                "interrupted-merge",
                "meta",
                "a merge did not finish; the next start completes it",
            );
        }
        let Some(ix) = &self.index else {
            sink.warning(
                "no-index",
                self.index_subject(),
                "missing or from another version; it is rebuilt on the next start",
            );
            return Ok(true);
        };
        let counts = index::counts(ix.conn(), &lib.library_id)?;
        let mut pending = merging || self.epoch_stale;
        if self.meta().get_doc(&scope, crate::instance::IMPORTING)?.is_some() {
            sink.warning(
                "interrupted-import",
                "meta",
                "an import did not finish; the next start brings the index up to date",
            );
            pending = true;
        }
        if self.meta().get_doc(&scope, crate::instance::RETURNING)?.is_some() {
            sink.warning(
                "interrupted-put-back",
                "meta",
                "files put back from a backup are not in the index yet; when nothing is being put back, the next start builds it again",
            );
            pending = true;
        }
        if counts.applied_seq < last_seq {
            sink.warning(
                "index-behind",
                self.index_subject(),
                format!(
                    "the journal ends at record {last_seq}, the index has applied {}; the next start applies the rest",
                    counts.applied_seq
                ),
            );
            pending = true;
        }
        if counts.applied_seq > last_seq {
            sink.error(
                "index-mismatch",
                self.index_subject(),
                format!(
                    "the index has applied journal record {}, but the journal ends at {last_seq}",
                    counts.applied_seq
                ),
            );
        }
        if !pending && counts.assets != asset_sidecars {
            sink.error(
                "index-mismatch",
                self.index_subject(),
                format!(
                    "{} assets in the index, {asset_sidecars} sidecars on disk; `fotela rebuild` fixes this",
                    counts.assets
                ),
            );
        }
        Ok(pending)
    }

    /// The strongest check: the index must equal what a rebuild would give.
    fn verify_index_equivalence(&self, report: &mut VerifyReport) -> Result<()> {
        let Some(ix) = &self.index else { return Ok(()) };
        let fresh = Index::create_in_memory()?;
        if let Err(e) = rebuild::build(self, &fresh, PurgeFiles::Leave) {
            report.errors.push(Issue {
                library: String::new(),
                kind: "rebuild-failed",
                subject: "meta".into(),
                detail: e.to_string(),
            });
            return Ok(());
        }
        let (live, rebuilt) = (index::dump(ix.conn())?, index::dump(fresh.conn())?);
        if live != rebuilt {
            let first = live.lines().zip(rebuilt.lines()).find(|(a, b)| a != b);
            let detail = match first {
                Some((a, b)) => format!("first difference — index: {a} — rebuilt: {b}"),
                None => "one of them has rows the other lacks".into(),
            };
            report.errors.push(Issue {
                library: String::new(),
                kind: "index-mismatch",
                subject: self.index_subject(),
                detail,
            });
        }
        Ok(())
    }
}

impl VerifyRun {
    /// Check the next library on the writer: its journal, its sidecars, a
    /// plain library's originals by size and its orphans, and the index
    /// counts. Whether a library is left.
    pub fn step(&mut self, inst: &Instance) -> Result<bool> {
        let Some(lib) = self.libraries.first().cloned() else {
            return Ok(false);
        };
        self.libraries.remove(0);
        let mut sink = Sink {
            report: &mut self.report,
            library: lib.slug.to_string(),
        };
        let journal = inst.verify_journal(&lib, &mut sink)?;
        let (assets, to_read) = inst.verify_files(&lib, self.options, self.today, &journal.purged, &mut sink)?;
        self.pending |= inst.verify_index_counts(&lib, assets, journal.last_seq, &mut sink)?;
        self.total += to_read.blobs.len() as u64;
        self.reading.push(to_read);
        Ok(!self.libraries.is_empty())
    }

    /// Look at the next part of the originals the steps found, apart from
    /// the instance: an external library's folder (whether it can be
    /// reached, then each file's size), and every original to hash. What is
    /// wrong is kept for [`VerifyRun::finish`]. Whether a part is left.
    pub fn read(&mut self) -> bool {
        crate::failpoint::hit("verify.part");
        let (mut blobs, mut bytes) = (0, 0u64);
        while blobs < PART_BLOBS && bytes < PART_BYTES {
            let (l, b) = self.at;
            let Some(lib) = self.reading.get_mut(l) else {
                return false;
            };
            if b == 0
                && let Err(offline) = arrive(&self.stores, lib, &mut self.unlisted)
            {
                self.report.warnings.push(offline);
                self.done += lib.blobs.len() as u64;
                self.at = (l + 1, 0);
                continue;
            }
            let Some(look) = lib.blobs.get(b) else {
                self.at = (l + 1, 0);
                continue;
            };
            self.at = (l, b + 1);
            self.done += 1;
            blobs += 1;
            let mut found = match &lib.place {
                Place::Here => Ok(None),
                Place::Folder => Ok(look_at_size(&self.stores, lib, look)),
                Place::Storage { listed, .. } => look_at_listed(&self.stores, lib, look, listed),
            };
            if let (Ok(None), true) = (&found, look.hash) {
                self.report.blobs_hashed += 1;
                bytes += look.size;
                found = look_at_content(&self.stores, lib, look);
            }
            let found = match found {
                Ok(found) => found,
                Err(away) => {
                    self.report.warnings.push(storage_away(lib, &away));
                    self.done += (lib.blobs.len() - b - 1) as u64;
                    self.at = (l + 1, 0);
                    continue;
                }
            };
            if let Some(issue) = found {
                self.suspects.push(Suspect {
                    lib: lib.id.clone(),
                    key: look.key.clone(),
                    locator: look.locator.clone(),
                    content_hash: look.content_hash.clone(),
                    issue,
                });
            }
        }
        self.reading.get(self.at.0).is_some()
    }

    /// Originals looked at by [`VerifyRun::read`], of those the steps found
    /// so far.
    pub fn progress(&self) -> (u64, u64) {
        (self.done, self.total)
    }

    /// On the writer: report what reading found, for each original its
    /// sidecar still lists (one purged meanwhile is not a finding); then,
    /// for a full verify of everything, compare the index with a rebuild.
    pub fn finish(mut self, inst: &Instance) -> Result<VerifyReport> {
        for suspect in std::mem::take(&mut self.suspects) {
            if still_listed(inst, &suspect)? {
                self.report.errors.push(suspect.issue);
            }
        }
        for (lib, slug, locators) in std::mem::take(&mut self.unlisted) {
            let left = crate::trash::leftover_locators(inst, &lib);
            let mut sink = Sink {
                report: &mut self.report,
                library: slug,
            };
            for locator in locators {
                // Not one that was imported since.
                let known = match &inst.index {
                    Some(ix) => index::locator_known(ix.conn(), &lib, &locator)?,
                    None => false,
                };
                if !known {
                    sink.orphan(&locator, &left);
                }
            }
        }
        // Files may be put back beside this, and the sidecars that are back have no rows until the last.
        if self.options.full && !self.only && !self.pending && !inst.returning()? {
            inst.verify_index_equivalence(&mut self.report)?;
        }
        Ok(self.report)
    }
}

/// Whether the sidecar of a suspect still lists its original. A sidecar
/// that cannot be read any more still does: what was found stays.
fn still_listed(inst: &Instance, suspect: &Suspect) -> Result<bool> {
    let Some(file) = read_sidecar(inst.meta(), &suspect.lib, &suspect.key)? else {
        return Ok(false);
    };
    Ok(match file {
        Ok(SidecarFile::Asset(sidecar)) => {
            (sidecar.blobs.iter()).any(|b| b.locator == suspect.locator && b.content_hash == suspect.content_hash)
        }
        Ok(_) => false,
        Err(_) => true,
    })
}

/// Before the first original of `lib` is looked at: whether they can be reached at all, and the
/// listing of those in a storage. `Err` holds the warning that they were not checked.
fn arrive(
    stores: &Stores,
    lib: &mut ToRead,
    unlisted: &mut Vec<(LibraryId, String, Vec<Locator>)>,
) -> std::result::Result<(), Issue> {
    match &mut lib.place {
        Place::Here => Ok(()),
        Place::Folder if stores.external(&lib.id).is_some_and(|s| s.online()) => Ok(()),
        Place::Folder => Err(issue(
            &lib.slug,
            "library-offline",
            &lib.slug,
            "its folder cannot be reached; the files were not checked",
        )),
        Place::Storage { referenced, listed } => match stores.lengths(&lib.id) {
            Err(e) => Err(storage_away(lib, &e)),
            Ok(found) => {
                let mut left: Vec<Locator> = found.keys().filter(|loc| !referenced.contains(*loc)).cloned().collect();
                if !left.is_empty() {
                    left.sort();
                    unlisted.push((lib.id.clone(), lib.slug.clone(), left));
                }
                *listed = found;
                Ok(())
            }
        },
    }
}

fn storage_away(lib: &ToRead, why: &StoreError) -> Issue {
    issue(
        &lib.slug,
        "storage-unreachable",
        &lib.slug,
        format!("{why}; not every original was checked"),
    )
}

/// An original in a storage against its sidecar's size. `Err` when the storage cannot be asked.
fn look_at_listed(
    stores: &Stores,
    lib: &ToRead,
    look: &ToLook,
    listed: &HashMap<Locator, Option<u64>>,
) -> std::result::Result<Option<Issue>, StoreError> {
    let len = match listed.get(&look.locator) {
        Some(len) => *len,
        // A listing may be late: whether it is missing says the storage when it is asked for this one.
        None => match stores.stat(&lib.id, &look.locator) {
            Ok(Some(stat)) => Some(stat.len),
            Ok(None) => {
                let detail = format!("listed by sidecar {}", look.key);
                return Ok(Some(issue(&lib.slug, "missing-blob", &look.locator, detail)));
            }
            Err(e @ StoreError::Unreachable(_)) => return Err(e),
            Err(e) => return Ok(Some(issue(&lib.slug, "bad-locator", &look.locator, e.to_string()))),
        },
    };
    if len == Some(look.size) {
        return Ok(None);
    }
    stores.doubt(&lib.id, &look.locator)?;
    let there = len.map_or("a length no encrypted file has".to_owned(), |len| format!("{len} bytes"));
    let detail = format!("{there} in the storage, {} in the sidecar", look.size);
    Ok(Some(issue(&lib.slug, "size-mismatch", &look.locator, detail)))
}

/// An external library's file against its sidecar's size.
fn look_at_size(stores: &Stores, lib: &ToRead, look: &ToLook) -> Option<Issue> {
    let (kind, detail) = match stores.stat(&lib.id, &look.locator) {
        Ok(Some(stat)) if stat.len == look.size => return None,
        Ok(Some(stat)) => (
            "external-changed",
            format!(
                "{} bytes in the folder, {} in the sidecar; run `fotela scan`",
                stat.len, look.size
            ),
        ),
        Ok(None) => (
            "external-missing",
            format!(
                "the file listed by sidecar {} is not in the folder; run `fotela scan`",
                look.key
            ),
        ),
        Err(e) => ("bad-locator", e.to_string()),
    };
    Some(issue(&lib.slug, kind, &look.locator, detail))
}

/// An original's content against its recorded hash. `Err` when its storage cannot be asked.
fn look_at_content(stores: &Stores, lib: &ToRead, look: &ToLook) -> std::result::Result<Option<Issue>, StoreError> {
    let mut hasher = blake3::Hasher::new();
    let read = stores.open(&lib.id, &look.locator).and_then(|mut r| {
        let mut buf = vec![0u8; 1 << 16];
        loop {
            match r.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    hasher.update(&buf[..n]);
                }
                Err(e) => return Err(StoreError::away(&e).unwrap_or_else(|| StoreError::Other(e.to_string()))),
            }
        }
    });
    let external = matches!(lib.place, Place::Folder);
    let (kind, detail) = match read {
        Err(e @ StoreError::Unreachable(_)) => return Err(e),
        Err(e) => ("unreadable-blob", e.to_string()),
        Ok(()) if hasher.finalize().to_hex().as_str() == look.content_hash.as_str() => return Ok(None),
        Ok(()) if external => (
            "external-changed",
            "the file no longer has the content that was indexed; run `fotela scan --full`".to_owned(),
        ),
        Ok(()) => ("hash-mismatch", "the content no longer matches its recorded hash".to_owned()),
    };
    stores.doubt(&lib.id, &look.locator)?;
    Ok(Some(issue(&lib.slug, kind, &look.locator, detail)))
}
