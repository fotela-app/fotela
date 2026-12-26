//! The 64 bytes every sealed file begins with (A.2).

use crate::keys::{Scope, Secret, header_check};
use crate::{Result, SealError, VERSION};

pub const HEADER_LEN: usize = 64;
/// Where the key's check begins; everything before it is checked.
const CHECK: usize = 48;
const MAGIC: &[u8; 6] = b"FOTELA";

/// What a sealed file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Original = 1,
    Sidecar = 2,
    Derived = 3,
    Document = 4,
    Segment = 5,
    Upload = 6,
    Vectors = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Form {
    Records = 0,
    Container = 20,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub kind: Kind,
    pub library: [u8; 16],
    pub form: Form,
    pub salt: [u8; 16],
    pub prefix: [u8; 7],
}

/// Whether a file that begins with `start` is a container by its own account, and no file of
/// records: opening it is what tells for sure.
pub fn is_container(start: &[u8]) -> bool {
    start.starts_with(MAGIC) && start.get(24) == Some(&(Form::Container as u8))
}

impl Header {
    /// The header of the file `name`, and the key that seals the file.
    pub fn seal(&self, scope: &Scope, name: &str) -> ([u8; HEADER_LEN], Secret) {
        let key = scope.file_key(&self.salt, self.kind, name);
        let mut out = self.bytes();
        let check = header_check(&key, &out[..CHECK]);
        out[CHECK..].copy_from_slice(&check);
        (out, key)
    }

    fn bytes(&self) -> [u8; HEADER_LEN] {
        let mut out = [0; HEADER_LEN];
        out[..6].copy_from_slice(MAGIC);
        out[6] = VERSION;
        out[7] = self.kind as u8;
        out[8..24].copy_from_slice(&self.library);
        out[24] = self.form as u8;
        out[25..41].copy_from_slice(&self.salt);
        out[41..48].copy_from_slice(&self.prefix);
        out
    }

    /// Reads the header of the file `name`: one this version writes for that library, kind and
    /// form, under this key and this name. So a wrong key is known before a chunk or a record is
    /// read, and never looks like the torn end of a file.
    pub fn open(bytes: &[u8; HEADER_LEN], scope: &Scope, kind: Kind, form: Form, name: &str) -> Result<(Self, Secret)> {
        if &bytes[..6] != MAGIC {
            return Err(SealError::NotThis);
        }
        if bytes[6] != VERSION {
            return Err(SealError::Version(bytes[6]));
        }
        let header = Self {
            kind,
            library: scope.library,
            form,
            salt: bytes[25..41].try_into().expect("16 bytes"),
            prefix: bytes[41..48].try_into().expect("7 bytes"),
        };
        // Every byte before the check is a given one, or the salt and the prefix.
        if header.bytes()[..CHECK] != bytes[..CHECK] || (form == Form::Records && header.prefix != [0; 7]) {
            return Err(SealError::NotThis);
        }
        let (sealed, key) = header.seal(scope, name);
        // The check is no secret, so comparing it takes no care about time.
        if sealed != *bytes {
            return Err(SealError::Damaged);
        }
        Ok((header, key))
    }
}
