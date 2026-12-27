//! The keys of an encrypted data directory that was unlocked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use fotela_protocol::LibraryId;
use fotela_seal::{Cost, Keyring, MasterKey, Passphrase, RecoveryCode, Scope, SealError, Typed};

use zeroize::Zeroizing;

use super::seal_err;
use crate::fsutil::{atomic_write_private, read_optional};
use crate::{Result, StoreError};

/// The keyring's place in the data directory.
pub const KEYRING: &str = "keys/keyring";

/// An unlocked keyring. A clone is the same one: every store on a data directory has to have it,
/// so that a library one of them made can be read by the others.
#[derive(Clone)]
pub struct Keys(Arc<Inner>);

struct Inner {
    path: PathBuf,
    master: MasterKey,
    ring: Mutex<Keyring>,
    system: Scope,
    database: Zeroizing<[u8; 32]>,
    libraries: RwLock<HashMap<LibraryId, Scope>>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys")
    }
}

impl Keys {
    /// Writes a new keyring into the data directory `root`. One that is there is never replaced.
    pub fn create(root: &Path, passphrase: &Passphrase, recovery: &RecoveryCode, cost: Cost) -> Result<Self> {
        let path = root.join(KEYRING);
        if path.symlink_metadata().is_ok() {
            return Err(StoreError::Other(format!("{} is there already", path.display())));
        }
        let (ring, master) = Keyring::create(passphrase, recovery, cost).map_err(seal_err(&path))?;
        atomic_write_private(&path, &ring.to_bytes(), true)?;
        Self::opened(path, ring, master)
    }

    /// Opens the keyring of the data directory `root`.
    pub fn unlock(root: &Path, passphrase: &Typed) -> Result<Self> {
        Self::open_with(root, |ring| ring.unlock(passphrase))
    }

    /// The same with the recovery code, for setting another passphrase.
    pub fn recover(root: &Path, code: &Typed) -> Result<Self> {
        Self::open_with(root, |ring| ring.recover(code))
    }

    /// Opens `keyring`, which a backup holds, for the data directory that is to be restored into
    /// `root`. Nothing is written until [`Keys::save`].
    pub fn restored(root: &Path, keyring: &[u8], typed: &Typed, recovery: bool) -> Result<Self> {
        Self::open_bytes(root.join(KEYRING), keyring, |ring| match recovery {
            true => ring.recover(typed),
            false => ring.unlock(typed),
        })
    }

    /// The same keys for a copy of the data directory at `root`: it opens with the passphrase of
    /// this one. Nothing is written until [`Keys::save`].
    pub fn for_copy(&self, root: &Path) -> Result<Self> {
        let ring = self.0.ring.lock().unwrap().clone();
        Self::opened(root.join(KEYRING), ring, self.0.master.clone())
    }

    /// Writes the keyring to its place.
    pub fn save(&self) -> Result<()> {
        atomic_write_private(&self.0.path, &self.to_bytes(), true)
    }

    pub(super) fn to_bytes(&self) -> Vec<u8> {
        self.0.ring.lock().unwrap().to_bytes()
    }

    fn open_with(root: &Path, open: impl FnOnce(&Keyring) -> fotela_seal::Result<MasterKey>) -> Result<Self> {
        let path = root.join(KEYRING);
        let bytes = read_optional(&path)?.ok_or_else(|| StoreError::Other(format!("{} is missing", path.display())))?;
        Self::open_bytes(path, &bytes, open)
    }

    fn open_bytes(path: PathBuf, bytes: &[u8], open: impl FnOnce(&Keyring) -> fotela_seal::Result<MasterKey>) -> Result<Self> {
        let ring = Keyring::parse(bytes).map_err(seal_err(&path))?;
        let master = open(&ring).map_err(|e| match e {
            SealError::WrongPassphrase => StoreError::WrongPassphrase,
            e => seal_err(&path)(e),
        })?;
        Self::opened(path, ring, master)
    }

    /// Replaces the passphrase. Nothing but the keyring is written, whole and in one step.
    pub fn set_passphrase(&self, new: &Passphrase) -> Result<()> {
        self.change(true, |ring| ring.set_passphrase(&self.0.master, new))
    }

    fn change(&self, flush: bool, change: impl FnOnce(&mut Keyring) -> fotela_seal::Result<()>) -> Result<()> {
        let mut ring = self.0.ring.lock().unwrap();
        let mut changed = ring.clone();
        change(&mut changed).map_err(seal_err(&self.0.path))?;
        atomic_write_private(&self.0.path, &changed.to_bytes(), flush)?;
        *ring = changed;
        Ok(())
    }

    fn opened(path: PathBuf, ring: Keyring, master: MasterKey) -> Result<Self> {
        let system = ring.system_key(&master).map_err(seal_err(&path))?;
        Ok(Self(Arc::new(Inner {
            path,
            master,
            ring: Mutex::new(ring),
            database: system.database_key(),
            system: Scope::system(&system),
            libraries: RwLock::default(),
        })))
    }

    /// For the files that belong to no library.
    pub fn system(&self) -> &Scope {
        &self.0.system
    }

    /// The key of `index.db`.
    pub fn database_key(&self) -> Zeroizing<[u8; 32]> {
        self.0.database.clone()
    }

    pub(super) fn library(&self, id: &LibraryId) -> Result<Scope> {
        if let Some(scope) = self.0.libraries.read().unwrap().get(id) {
            return Ok(scope.clone());
        }
        let ring = self.0.ring.lock().unwrap();
        let key = ring.library_key(&self.0.master, id).map_err(seal_err(&self.0.path))?;
        let key = key.ok_or_else(|| StoreError::Other(format!("the keyring has no key for library {id}")))?;
        let scope = Scope::library(id, &key);
        self.0.libraries.write().unwrap().insert(id.clone(), scope.clone());
        Ok(scope)
    }

    /// Makes the key of a new library, and writes it down before anything is sealed under it.
    pub(super) fn add(&self, id: &LibraryId, flush: bool) -> Result<()> {
        self.change(flush, |ring| ring.add_library(&self.0.master, id).map(|_| ()))
    }
}
