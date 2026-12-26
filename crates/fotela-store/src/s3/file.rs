//! A file in the storage, read from anywhere as if it lay on a disk.

use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::sync::Arc;

use super::{Client, Fault, Reader, Result};

/// What is asked for first: enough for the head of a file and for all of a small one. It is read
/// to its end, so that its connection can be used again.
const FIRST: u64 = 64 << 10;
/// Going on by no more than this reads on; further than this, or back, asks anew.
const NEAR: u64 = 1 << 20;

pub(crate) struct RemoteFile {
    client: Arc<Client>,
    name: String,
    len: u64,
    at: u64,
    /// The answer that is being read, and where in the file it stands.
    open: Option<(Reader, u64)>,
}

/// The fault as an error of reading. [`fault_in`] finds it again.
fn read_error(fault: Fault) -> io::Error {
    match fault {
        Fault::Missing => io::Error::new(ErrorKind::NotFound, fault),
        fault => io::Error::other(fault),
    }
}

/// The storage's fault behind an error of reading. None when the file is damaged or not there.
pub(crate) fn fault_in(error: &io::Error) -> Option<&Fault> {
    let fault = error.get_ref()?.downcast_ref::<Fault>()?;
    (!matches!(fault, Fault::Missing)).then_some(fault)
}

impl RemoteFile {
    pub fn open(client: Arc<Client>, name: String) -> Result<Self> {
        let first = client.open_piece(&name, 0, Some(FIRST))?;
        Ok(Self {
            client,
            name,
            len: first.len(),
            at: 0,
            open: Some((first, 0)),
        })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    /// Has the open answer stand at `at`, asking for another when it does not or cannot. Whether it
    /// is another.
    fn stand(&mut self) -> io::Result<bool> {
        if let Some((reader, there)) = &mut self.open
            && let Some(ahead) = self.at.checked_sub(*there)
            && ahead <= NEAR
            && ahead < reader.left()
        {
            let skipped = io::copy(&mut reader.by_ref().take(ahead), &mut io::sink());
            if skipped.is_ok_and(|n| n == ahead) {
                *there = self.at;
                return Ok(false);
            }
        }
        self.open = None;
        let reader = self.client.open_piece(&self.name, self.at, None).map_err(read_error)?;
        if reader.len() != self.len {
            let changed = Fault::Strange("a file has another length than before".into());
            return Err(read_error(changed));
        }
        self.open = Some((reader, self.at));
        Ok(true)
    }
}

impl Read for RemoteFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.at >= self.len {
            return Ok(0);
        }
        loop {
            let fresh = self.stand()?;
            let (reader, there) = self.open.as_mut().expect("it stands");
            match reader.read(buf) {
                Ok(n) => {
                    *there += n as u64;
                    self.at += n as u64;
                    return Ok(n);
                }
                // One that was open for long may have been closed there: a video that was paused.
                Err(_) if !fresh => self.open = None,
                Err(e) => {
                    self.open = None;
                    return Err(read_error(Fault::Unreachable(e.to_string())));
                }
            }
        }
    }
}

impl Seek for RemoteFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "before the start of the file"))?;
        Ok(self.at)
    }
}
