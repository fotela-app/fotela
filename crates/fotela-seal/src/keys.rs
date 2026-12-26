//! Keys and names (A.1).

use fotela_protocol::ids::{AssetId, LibraryId, ulid_value};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::header::Kind;
use crate::{Dice, Result, roll, system_dice};

/// 32 bytes that are wiped when dropped and never printed.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub(crate) struct Secret(pub(crate) [u8; 32]);

fn derive(context: &str, material: &[&[u8]]) -> Secret {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    for part in material {
        hasher.update(part);
    }
    let mut hash = hasher.finalize();
    let key = Secret(*hash.as_bytes());
    hash.zeroize();
    hasher.zeroize();
    key
}

/// The header's last 16 bytes: made from the file's key, so that only that key and name fit it.
pub(crate) fn header_check(file_key: &Secret, header: &[u8]) -> [u8; 16] {
    let check = derive("fotela v1 header check", &[&file_key.0, header]);
    check.0[..16].try_into().expect("16 bytes")
}

macro_rules! root_key {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone)]
        pub struct $name(pub(crate) Secret);

        impl $name {
            pub fn random() -> Result<Self> {
                Self::rolled(&mut system_dice)
            }
            pub(crate) fn rolled(dice: &mut Dice) -> Result<Self> {
                Ok(Self(Secret(roll(dice)?)))
            }
        }
    };
}

root_key!(
    /// Seals the other keys in the keyring, and nothing else. One for a data directory.
    MasterKey
);
root_key!(
    /// For the files that belong to no library, and the database.
    SystemKey
);
root_key!(
    /// For one library's files.
    LibraryKey
);

impl SystemKey {
    /// The key of `index.db`.
    pub fn database_key(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(derive("fotela v1 index db", &[&self.0.0]).0)
    }
}

/// Whose files these are, with the key they are sealed under: one library, or no library.
#[derive(Clone)]
pub struct Scope {
    pub(crate) library: [u8; 16],
    key: Secret,
}

impl std::fmt::Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scope")
    }
}

impl Scope {
    pub fn library(id: &LibraryId, key: &LibraryKey) -> Self {
        let id = ulid_value(id.as_str()).expect("a LibraryId is a ULID");
        Self {
            library: id.to_be_bytes(),
            key: key.0.clone(),
        }
    }

    pub fn system(key: &SystemKey) -> Self {
        Self {
            library: [0; 16],
            key: key.0.clone(),
        }
    }

    pub(crate) fn file_key(&self, salt: &[u8; 16], kind: Kind, name: &str) -> Secret {
        let place = blake3::Hasher::new().update(&[kind as u8]).update(name.as_bytes()).finalize();
        derive("fotela v1 file key", &[&self.key.0, salt, place.as_bytes()])
    }

    /// The name of an original with this content, in a library that purged it `purged` times before.
    pub fn blob_id(&self, content_hash: &[u8; 32], purged: u32) -> String {
        self.name("fotela v1 blob name", &[content_hash, &purged.to_be_bytes()])
    }

    /// The name of what was derived from this content: a thumbnail, its faces.
    pub fn derived_id(&self, content_hash: &[u8; 32], derived_kind: &str) -> String {
        self.name("fotela v1 derived name", &[content_hash, derived_kind.as_bytes()])
    }

    /// The name of the sidecar of an asset in an external library, whose original has no `blob_id`.
    pub fn external_sidecar_id(&self, asset: &AssetId) -> String {
        let id = ulid_value(asset.as_str()).expect("an AssetId is a ULID");
        self.name("fotela v1 external sidecar name", &[&id.to_be_bytes()])
    }

    fn name(&self, context: &str, of: &[&[u8]]) -> String {
        let key = derive(context, &[&self.key.0]);
        let mut hasher = blake3::Hasher::new_keyed(&key.0);
        for part in of {
            hasher.update(part);
        }
        hasher.finalize().to_hex().to_string()
    }
}
