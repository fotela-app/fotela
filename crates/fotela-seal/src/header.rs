//! The 64 bytes every sealed file begins with (A.2).

use crate::keys::Scope;
use crate::{Result, SealError, VERSION};

pub const HEADER_LEN: usize = 64;
const MAGIC: &[u8; 6] = b"FOTELA";

/// What a sealed file is. 7 is kept for the vector table, whose form is not fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Original = 1,
    Sidecar = 2,
    Derived = 3,
    Document = 4,
    Segment = 5,
    Upload = 6,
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

impl Header {
    pub fn bytes(&self) -> [u8; HEADER_LEN] {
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

    /// The header in `bytes`, if it is one this version writes for that library, kind and form.
    pub fn expect(bytes: &[u8; HEADER_LEN], scope: &Scope, kind: Kind, form: Form) -> Result<Self> {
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
        // Every other byte is a given one, the reserved zeros too.
        if header.bytes() != *bytes || (form == Form::Records && header.prefix != [0; 7]) {
            return Err(SealError::NotThis);
        }
        Ok(header)
    }
}
