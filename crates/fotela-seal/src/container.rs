//! Files that are written once (A.3).

use std::io::{self, Read, Seek, SeekFrom, Write};

use aead_stream::{NewStream, StreamBE32, StreamPrimitive};
use chacha20poly1305::aead::Payload;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit};
use zeroize::Zeroizing;

use crate::header::{Form, HEADER_LEN, Header, Kind};
use crate::keys::{Scope, Secret};
use crate::{Dice, Result, SealError, roll, system_dice};

const CHUNK: usize = 1 << 20;
const TAG: usize = 16;

struct Chunks {
    header: [u8; HEADER_LEN],
    stream: StreamBE32<ChaCha20Poly1305>,
}

impl Chunks {
    fn new(header: [u8; HEADER_LEN], prefix: [u8; 7], key: &Secret) -> Self {
        Self {
            header,
            stream: StreamBE32::from_aead(ChaCha20Poly1305::new(&key.0.into()), &prefix.into()),
        }
    }

    fn seal(&self, number: u32, last: bool, plain: &[u8]) -> Result<Vec<u8>> {
        let payload = Payload {
            msg: plain,
            aad: &self.header,
        };
        self.stream.encrypt(number, last, payload).map_err(|_| SealError::TooLarge)
    }

    fn open(&self, number: u32, last: bool, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let payload = Payload {
            msg: sealed,
            aad: &self.header,
        };
        let plain = self.stream.decrypt(number, last, payload);
        plain.map(Zeroizing::new).map_err(|_| SealError::Damaged)
    }
}

/// Seals what is written to it. The file is whole only after [`finish`](Self::finish): without it
/// there is no last chunk, and no reader opens it.
pub struct ContainerWriter<W: Write> {
    out: W,
    chunks: Chunks,
    number: u32,
    /// The chunk that is being filled. A full one waits: it may be the last.
    plain: Zeroizing<Vec<u8>>,
}

impl<W: Write> ContainerWriter<W> {
    /// Begins the file `name` of `scope` by writing its header.
    pub fn create(scope: &Scope, kind: Kind, name: &str, out: W) -> io::Result<Self> {
        Self::rolled(scope, kind, name, out, &mut system_dice)
    }

    pub(crate) fn rolled(scope: &Scope, kind: Kind, name: &str, mut out: W, dice: &mut Dice) -> io::Result<Self> {
        let header = Header {
            kind,
            library: scope.library,
            form: Form::Container,
            salt: roll(dice)?,
            prefix: roll(dice)?,
        };
        let (bytes, key) = header.seal(scope, name);
        out.write_all(&bytes)?;
        Ok(Self {
            out,
            chunks: Chunks::new(bytes, header.prefix, &key),
            number: 0,
            plain: Zeroizing::new(Vec::with_capacity(CHUNK)),
        })
    }

    fn send(&mut self, last: bool) -> io::Result<()> {
        self.out.write_all(&self.chunks.seal(self.number, last, &self.plain)?)?;
        self.plain.clear();
        Ok(())
    }

    /// Writes the last chunk and gives the output back. Flushing it to the disk is the caller's.
    pub fn finish(mut self) -> io::Result<W> {
        self.send(true)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for ContainerWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.plain.len() == CHUNK {
            let next = self.number.checked_add(1).ok_or(SealError::TooLarge)?;
            self.send(false)?;
            self.number = next;
        }
        let n = buf.len().min(CHUNK - self.plain.len());
        self.plain.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    /// Nothing: a chunk that is not full cannot be written before [`finish`](Self::finish).
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads a container as if it were the plain file: from anywhere, opening only the chunks asked for.
pub struct ContainerReader<R> {
    file: R,
    chunks: Chunks,
    len: u64,
    last: u32,
    at: u64,
    /// The chunk opened last, which is what a reader goes on with.
    held: Option<(u32, Zeroizing<Vec<u8>>)>,
}

impl<R: Read + Seek> ContainerReader<R> {
    /// Opens `file` as the file `name` of `scope`. Its last chunk is opened here, so that a file
    /// cut short is refused before anybody hears how long it is.
    pub fn open(scope: &Scope, kind: Kind, name: &str, mut file: R) -> io::Result<Self> {
        let size = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = [0; HEADER_LEN];
        if size < HEADER_LEN as u64 {
            return Err(SealError::NotThis.into());
        }
        file.read_exact(&mut bytes)?;
        let (header, key) = Header::open(&bytes, scope, kind, Form::Container, name)?;
        let len = plain_len(size)?;
        let mut reader = Self {
            file,
            chunks: Chunks::new(bytes, header.prefix, &key),
            len,
            last: (len.saturating_sub(1) / CHUNK as u64) as u32,
            at: 0,
            held: None,
        };
        reader.hold(reader.last)?;
        Ok(reader)
    }

    /// Length of the plain file.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn hold(&mut self, number: u32) -> io::Result<()> {
        if self.held.as_ref().is_some_and(|(n, _)| *n == number) {
            return Ok(());
        }
        let last = number == self.last;
        let plain = if last {
            (self.len - u64::from(number) * CHUNK as u64) as usize
        } else {
            CHUNK
        };
        let start = HEADER_LEN as u64 + u64::from(number) * (CHUNK + TAG) as u64;
        self.file.seek(SeekFrom::Start(start))?;
        let mut sealed = vec![0; plain + TAG];
        self.file.read_exact(&mut sealed)?;
        self.held = Some((number, self.chunks.open(number, last, &sealed)?));
        Ok(())
    }
}

/// The length of the content of a container of `size` bytes. Only opening it says that it is whole.
pub fn plain_len(size: u64) -> Result<u64> {
    let (last, tail) = shape(size.checked_sub(HEADER_LEN as u64).ok_or(SealError::NotThis)?)?;
    Ok(u64::from(last) * CHUNK as u64 + tail as u64)
}

/// The size of the container of a content of `len` bytes.
pub fn sealed_len(len: u64) -> u64 {
    HEADER_LEN as u64 + len + len.div_ceil(CHUNK as u64).max(1) * TAG as u64
}

/// The number of the last chunk and its plain length, for a file with `sealed` bytes of chunks.
/// Only one length of file belongs to each length of content.
fn shape(sealed: u64) -> Result<(u32, usize)> {
    let whole = (CHUNK + TAG) as u64;
    let last = sealed.div_ceil(whole).checked_sub(1).ok_or(SealError::Damaged)?;
    let tail = (sealed - last * whole) as usize;
    if tail < TAG || (tail == TAG && last > 0) {
        return Err(SealError::Damaged);
    }
    Ok((u32::try_from(last).map_err(|_| SealError::TooLarge)?, tail - TAG))
}

impl<R: Read + Seek> Read for ContainerReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.at >= self.len {
            return Ok(0);
        }
        let number = (self.at / CHUNK as u64) as u32;
        self.hold(number)?;
        let (_, plain) = self.held.as_ref().expect("held just now");
        let from = (self.at % CHUNK as u64) as usize;
        let n = buf.len().min(plain.len() - from);
        buf[..n].copy_from_slice(&plain[from..from + n]);
        self.at += n as u64;
        Ok(n)
    }
}

impl<R> Seek for ContainerReader<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "before the start of the file"))?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::vectors::{content, scope};

    const WHOLE: usize = CHUNK + TAG;

    fn sealed(kind: Kind, name: &str, plain: &[u8]) -> Vec<u8> {
        let mut w = ContainerWriter::create(&scope(), kind, name, Vec::new()).unwrap();
        w.write_all(plain).unwrap();
        w.finish().unwrap()
    }

    /// The content, or why it does not open.
    fn opened(name: &str, file: &[u8]) -> std::result::Result<Vec<u8>, SealError> {
        let mut plain = Vec::new();
        ContainerReader::open(&scope(), Kind::Original, name, Cursor::new(file))
            .and_then(|mut r| r.read_to_end(&mut plain))
            .map(|_| plain)
            .map_err(|e| *e.get_ref().and_then(|e| e.downcast_ref()).expect("a SealError"))
    }

    #[test]
    fn every_length_around_a_chunk_reads_back_and_has_one_length_on_the_disk() {
        for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK] {
            let plain = content(len);
            let file = sealed(Kind::Original, "a", &plain);
            assert_eq!(file.len(), HEADER_LEN + len + TAG * len.div_ceil(CHUNK).max(1), "{len}");
            assert!(opened("a", &file).unwrap() == plain, "{len}");
            assert_eq!(plain_len(file.len() as u64), Ok(len as u64));
        }
    }

    #[test]
    fn the_length_of_a_sealed_file_is_told_from_that_of_its_content() {
        for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1] {
            let file = sealed(Kind::Original, "a", &content(len));
            assert_eq!(sealed_len(len as u64), file.len() as u64, "{len}");
            assert_eq!(plain_len(sealed_len(len as u64)), Ok(len as u64), "{len}");
        }
    }

    #[test]
    fn a_range_reads_the_chunks_it_covers_and_no_others() {
        /// Counts what is read from the file.
        struct Counted(Cursor<Vec<u8>>, u64);
        impl Read for Counted {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(buf)?;
                self.1 += n as u64;
                Ok(n)
            }
        }
        impl Seek for Counted {
            fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
                self.0.seek(to)
            }
        }
        let plain = content(5 * CHUNK + 7);
        let file = Counted(Cursor::new(sealed(Kind::Original, "a", &plain)), 0);
        let mut r = ContainerReader::open(&scope(), Kind::Original, "a", file).unwrap();
        assert_eq!(r.len(), plain.len() as u64);
        assert_eq!(r.file.1, (HEADER_LEN + 7 + TAG) as u64);

        let from = 2 * CHUNK - 10;
        r.seek(SeekFrom::Start(from as u64)).unwrap();
        let mut got = vec![0; 20];
        r.read_exact(&mut got).unwrap();
        assert_eq!(got, plain[from..from + 20]);
        assert_eq!(r.file.1, (HEADER_LEN + 7 + TAG + 2 * WHOLE) as u64);

        assert_eq!(r.seek(SeekFrom::End(-3)).unwrap(), plain.len() as u64 - 3);
        got.clear();
        r.read_to_end(&mut got).unwrap();
        assert_eq!(got, plain[plain.len() - 3..]);
        assert!(r.seek(SeekFrom::Current(-(plain.len() as i64) - 1)).is_err());
    }

    #[test]
    fn a_changed_reordered_or_shortened_file_does_not_open() {
        let file = sealed(Kind::Original, "a", &content(3 * CHUNK + 5));
        let chunk = |n: usize| HEADER_LEN + n * WHOLE..HEADER_LEN + (n + 1) * WHOLE;

        let mut swapped = file.clone();
        swapped[chunk(0)].copy_from_slice(&file[chunk(1)]);
        swapped[chunk(1)].copy_from_slice(&file[chunk(0)]);
        let mut removed = file.clone();
        removed.drain(chunk(1));
        let mut repeated = file.clone();
        repeated.splice(chunk(1).start..chunk(1).start, file[chunk(1)].to_vec());
        for changed in [swapped, removed, repeated] {
            assert_eq!(opened("a", &changed), Err(SealError::Damaged));
        }
        // Cut off between two chunks, inside a chunk, inside a tag, and after the header.
        for len in [
            chunk(2).end,
            chunk(1).end,
            chunk(2).end - 1000,
            file.len() - 1,
            chunk(2).end + TAG,
            HEADER_LEN,
        ] {
            assert_eq!(opened("a", &file[..len]), Err(SealError::Damaged), "{len}");
        }
        for at in [HEADER_LEN, chunk(1).start + 9, file.len() - 1] {
            let mut flipped = file.clone();
            flipped[at] ^= 1;
            assert_eq!(opened("a", &flipped), Err(SealError::Damaged), "{at}");
        }
    }

    #[test]
    fn no_byte_of_the_header_can_be_changed() {
        let file = sealed(Kind::Original, "a", b"a photo");
        for at in 0..HEADER_LEN {
            let mut changed = file.clone();
            changed[at] ^= 1;
            let want = match at {
                6 => SealError::Version(1),
                25.. => SealError::Damaged,
                _ => SealError::NotThis,
            };
            assert_eq!(opened("a", &changed), Err(want), "byte {at}");
        }
        assert_eq!(opened("a", &file[..HEADER_LEN - 1]), Err(SealError::NotThis));
    }

    #[test]
    fn a_file_opens_only_under_its_own_name_and_as_its_own_kind() {
        let file = sealed(Kind::Original, "a", b"a photo");
        assert_eq!(opened("a", &file).unwrap(), b"a photo");
        assert_eq!(opened("b", &file), Err(SealError::Damaged));
        assert_eq!(opened("a", &sealed(Kind::Sidecar, "a", b"a photo")), Err(SealError::NotThis));
    }

    #[test]
    fn a_file_that_was_not_finished_does_not_open() {
        let mut w = ContainerWriter::create(&scope(), Kind::Original, "a", Vec::new()).unwrap();
        w.write_all(&content(2 * CHUNK + 1)).unwrap();
        assert_eq!(w.out.len(), HEADER_LEN + 2 * WHOLE);
        assert_eq!(opened("a", &w.out), Err(SealError::Damaged));
    }

    #[test]
    fn the_same_content_is_never_the_same_file_twice() {
        let (a, b) = (sealed(Kind::Original, "a", b"x"), sealed(Kind::Original, "a", b"x"));
        assert_ne!(a[25..48], b[25..48]);
        assert_ne!(a[HEADER_LEN..], b[HEADER_LEN..]);
    }
}
