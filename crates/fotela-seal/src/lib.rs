//! The encrypted mode's format (`docs/reference/encrypted-format.md`): sealed files, their names
//! and the keyring. Version 0, which no cryptographer has reviewed. No IO of its own.

mod container;
mod header;
mod keyring;
mod keys;
mod records;
#[cfg(test)]
mod vectors;

pub use container::{ContainerReader, ContainerWriter, plain_len, sealed_len};
pub use header::{HEADER_LEN, Kind, is_container};
pub use keyring::{Cost, Keyring, Passphrase, RecoveryCode, Typed, WeakPassphrase};
pub use keys::{LibraryKey, MasterKey, Scope, SystemKey};
pub use records::{Next, RECORD_HEAD, RECORD_OVERHEAD, Records};

/// The version in every header and in the keyring. 1 is for the format that was reviewed.
pub const VERSION: u8 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// Not a sealed file, or one of another kind, library or form.
    #[error("not the sealed file that was expected")]
    NotThis,
    #[error("sealed in version {0} of the format, which this fotela does not read")]
    Version(u8),
    /// It does not open: damaged, changed, cut short, or under another file's name.
    #[error("the sealed file is damaged, or is not the file its name says")]
    Damaged,
    #[error("the keyring is damaged")]
    Keyring,
    #[error("the passphrase or the recovery code is wrong")]
    WrongPassphrase,
    #[error("the system gave no random numbers")]
    Random,
    #[error("too large for the format")]
    TooLarge,
}

pub type Result<T> = std::result::Result<T, SealError>;

impl From<SealError> for std::io::Error {
    fn from(e: SealError) -> Self {
        Self::new(std::io::ErrorKind::InvalidData, e)
    }
}

/// Where salts, nonces and keys come from: the operating system, or a fixed row for the vectors.
type Dice<'a> = dyn FnMut(&mut [u8]) -> Result<()> + 'a;

fn system_dice(out: &mut [u8]) -> Result<()> {
    getrandom::fill(out).map_err(|_| SealError::Random)
}

fn roll<const N: usize>(dice: &mut Dice) -> Result<[u8; N]> {
    let mut out = [0; N];
    dice(&mut out)?;
    Ok(out)
}
