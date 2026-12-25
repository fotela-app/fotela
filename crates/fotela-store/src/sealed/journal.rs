//! The journal of an encrypted library: the segment that is written to is a file of records, a
//! closed one is a container (`docs/reference/encrypted-format.md`, A.4).

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use fotela_protocol::{ContentHash, LibraryId, PrevSegment, SegmentHeader};
use fotela_seal::{HEADER_LEN, Kind, Next, Records, SealError, is_container};

use super::{Library, SealedStore, seal, seal_err, unseal};
use crate::backup::places::JournalFiles;
use crate::fsutil::{atomic_write, io_err, read_optional, remove_unfinished};
use crate::{JournalEntry, JournalInfo, Result, SegmentInfo, SegmentText, StoreError};

/// The segment that is written to.
pub(super) struct Tail {
    path: PathBuf,
    first_seq: u64,
    count: u64,
    records: Records,
}

impl Tail {
    fn last_seq(&self) -> u64 {
        self.first_seq + self.count - 1
    }
}

/// A segment that was read.
struct Segment {
    path: PathBuf,
    header: SegmentHeader,
    /// The journal's records, without the header.
    lines: Vec<Vec<u8>>,
    /// The bytes at its end that are no whole record.
    torn: u64,
    size: u64,
    /// The hash of the file as it lies there.
    digest: ContentHash,
    /// What seals it, unless it is closed.
    records: Option<Records>,
}

impl Segment {
    fn last_seq(&self) -> u64 {
        self.header.first_seq + self.lines.len() as u64 - 1
    }

    /// Its lines as a plaintext segment has them.
    fn text(&self) -> Vec<u8> {
        let mut text = self.header.to_line();
        for line in &self.lines {
            text.extend_from_slice(line);
            text.push(b'\n');
        }
        text
    }
}

fn file_name(first_seq: u64) -> String {
    format!("seg-{first_seq:012}")
}

fn first_seq(name: &str) -> Option<u64> {
    let seq = name.strip_prefix("seg-")?.parse().ok()?;
    (file_name(seq) == name).then_some(seq)
}

fn damaged(lib: &LibraryId, detail: impl Into<String>) -> StoreError {
    StoreError::Journal {
        library: lib.to_string(),
        detail: detail.into(),
    }
}

impl SealedStore {
    fn segments(&self, library: &Library) -> Result<Vec<SegmentInfo>> {
        let dir = library.meta.join("journal");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_err(&dir)(e)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.map_err(io_err(&dir))?.file_name();
            if let Some(name) = name.to_str()
                && let Some(first_seq) = first_seq(name)
            {
                let name = name.to_owned();
                out.push(SegmentInfo { name, first_seq });
            }
        }
        out.sort_by_key(|s| s.first_seq);
        Ok(out)
    }

    fn read_segment(&self, lib: &LibraryId, library: &Library, name: &str) -> Result<Option<Segment>> {
        let path = library.meta.join("journal").join(name);
        let Some(file) = read_optional(&path)? else { return Ok(None) };
        let bad = |detail: String| damaged(lib, format!("{name}: {detail}"));
        let mut lines = Vec::new();
        let (mut torn, mut records) = (0, None);
        if is_container(&file) {
            let text = unseal(&library.scope, Kind::Segment, name, &file).map_err(|e| bad(e.to_string()))?;
            let whole = text
                .strip_suffix(b"\n")
                .ok_or_else(|| bad("its last line has no end".into()))?;
            lines.extend(whole.split(|b| *b == b'\n').map(<[u8]>::to_vec));
        } else {
            let header = file
                .first_chunk::<HEADER_LEN>()
                .ok_or_else(|| bad(SealError::NotThis.to_string()))?;
            let opened = Records::open(&library.scope, Kind::Segment, name, header).map_err(|e| bad(e.to_string()))?;
            let mut rest = &file[HEADER_LEN..];
            loop {
                let before = rest.len() as u64;
                let next = opened.next(lines.len() as u64, &mut rest);
                match next.map_err(|e| bad(format!("record {}: {e}", lines.len())))? {
                    Next::Record(text, _) => lines.push(text.to_vec()),
                    Next::End => break,
                    Next::Torn => {
                        torn = before;
                        break;
                    }
                }
            }
            records = Some(opened);
        }
        if lines.is_empty() {
            return Err(bad("it has no header line".into()));
        }
        let header = SegmentHeader::parse(&lines.remove(0)).map_err(|e| bad(format!("bad header: {e}")))?;
        if Some(header.first_seq) != first_seq(name) {
            return Err(bad(format!("it claims first_seq {} in its header", header.first_seq)));
        }
        Ok(Some(Segment {
            path,
            header,
            lines,
            torn,
            size: file.len() as u64,
            digest: ContentHash::from_bytes(blake3::hash(&file).as_bytes()),
            records,
        }))
    }

    /// The newest segment, if there is one.
    fn last_segment(&self, lib: &LibraryId, library: &Library) -> Result<Option<Segment>> {
        match self.segments(library)?.last() {
            Some(last) => self.read_segment(lib, library, &last.name),
            None => Ok(None),
        }
    }

    /// Makes the segment that begins with record `first_seq`.
    fn begin(&self, library: &Library, first_seq: u64, prev: Option<PrevSegment>) -> Result<Tail> {
        let name = file_name(first_seq);
        let path = library.meta.join("journal").join(&name);
        let line = SegmentHeader::new(first_seq, prev).to_line();
        let line = line.strip_suffix(b"\n").expect("a line");
        let records = Records::create(&library.scope, Kind::Segment, &name).map_err(seal_err(&path))?;
        let first = records.seal(0, line).map_err(seal_err(&path))?;
        atomic_write(&path, &[records.header(), &first[..]].concat(), self.flush)?;
        Ok(Tail {
            path,
            first_seq,
            count: 0,
            records,
        })
    }

    /// The segment after the closed one `last`.
    fn begin_after(&self, library: &Library, last: &Segment) -> Result<Tail> {
        let prev = PrevSegment {
            name: file_name(last.header.first_seq),
            records: last.lines.len() as u64,
            last_seq: last.last_seq(),
            blake3: last.digest.to_string(),
        };
        self.begin(library, last.last_seq() + 1, Some(prev))
    }

    /// The segment to write to, for a writer: made when there is none, and when the program
    /// stopped between closing one and making the next.
    fn load_tail(&self, lib: &LibraryId, library: &Library) -> Result<Tail> {
        let Some(last) = self.last_segment(lib, library)? else {
            return self.begin(library, 1, None);
        };
        if last.torn != 0 {
            let name = file_name(last.header.first_seq);
            return Err(damaged(lib, format!("{name} ends in a torn record; run recovery first")));
        }
        match last.records {
            None => self.begin_after(library, &last),
            Some(records) => Ok(Tail {
                path: last.path,
                first_seq: last.header.first_seq,
                count: last.lines.len() as u64,
                records,
            }),
        }
    }

    pub(super) fn recover(&self, lib: &LibraryId) -> Result<u64> {
        let library = self.library(lib)?;
        let mut tails = self.journal.lock().unwrap();
        tails.remove(lib);
        remove_unfinished(&library.meta)?;
        let Some(last) = self.last_segment(lib, &library)? else {
            return Ok(0);
        };
        if last.torn != 0 {
            let path = &last.path;
            let file = OpenOptions::new().write(true).open(path).map_err(io_err(path))?;
            file.set_len(last.size - last.torn).map_err(io_err(path))?;
            if self.flush {
                file.sync_all().map_err(io_err(path))?;
            }
        }
        if last.records.is_none() {
            tails.insert(lib.clone(), self.begin_after(&library, &last)?);
        }
        Ok(last.torn)
    }

    pub(super) fn info(&self, lib: &LibraryId) -> Result<JournalInfo> {
        let library = self.library(lib)?;
        let segments = self.segments(&library)?;
        let Some(last) = self.last_segment(lib, &library)? else {
            return Ok(JournalInfo::default());
        };
        Ok(JournalInfo {
            last_seq: last.last_seq(),
            segments,
            tail_records: last.lines.len() as u64,
            tail_bytes: last.size - last.torn,
        })
    }

    pub(super) fn append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64> {
        let library = self.library(lib)?;
        let mut tails = self.journal.lock().unwrap();
        if !tails.contains_key(lib) {
            tails.insert(lib.clone(), self.load_tail(lib, &library)?);
        }
        let tail = tails.get_mut(lib).expect("loaded just now");
        if records.is_empty() {
            return Ok(tail.last_seq());
        }
        let mut buf = Vec::new();
        for (record, number) in records.iter().zip(tail.count + 1..) {
            if record.contains(&b'\n') || record.is_empty() {
                return Err(StoreError::Other("a journal record must be one non-empty line".into()));
            }
            buf.extend(tail.records.seal(number, record).map_err(seal_err(&tail.path))?);
        }
        if let Err(e) = write_end(&tail.path, &buf, self.flush) {
            // The file may now hold part of the batch: the next writer reads it again.
            tails.remove(lib);
            return Err(e);
        }
        tail.count += records.len() as u64;
        Ok(tail.last_seq())
    }

    pub(super) fn read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>> {
        let library = self.library(lib)?;
        let segments = self.segments(&library)?;
        let (lib, count) = (lib.clone(), segments.len());
        let mut expected: Option<u64> = None;
        let read = segments.into_iter().enumerate().map(move |(i, info)| {
            let name = &info.name;
            let segment = self.read_segment(&lib, &library, name)?;
            let segment = segment.ok_or_else(|| damaged(&lib, format!("{name} disappeared")))?;
            if i + 1 != count && segment.torn != 0 {
                return Err(damaged(&lib, format!("sealed segment {name} ends in a torn record")));
            }
            if let Some(expected) = expected.filter(|e| *e != info.first_seq) {
                let (first, before) = (info.first_seq, expected - 1);
                return Err(damaged(
                    &lib,
                    format!("{name} starts at seq {first} but the previous segment ends at {before}"),
                ));
            }
            expected = Some(segment.last_seq() + 1);
            Ok(segment)
        });
        let entries = read.flat_map(move |segment| match segment {
            Err(e) => vec![Err(e)],
            Ok(s) => (s.header.first_seq..)
                .zip(s.lines)
                .filter(|(seq, _)| *seq >= from_seq)
                .map(|(seq, bytes)| Ok(JournalEntry { seq, bytes }))
                .collect(),
        });
        Ok(Box::new(entries))
    }

    /// Writes the segment anew as a container in its own place, and then begins the next.
    pub(super) fn close_segment(&self, lib: &LibraryId) -> Result<()> {
        let library = self.library(lib)?;
        let mut tails = self.journal.lock().unwrap();
        // Read from the disk, so that what is closed is what lies there.
        tails.remove(lib);
        let Some(mut last) = self.last_segment(lib, &library)? else {
            return Ok(());
        };
        if last.torn != 0 {
            return Err(damaged(lib, "the newest segment ends in a torn record; run recovery first"));
        }
        if last.records.is_some() {
            if last.lines.is_empty() {
                return Ok(());
            }
            let name = file_name(last.header.first_seq);
            let sealed = seal(&library.scope, Kind::Segment, &name, &last.text()).map_err(io_err(&last.path))?;
            atomic_write(&last.path, &sealed, self.flush)?;
            last.digest = ContentHash::from_bytes(blake3::hash(&sealed).as_bytes());
        }
        tails.insert(lib.clone(), self.begin_after(&library, &last)?);
        Ok(())
    }

    /// For a backup: the closed segments by name, and the other as it lies there without a torn end.
    pub(super) fn files_of_journal(&self, lib: &LibraryId) -> Result<JournalFiles> {
        let library = self.library(lib)?;
        let mut names = self.segments(&library)?;
        let (Some(last), Some(_)) = (self.last_segment(lib, &library)?, names.pop()) else {
            return Ok(JournalFiles::default());
        };
        let mut file = fs::read(&last.path).map_err(io_err(&last.path))?;
        file.truncate((last.size - last.torn) as usize);
        Ok(JournalFiles {
            sealed: names.into_iter().map(|s| s.name).collect(),
            current: Some((file_name(last.header.first_seq), file)),
        })
    }

    pub(super) fn segment_text(&self, lib: &LibraryId, name: &str) -> Result<Option<SegmentText>> {
        if first_seq(name).is_none() {
            return Err(StoreError::BadKey(name.to_owned()));
        }
        let segment = self.read_segment(lib, &self.library(lib)?, name)?;
        Ok(segment.map(|s| SegmentText {
            text: s.text(),
            torn: s.torn != 0,
            digest: s.digest,
        }))
    }
}

fn write_end(path: &Path, bytes: &[u8], flush: bool) -> Result<()> {
    let mut file = OpenOptions::new().append(true).open(path).map_err(io_err(path))?;
    file.write_all(bytes).map_err(io_err(path))?;
    if flush {
        file.sync_all().map_err(io_err(path))?;
    }
    Ok(())
}
