//! Files that wait to become an original: an upload being received, an import's staged file. They
//! are the plain bytes, or in an encrypted library a file of records under the file's own name
//! (`docs/reference/encrypted-format.md`, A.4).

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use fotela_protocol::ContentHash;
use fotela_seal::{HEADER_LEN, Kind, RECORD_HEAD, RECORD_OVERHEAD, Records, Scope, SealError};

use crate::fsutil::{io_err, name_of, unique_name};
use crate::{BlobRead, Result, Staged, StoreError, UploadWrite};

/// The most plain bytes in one record.
const PIECE: usize = 1 << 20;

/// Makes the file at `path`, empty, and opens it for writing.
pub(crate) fn create(path: &Path, seal: Option<&Scope>, flush: bool) -> Result<Box<dyn UploadWrite>> {
    let mut file = File::create_new(path).map_err(io_err(path))?;
    let sealed = match seal {
        None => None,
        Some(scope) => {
            let made = Records::create(scope, Kind::Upload, name_of(path)).map_err(io::Error::from);
            let made = made.and_then(|r| file.write_all(r.header()).map(|()| r));
            Some(made.map_err(io_err(path))?)
        }
    };
    if flush {
        file.sync_all().map_err(io_err(path))?;
    }
    Ok(writer(path, file, sealed, 0, 0, flush))
}

fn writer(path: &Path, file: File, sealed: Option<Records>, next: u64, len: u64, flush: bool) -> Box<dyn UploadWrite> {
    let path = path.to_owned();
    match sealed {
        None => Box::new(PlainWriter { file, path, flush }),
        Some(records) => Box::new(SealedWriter {
            file,
            path,
            flush,
            records,
            next,
            len,
            piece: Vec::new(),
        }),
    }
}

/// Opens the file for writing after its first `offset` bytes. What comes after them is cut off; a
/// file that has fewer is an error.
pub(crate) fn append(path: &Path, seal: Option<&Scope>, offset: u64, flush: bool) -> Result<Box<dyn UploadWrite>> {
    let file = OpenOptions::new().read(true).write(true).open(path).map_err(io_err(path))?;
    let Some(scope) = seal else {
        let mut file = file;
        let len = file.metadata().map_err(io_err(path))?.len();
        if len < offset {
            return Err(too_short(path, len, offset));
        }
        if len > offset {
            file.set_len(offset).map_err(io_err(path))?;
        }
        file.seek(SeekFrom::Start(offset)).map_err(io_err(path))?;
        return Ok(writer(path, file, None, 0, 0, flush));
    };
    let mut reader = SealedReader::open(file, scope, name_of(path)).map_err(io_err(path))?;
    if reader.len < offset {
        return Err(too_short(path, reader.len, offset));
    }
    let keep = reader.pieces.partition_point(|p| p.start + p.len as u64 <= offset);
    // Between two records, unless the caller goes back further than the last flush.
    let rest = match reader.pieces.get(keep) {
        Some(p) if p.start < offset => {
            let n = (offset - p.start) as usize;
            reader.hold(keep).map_err(io_err(path))?;
            reader.text()[..n].to_vec()
        }
        _ => Vec::new(),
    };
    let end = reader.pieces.get(keep).map_or(reader.end, |p| p.at);
    let start = offset - rest.len() as u64;
    let SealedReader { mut file, records, .. } = reader;
    file.set_len(end)
        .and_then(|()| file.seek(SeekFrom::Start(end)))
        .map_err(io_err(path))?;
    let mut out = writer(path, file, Some(records), keep as u64, start, flush);
    if !rest.is_empty() {
        out.write_all(&rest).map_err(io_err(path))?;
        out.sync()?;
    }
    Ok(out)
}

/// Cuts the file back to its first `len` bytes; a shorter one is left as it is.
pub(crate) fn cut(path: &Path, seal: Option<&Scope>, len: u64, flush: bool) -> Result<()> {
    let file = File::open(path).map_err(io_err(path))?;
    let there = match seal {
        None => file.metadata().map_err(io_err(path))?.len(),
        Some(scope) => SealedReader::open(file, scope, name_of(path)).map_err(io_err(path))?.len,
    };
    if there > len {
        append(path, seal, len, flush)?.sync()?;
    }
    Ok(())
}

fn too_short(path: &Path, len: u64, offset: u64) -> StoreError {
    StoreError::Other(format!(
        "{} has {len} bytes, which is fewer than the offset {offset}",
        name_of(path)
    ))
}

/// Reads the file as the plain bytes it stands for. One that ends in half a record is damaged: it
/// was flushed whole before anybody was told that its last byte had arrived.
pub(crate) fn open(path: &Path, seal: Option<&Scope>) -> Result<Box<dyn BlobRead>> {
    let file = File::open(path).map_err(io_err(path))?;
    Ok(match seal {
        None => Box::new(file),
        Some(scope) => {
            let size = file.metadata().map_err(io_err(path))?.len();
            let reader = SealedReader::open(file, scope, name_of(path)).map_err(io_err(path))?;
            if reader.end != size {
                return Err(io_err(path)(SealError::Damaged.into()));
            }
            Box::new(reader)
        }
    })
}

/// Copies `src` into a new file of this staging folder, hashing as it goes. Nothing is left when
/// reading or writing fails.
pub(crate) fn stage_in(dir: &Path, seal: Option<&Scope>, src: &mut dyn Read) -> Result<Staged> {
    fs::create_dir_all(dir).map_err(io_err(dir))?;
    let path = dir.join(unique_name("s-"));
    let mut file = create(&path, seal, false)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 16];
    let copied = (|| {
        loop {
            let n = match src.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
        }
    })();
    match copied.map_err(io_err(&path)).and_then(|()| file.sync()) {
        Ok(len) => Ok(Staged {
            path,
            hash: ContentHash::from_bytes(hasher.finalize().as_bytes()),
            len,
            seal: seal.cloned(),
        }),
        Err(e) => {
            drop(file);
            let _ = fs::remove_file(&path);
            Err(e)
        }
    }
}

/// The file at `path`, read once for its hash and length, as a staged file.
pub(crate) fn stage_there(path: PathBuf, seal: Option<&Scope>) -> Result<Staged> {
    let mut hasher = blake3::Hasher::new();
    let mut from = open(&path, seal)?;
    let len = io::copy(&mut from, &mut hasher).map_err(io_err(&path))?;
    Ok(Staged {
        path,
        hash: ContentHash::from_bytes(hasher.finalize().as_bytes()),
        len,
        seal: seal.cloned(),
    })
}

struct PlainWriter {
    file: File,
    path: PathBuf,
    flush: bool,
}

impl Write for PlainWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl UploadWrite for PlainWriter {
    fn sync(&mut self) -> Result<u64> {
        if self.flush {
            self.file.sync_all().map_err(io_err(&self.path))?;
        }
        Ok(self.file.metadata().map_err(io_err(&self.path))?.len())
    }
}

struct SealedWriter {
    file: File,
    path: PathBuf,
    flush: bool,
    records: Records,
    /// The number of the record `piece` becomes.
    next: u64,
    /// The plain bytes in the records before it.
    len: u64,
    piece: Vec<u8>,
}

impl SealedWriter {
    fn send(&mut self) -> io::Result<()> {
        if self.piece.is_empty() {
            return Ok(());
        }
        self.file.write_all(&self.records.seal(self.next, &self.piece)?)?;
        self.next += 1;
        self.len += self.piece.len() as u64;
        self.piece.clear();
        Ok(())
    }
}

impl Write for SealedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.piece.len() == PIECE {
            self.send()?;
        }
        let n = buf.len().min(PIECE - self.piece.len());
        self.piece.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    /// Nothing: a record ends where the caller syncs, or when it is full.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl UploadWrite for SealedWriter {
    fn sync(&mut self) -> Result<u64> {
        self.send().map_err(io_err(&self.path))?;
        if self.flush {
            self.file.sync_all().map_err(io_err(&self.path))?;
        }
        Ok(self.len)
    }
}

/// Where one record lies, and which of the plain bytes it holds.
struct Piece {
    at: u64,
    start: u64,
    len: usize,
}

struct SealedReader {
    file: File,
    records: Records,
    /// Of the lengths the records claim; opening one is what proves it.
    pieces: Vec<Piece>,
    /// Where the last whole record ends in the file. What is after it is torn, or damaged.
    end: u64,
    len: u64,
    pos: u64,
    /// The record opened last.
    held: Option<(usize, Vec<u8>)>,
}

impl SealedReader {
    fn open(mut file: File, scope: &Scope, name: &str) -> io::Result<Self> {
        let size = file.metadata()?.len();
        let mut header = [0; HEADER_LEN];
        file.read_exact(&mut header)?;
        let records = Records::open(scope, Kind::Upload, name, &header)?;
        let (mut pieces, mut end, mut start) = (Vec::new(), HEADER_LEN as u64, 0);
        while end + (RECORD_HEAD as u64) <= size {
            let mut head = [0; RECORD_HEAD];
            file.seek(SeekFrom::Start(end))?;
            file.read_exact(&mut head)?;
            // A record that was being written when the machine stopped: nobody was told of it.
            let Some(len) = Records::text_len(&head) else { break };
            let after = end + (len + RECORD_OVERHEAD) as u64;
            if after > size {
                break;
            }
            pieces.push(Piece { at: end, start, len });
            (end, start) = (after, start + len as u64);
        }
        Ok(Self {
            file,
            records,
            pieces,
            end,
            len: start,
            pos: 0,
            held: None,
        })
    }

    fn hold(&mut self, number: usize) -> io::Result<()> {
        if self.held.as_ref().is_some_and(|(n, _)| *n == number) {
            return Ok(());
        }
        let piece = &self.pieces[number];
        let mut record = vec![0; piece.len + RECORD_OVERHEAD];
        self.file.seek(SeekFrom::Start(piece.at))?;
        self.file.read_exact(&mut record)?;
        let text = self.records.open_in_place(number as u64, &mut record);
        self.held = Some((number, text.ok_or(SealError::Damaged)?.to_vec()));
        Ok(())
    }

    /// The text of the record that is held.
    fn text(&self) -> &[u8] {
        &self.held.as_ref().expect("held just now").1
    }
}

impl BlobRead for SealedReader {}

impl Read for SealedReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let number = self.pieces.partition_point(|p| p.start + p.len as u64 <= self.pos);
        self.hold(number)?;
        let from = (self.pos - self.pieces[number].start) as usize;
        let text = &self.text()[from..];
        let n = buf.len().min(text.len());
        buf[..n].copy_from_slice(&text[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SealedReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = to.ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "before the start of the file"))?;
        Ok(self.pos)
    }
}
