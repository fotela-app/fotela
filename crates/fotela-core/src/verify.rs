//! `verify` (design doc §8.1): compare what is on disk with what should be.
//! Strictly read-only.

use crate::accounts::ACCOUNTS_SHOWN;
use crate::rebuild::{self, PurgeFiles};
use crate::{Error, Instance, Result};
use fotela_index::{self as index, Index};
use fotela_protocol::journal::{JOURNAL_VERSION, parse_segment_file_name};
use fotela_protocol::{ContentHash, LibraryDoc, Locator, Record, SegmentHeader, SidecarFile};
use fotela_store::DocScope;
use std::collections::{HashMap, HashSet};
use std::io::Read;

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
        self.report.errors.push(Issue {
            library: self.library.clone(),
            kind,
            subject: subject.to_string(),
            detail: detail.into(),
        });
    }
    fn warning(&mut self, kind: &'static str, subject: impl ToString, detail: impl Into<String>) {
        self.report.warnings.push(Issue {
            library: self.library.clone(),
            kind,
            subject: subject.to_string(),
            detail: detail.into(),
        });
    }
}

impl Instance {
    pub fn verify(&self, only: Option<&str>, options: VerifyOptions) -> Result<VerifyReport> {
        let mut report = VerifyReport::default();
        // The account document belongs to no library: checked whatever `only` is.
        match self.accounts() {
            Ok(_) => {}
            Err(Error::Damaged(why)) => report.errors.push(Issue {
                library: String::new(),
                kind: "accounts-unreadable",
                subject: ACCOUNTS_SHOWN.into(),
                detail: why,
            }),
            Err(e) => return Err(e),
        }
        let libraries: Vec<&LibraryDoc> = match only {
            Some(slug) => vec![self.library(slug)?],
            None => self.libraries.iter().collect(),
        };
        // A different slice of the library is hashed each day, so that a
        // daily run covers everything in a hundred days.
        let today = self.env.clock.now().unix_seconds().div_euclid(86_400);
        // Set when the index is merely waiting for the recovery a writer
        // performs at start; comparing it with a rebuild would be pointless.
        let mut pending = false;
        if self.epoch_stale && self.index.is_some() {
            report.warnings.push(Issue {
                library: String::new(),
                kind: "index-stale",
                subject: self.index_subject(),
                detail: format!("{}; it is rebuilt on the next start", crate::instance::EPOCH_STALE),
            });
            pending = true;
        }
        for lib in &libraries {
            let mut sink = Sink {
                report: &mut report,
                library: lib.slug.to_string(),
            };
            let journal = self.verify_journal(lib, &mut sink)?;
            let asset_sidecars = self.verify_files(lib, options, today, &journal.purged, &mut sink)?;
            pending |= self.verify_index_counts(lib, asset_sidecars, journal.last_seq, &mut sink)?;
        }
        if options.full && only.is_none() && !pending {
            self.verify_index_equivalence(&mut report)?;
        }
        Ok(report)
    }

    /// Sidecars against originals, and originals against sidecars.
    /// Returns the number of asset sidecars.
    fn verify_files(
        &self,
        lib: &LibraryDoc,
        options: VerifyOptions,
        today: i64,
        purged: &HashSet<String>,
        sink: &mut Sink,
    ) -> Result<u64> {
        let id = &lib.library_id;
        let mut referenced: HashSet<Locator> = HashSet::new();
        let mut ids: HashMap<String, String> = HashMap::new();
        let mut hashes: HashMap<ContentHash, String> = HashMap::new();
        let mut assets = 0u64;
        let external = !self.blobs().capabilities(id).writable;
        let offline = self.external(id).is_some_and(|s| !s.online());
        if offline {
            sink.warning(
                "library-offline",
                lib.slug.as_str(),
                "its folder cannot be reached; the files were not checked",
            );
        }
        for key in self.meta().list_sidecars(id)? {
            let key = key?;
            let Some(bytes) = self.meta().get_sidecar(id, &key)? else {
                continue;
            };
            sink.report.sidecars += 1;
            let file = match SidecarFile::parse(&bytes) {
                Ok(f) => f,
                Err(e) => {
                    sink.error("bad-sidecar", &key, e.to_string());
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
                if offline {
                    continue;
                }
                match self.blobs().stat(id, &blob.locator) {
                    Ok(Some(stat)) if stat.len == blob.size => {}
                    Ok(Some(stat)) if external => {
                        sink.error(
                            "external-changed",
                            &blob.locator,
                            format!(
                                "{} bytes in the folder, {} in the sidecar; run `fotela scan`",
                                stat.len, blob.size
                            ),
                        );
                        continue;
                    }
                    Ok(Some(stat)) => {
                        sink.error(
                            "size-mismatch",
                            &blob.locator,
                            format!("{} bytes on disk, {} in the sidecar", stat.len, blob.size),
                        );
                        continue;
                    }
                    Ok(None) if external => {
                        sink.error(
                            "external-missing",
                            &blob.locator,
                            format!("the file listed by sidecar {key} is not in the folder; run `fotela scan`"),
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
                let prefix = u64::from_str_radix(blob.content_hash.prefix(8), 16).unwrap_or(0) as i64;
                if options.full || prefix % 100 == today.rem_euclid(100) {
                    sink.report.blobs_hashed += 1;
                    let mut hasher = blake3::Hasher::new();
                    let read = self
                        .blobs()
                        .open(id, &blob.locator)
                        .map_err(|e| e.to_string())
                        .and_then(|mut r| {
                            let mut buf = vec![0u8; 1 << 16];
                            loop {
                                match r.read(&mut buf) {
                                    Ok(0) => return Ok(()),
                                    Ok(n) => {
                                        hasher.update(&buf[..n]);
                                    }
                                    Err(e) => return Err(e.to_string()),
                                }
                            }
                        });
                    match read {
                        Err(e) => sink.error("unreadable-blob", &blob.locator, e),
                        Ok(()) if hasher.finalize().to_hex().as_str() != blob.content_hash.as_str() && external => sink.error(
                            "external-changed",
                            &blob.locator,
                            "the file no longer has the content that was indexed; run `fotela scan --full`",
                        ),
                        Ok(()) if hasher.finalize().to_hex().as_str() != blob.content_hash.as_str() => sink.error(
                            "hash-mismatch",
                            &blob.locator,
                            "the content no longer matches its recorded hash",
                        ),
                        Ok(()) => {}
                    }
                }
            }
        }
        // An external library has no orphans: a file no sidecar lists is not indexed yet.
        if !external {
            let mut leftovers: Option<HashSet<Locator>> = None;
            for locator in self.blobs().list(id)? {
                let locator = locator?;
                if !referenced.contains(&locator) {
                    let left = leftovers.get_or_insert_with(|| crate::trash::leftover_locators(self, id));
                    sink.error(
                        "orphan-original",
                        &locator,
                        if left.contains(&locator) {
                            "what is left of a purge: the file could not be removed; the next emptying of the trash tries again"
                        } else {
                            "no sidecar lists this file; re-run the import that was interrupted, or `fotela repair --adopt-orphans`"
                        },
                    );
                }
            }
        }
        Ok(assets)
    }

    /// Segment chain and record numbering. Returns the last sequence number.
    fn verify_journal(&self, lib: &LibraryDoc, sink: &mut Sink) -> Result<JournalFacts> {
        let mut purged = HashSet::new();
        let scope = DocScope::Library(lib.library_id.clone());
        let info = match self.meta().journal_info(&lib.library_id) {
            Ok(info) => info,
            Err(e) => {
                sink.error("bad-journal", "journal", e.to_string());
                return Ok(JournalFacts { last_seq: 0, purged });
            }
        };
        let mut expected_seq = 1u64;
        let mut previous: Option<(String, Vec<u8>, u64)> = None;
        let mut unknown_ops = 0u64;
        for (i, segment) in info.segments.iter().enumerate() {
            let is_last = i + 1 == info.segments.len();
            let Some(data) = self.meta().get_doc(&scope, &format!("journal/{}", segment.name))? else {
                sink.error("bad-journal", &segment.name, "segment disappeared while verifying");
                continue;
            };
            let mut lines: Vec<&[u8]> = data.split(|b| *b == b'\n').collect();
            let unterminated = lines.pop().unwrap_or_default();
            if !unterminated.is_empty() {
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
            if Some(header.first_seq) != parse_segment_file_name(&segment.name) || header.first_seq != expected_seq {
                sink.error(
                    "journal-gap",
                    &segment.name,
                    format!("starts at record {} where {expected_seq} was expected", header.first_seq),
                );
                expected_seq = header.first_seq;
            }
            match (&previous, &header.prev) {
                (None, None) => {}
                (Some((name, bytes, records)), Some(prev)) => {
                    let digest = blake3::hash(bytes).to_hex().to_string();
                    if &prev.name != name || prev.records != *records || prev.last_seq + 1 != header.first_seq {
                        sink.error(
                            "journal-chain",
                            &segment.name,
                            format!("its header does not describe the segment before it ({name})"),
                        );
                    } else if prev.blake3 != digest {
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
            previous = Some((segment.name.clone(), data.clone(), records.len() as u64));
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
