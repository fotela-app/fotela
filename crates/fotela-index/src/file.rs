//! The file an index lies in, and the key it is encrypted with, if it is.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rusqlite::{Connection, OpenFlags};
use zeroize::Zeroizing;

use crate::{IndexError, Result};

/// What an SQLite file that is not encrypted begins with.
const PLAIN: &[u8; 16] = b"SQLite format 3\0";

/// Where an index lies, and whether it is encrypted. There is no way to open one by its path
/// alone: plain SQLite is what a forgotten key would give, without an error.
#[derive(Clone)]
pub struct IndexFile {
    path: PathBuf,
    key: Option<Zeroizing<[u8; 32]>>,
}

impl IndexFile {
    pub fn plain(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            key: None,
        }
    }

    pub fn encrypted(path: impl Into<PathBuf>, key: Zeroizing<[u8; 32]>) -> Self {
        Self {
            path: path.into(),
            key: Some(key),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Another file beside this one, under the same key.
    pub fn with_extension(&self, extension: &str) -> Self {
        Self {
            path: self.path.with_extension(extension),
            key: self.key.clone(),
        }
    }

    /// The key as SQLite3 Multiple Ciphers reads it: these 32 bytes themselves, not a passphrase
    /// to stretch. Empty for a plain file.
    fn key_text(&self) -> Zeroizing<String> {
        use std::fmt::Write;
        let mut text = Zeroizing::new(String::with_capacity(4 + 64));
        if let Some(key) = &self.key {
            text.push_str("raw:");
            for byte in key.iter() {
                write!(text, "{byte:02x}").expect("a string takes everything");
            }
        }
        text
    }

    /// Opens the file. Its key, if it has one, is given before anything is read or written.
    pub(crate) fn connect(&self, flags: OpenFlags) -> Result<Connection> {
        if self.key.is_some() && !*HAS_CIPHER {
            return Err(IndexError::Other(
                "this build of fotela cannot encrypt a database, so it does not open an encrypted library".into(),
            ));
        }
        let conn = Connection::open_with_flags(for_sqlite(&self.path), flags)?;
        if self.key.is_some() {
            // An error of this statement could quote it, and with it the key.
            conn.pragma_update(None, "key", self.key_text().as_str())
                .map_err(|_| IndexError::Other("the index database does not take its key".into()))?;
        }
        Ok(conn)
    }

    /// Attaches `other`, which is under this file's key, as `fresh`.
    pub(crate) fn attach(&self, conn: &Connection, other: &Path) -> Result<()> {
        let path = for_sqlite(other);
        let path = path
            .to_str()
            .ok_or_else(|| IndexError::Other(format!("non-UTF-8 file name: {}", path.display())))?;
        conn.execute("ATTACH DATABASE ?1 AS fresh KEY ?2", [path, self.key_text().as_str()])?;
        Ok(())
    }

    /// Whether a file just made is what it should be. Asked before it has a row, since a plain
    /// file where there should be an encrypted one is an error nobody would see.
    pub(crate) fn check_sealed(&self) -> Result<()> {
        if self.key.is_none() {
            return Ok(());
        }
        let mut head = [0; PLAIN.len()];
        let read = std::fs::File::open(&self.path).and_then(|mut f| f.read_exact(&mut head));
        match read {
            Ok(()) if &head != PLAIN => Ok(()),
            _ => Err(IndexError::Other(format!("{} was not encrypted", self.path.display()))),
        }
    }
}

/// Whether the SQLite in this build can encrypt. Plain SQLite takes a key without a word and
/// writes in the clear. Asked of a database of its own: any question to an encrypted one that has
/// no key yet reads it, and fails.
static HAS_CIPHER: LazyLock<bool> = LazyLock::new(|| {
    let asked = Connection::open_in_memory().and_then(|conn| {
        conn.query_row("SELECT sqlite3mc_version()", [], |_| Ok(()))?;
        conn.query_row("PRAGMA cipher", [], |r| r.get::<_, String>(0))
    });
    asked.is_ok_and(|cipher| cipher == "chacha20")
});

/// The path SQLite is given for a database file.
///
/// SQLite calls Windows itself, and Windows refuses an ordinary path longer
/// than 260 characters; the standard library, which the rest of fotela goes
/// through, does not have that limit. So on Windows the folder is resolved to
/// its `\\?\` form, which has no limit and which SQLite passes on as written.
/// The folder must exist, as it does wherever an index is opened or created;
/// if it cannot be resolved the path is used as given and SQLite reports it.
pub fn for_sqlite(path: &Path) -> PathBuf {
    #[cfg(windows)]
    if let (Some(dir), Some(name)) = (path.parent(), path.file_name())
        && let Ok(dir) = std::fs::canonicalize(dir)
    {
        return dir.join(name);
    }
    path.to_owned()
}
