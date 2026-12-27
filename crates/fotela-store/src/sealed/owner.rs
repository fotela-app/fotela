//! Which data directory may delete from the folder in the storage.
//!
//! A copy of a data directory still knows the storage its originals are in. Emptying its trash
//! would delete the photos of the library it was made from. So the folder has records, `owner/1`,
//! `owner/2` and so on, each made only where none is and naming a data directory by a word made at
//! random, which no backup has. The newest one says whose it is.

use super::Storage;
use crate::fsutil::{atomic_write, read_optional};
use crate::lock_state::LOCK_DIR;
use crate::s3::{CHECKS, Fault, Put};
use crate::{Result, StoreError};
use fotela_protocol::LibraryId;
use ring::rand::{SecureRandom, SystemRandom};
use std::io::{Cursor, Read};
use std::path::Path;

const OWN: &str = "originals_owner";
/// The folder of the records.
const OWNERS: &str = "owner";

/// The newest record: its number and the word in it. Before anybody's it is `(0, None)`.
pub(super) type Newest = (u64, Option<String>);

/// What is in the folder that a storage was made for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InFolder {
    /// Some data directory has it, or had it.
    pub has_owner: bool,
    /// The libraries whose originals are there.
    pub libraries: Vec<LibraryId>,
    /// The first name that is not fotela's.
    pub strange: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// This data directory.
    This,
    Another,
}

/// The word of the data directory at `root`, made now if it has none.
fn own_word(root: &Path, flush: bool) -> Result<String> {
    let path = root.join(LOCK_DIR).join(OWN);
    if let Some(found) = read_optional(&path)? {
        let word = String::from_utf8_lossy(&found).trim().to_owned();
        if word.len() == 32 {
            return Ok(word);
        }
    }
    let mut bytes = [0; 16];
    (SystemRandom::new().fill(&mut bytes)).map_err(|_| StoreError::Other("the system gives no random bytes".into()))?;
    let word = crate::s3::hex(&bytes);
    // Before the record that names it: one nobody knows would shut this directory out as well.
    atomic_write(&path, format!("{word}\n").as_bytes(), flush)?;
    Ok(word)
}

impl Storage {
    /// Looks at the folder and changes nothing, also for a data directory that is not there yet.
    /// Waits for the network.
    pub fn look(&self) -> Result<InFolder> {
        let names = self.client.list_top().map_err(|e| StoreError::Unreachable(e.to_string()))?;
        // The records are asked for by name, as a listing may be late.
        let mut found = InFolder {
            has_owner: self.newest()?.1.is_some(),
            ..Default::default()
        };
        for name in names {
            let folder = name.strip_suffix('/');
            match folder.map(LibraryId::parse) {
                Some(Ok(library)) => found.libraries.push(library),
                // What a check left that was killed says nothing about the folder.
                // Some programs make a folder by a file without a name in it.
                _ if name.is_empty() => {}
                _ if folder.is_some_and(|f| f == OWNERS || f.starts_with(CHECKS)) => {}
                _ => found.strange = found.strange.or(Some(name)),
            }
        }
        Ok(found)
    }

    /// Whose the folder is. In one that is nobody's yet, `claim` makes it this directory's.
    /// Waits for the network.
    pub(super) fn owner(&self, root: &Path, claim: bool, flush: bool) -> Result<Owner> {
        let word = own_word(root, flush)?;
        loop {
            let (number, owner) = self.newest()?;
            match owner {
                Some(owner) if owner == word => return Ok(Owner::This),
                None if claim => self.record(number + 1, &word)?,
                _ => return Ok(Owner::Another),
            }
        }
    }

    /// Makes the folder this directory's, whoever had it. Says whether it was somebody else's.
    /// Waits for the network.
    pub(super) fn take_over(&self, root: &Path, flush: bool) -> Result<bool> {
        let word = own_word(root, flush)?;
        let mut was_anothers = false;
        loop {
            let (number, owner) = self.newest()?;
            if owner.as_ref() == Some(&word) {
                return Ok(was_anothers);
            }
            was_anothers |= owner.is_some();
            self.record(number + 1, &word)?;
        }
    }

    /// Reads on from the newest record that was seen: they are never changed, and no listing is
    /// trusted, as some storages list late.
    fn newest(&self) -> Result<Newest> {
        let mut newest = self.newest_owner.lock().unwrap();
        loop {
            let name = format!("{OWNERS}/{}", newest.0 + 1);
            let mut text = String::new();
            match self.client.open_piece(&name, 0, Some(256)) {
                Ok(record) => (record.take(256).read_to_string(&mut text)).map_err(|e| StoreError::Unreachable(e.to_string()))?,
                Err(Fault::Missing) => return Ok(newest.clone()),
                Err(fault) => return Err(StoreError::Unreachable(fault.to_string())),
            };
            *newest = (newest.0 + 1, Some(text.trim().to_owned()));
        }
    }

    /// Makes record `number`. Whether it was made or somebody was faster, reading on tells.
    fn record(&self, number: u64, word: &str) -> Result<()> {
        let mut text = Cursor::new(format!("{word}\n"));
        match self.client.put_new(&format!("{OWNERS}/{number}"), &mut text) {
            Ok(Put::Made | Put::AlreadyThere) => Ok(()),
            Err(fault) => Err(StoreError::Unreachable(fault.to_string())),
        }
    }
}
