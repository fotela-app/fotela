//! The keyring: every key, sealed under another (A.5).

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use fotela_protocol::ids::{LibraryId, ulid_string, ulid_value};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::keys::{LibraryKey, MasterKey, Secret, SystemKey};
use crate::{Dice, Result, SealError, VERSION, roll, system_dice};

/// What it takes to try one passphrase. The keyring says it, so it is opened as it was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    m_kib: u32,
    t: u32,
}

impl Cost {
    pub const REAL: Self = Self { m_kib: 64 * 1024, t: 3 };
    /// No protection at all: for tests, which open an encrypted data directory many times over.
    pub const NONE: Self = Self { m_kib: 8, t: 1 };
}

/// What a keyring may ask for at most, so that a damaged one does not take the whole memory.
const MAX_M_KIB: u32 = 1024 * 1024;
const MAX_PASSES: u32 = 16;
/// Of a passphrase that a person chose.
const LEAST: usize = 16;

/// `keys/keyring`. It holds no secret in the clear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keyring {
    v: u8,
    passphrase: Locked,
    recovery: Locked,
    system: Sealed,
    libraries: Vec<LibraryEntry>,
}

/// The master key under something a person knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Locked {
    kdf: Kdf,
    m_kib: u32,
    t: u32,
    p: u32,
    salt: Hex<16>,
    nonce: Hex<24>,
    sealed: Hex<48>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kdf {
    Argon2id,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    nonce: Hex<24>,
    sealed: Hex<48>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LibraryEntry {
    library_id: LibraryId,
    nonce: Hex<24>,
    sealed: Hex<48>,
}

/// Why a passphrase that a person chose is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WeakPassphrase {
    #[error("a passphrase needs at least {LEAST} characters")]
    Short,
    #[error("a passphrase can hold only the letters, digits and signs of an English keyboard")]
    Characters,
}

/// Something typed to open the keyring, as it goes into Argon2id.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Typed(String);

impl Typed {
    /// One line of input: a code that fotela made, however it was typed, or a person's own words.
    pub fn new(line: &str) -> Self {
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        Self(as_code(line).unwrap_or_else(|| line.to_owned()))
    }

    /// As a new passphrase, if it may be one. What opens an existing keyring is not asked.
    pub fn new_passphrase(self) -> std::result::Result<Passphrase, WeakPassphrase> {
        if !self.0.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(WeakPassphrase::Characters);
        }
        if self.0.len() < LEAST {
            return Err(WeakPassphrase::Short);
        }
        Ok(Passphrase(self))
    }
}

/// A passphrase that may be set: one that [`Typed::new_passphrase`] took.
#[derive(Clone)]
pub struct Passphrase(Typed);

/// The 26 capitals of a code, whatever its case, hyphens and spaces.
fn as_code(line: &str) -> Option<String> {
    let mut code: String = line
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    if ulid_value(&code).is_some() {
        return Some(code);
    }
    code.zeroize();
    None
}

/// 128 random bits for a person to write down.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct RecoveryCode(String);

impl RecoveryCode {
    pub fn random() -> Result<Self> {
        Self::rolled(&mut system_dice)
    }

    pub(crate) fn rolled(dice: &mut Dice) -> Result<Self> {
        Ok(Self(ulid_string(u128::from_be_bytes(roll(dice)?))))
    }

    /// For showing it, once: `XXXXX-XXXXX-XXXXX-XXXXX-XXXXXX`.
    pub fn grouped(&self) -> Zeroizing<String> {
        let c = &self.0;
        Zeroizing::new([&c[..5], &c[5..10], &c[10..15], &c[15..20], &c[20..]].join("-"))
    }

    pub fn typed(&self) -> Typed {
        Typed(self.0.clone())
    }
}

impl Keyring {
    /// A new keyring with new keys, opened by `passphrase` or by `recovery`.
    pub fn create(passphrase: &Passphrase, recovery: &RecoveryCode, cost: Cost) -> Result<(Self, MasterKey)> {
        Self::rolled(passphrase, recovery, cost, &mut system_dice)
    }

    pub(crate) fn rolled(
        passphrase: &Passphrase,
        recovery: &RecoveryCode,
        cost: Cost,
        dice: &mut Dice,
    ) -> Result<(Self, MasterKey)> {
        let master = MasterKey::rolled(dice)?;
        let system = SystemKey::rolled(dice)?;
        let ring = Self {
            v: VERSION,
            passphrase: Locked::seal(&master, &passphrase.0, "/passphrase", cost, dice)?,
            recovery: Locked::seal(&master, &recovery.typed(), "/recovery", cost, dice)?,
            system: Sealed::seal(&master.0, &system.0, "/system", dice)?,
            libraries: Vec::new(),
        };
        Ok((ring, master))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Version {
            v: u8,
        }
        let version: Version = serde_json::from_slice(bytes).map_err(|_| SealError::Keyring)?;
        if version.v != VERSION {
            return Err(SealError::Version(version.v));
        }
        serde_json::from_slice(bytes).map_err(|_| SealError::Keyring)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("plain data");
        out.push(b'\n');
        out
    }

    pub fn unlock(&self, passphrase: &Typed) -> Result<MasterKey> {
        self.passphrase.open(passphrase, "/passphrase")
    }

    pub fn recover(&self, code: &Typed) -> Result<MasterKey> {
        self.recovery.open(code, "/recovery")
    }

    /// Replaces the passphrase and nothing else.
    pub fn set_passphrase(&mut self, master: &MasterKey, new: &Passphrase) -> Result<()> {
        // The key has to be this keyring's, or the new passphrase would open nothing.
        self.system_key(master)?;
        self.passphrase = Locked::seal(master, &new.0, "/passphrase", Cost::REAL, &mut system_dice)?;
        Ok(())
    }

    pub fn system_key(&self, master: &MasterKey) -> Result<SystemKey> {
        let key = open(&master.0, &self.system.nonce, &self.system.sealed, "/system");
        key.map(SystemKey).ok_or(SealError::Keyring)
    }

    /// `None` when the keyring has no such library.
    pub fn library_key(&self, master: &MasterKey, id: &LibraryId) -> Result<Option<LibraryKey>> {
        let Some(entry) = self.libraries.iter().find(|l| l.library_id == *id) else {
            return Ok(None);
        };
        let key = open(&master.0, &entry.nonce, &entry.sealed, &library_role(id));
        key.map(|k| Some(LibraryKey(k))).ok_or(SealError::Keyring)
    }

    /// Makes the key of a new library. One that has a key keeps it. Never for a library that has
    /// files already: its key is lost then, and a new one opens none of them.
    pub fn add_library(&mut self, master: &MasterKey, id: &LibraryId) -> Result<LibraryKey> {
        self.add_rolled(master, id, &mut system_dice)
    }

    pub(crate) fn add_rolled(&mut self, master: &MasterKey, id: &LibraryId, dice: &mut Dice) -> Result<LibraryKey> {
        self.system_key(master)?;
        if let Some(key) = self.library_key(master, id)? {
            return Ok(key);
        }
        let key = LibraryKey::rolled(dice)?;
        let Sealed { nonce, sealed } = Sealed::seal(&master.0, &key.0, &library_role(id), dice)?;
        self.libraries.push(LibraryEntry {
            library_id: id.clone(),
            nonce,
            sealed,
        });
        Ok(key)
    }
}

fn library_role(id: &LibraryId) -> String {
    format!("/library/{id}")
}

impl Locked {
    fn seal(master: &MasterKey, typed: &Typed, role: &str, cost: Cost, dice: &mut Dice) -> Result<Self> {
        let salt = Hex(roll(dice)?);
        let under = stretch(typed, &salt, cost.m_kib, cost.t, 1)?;
        let Sealed { nonce, sealed } = Sealed::seal(&under, &master.0, role, dice)?;
        Ok(Self {
            kdf: Kdf::Argon2id,
            m_kib: cost.m_kib,
            t: cost.t,
            p: 1,
            salt,
            nonce,
            sealed,
        })
    }

    fn open(&self, typed: &Typed, role: &str) -> Result<MasterKey> {
        let under = stretch(typed, &self.salt, self.m_kib, self.t, self.p)?;
        let key = open(&under, &self.nonce, &self.sealed, role);
        key.map(MasterKey).ok_or(SealError::WrongPassphrase)
    }
}

fn stretch(typed: &Typed, salt: &Hex<16>, m_kib: u32, t: u32, p: u32) -> Result<Secret> {
    if m_kib > MAX_M_KIB || t > MAX_PASSES {
        return Err(SealError::Keyring);
    }
    let params = Params::new(m_kib, t, p, Some(32)).map_err(|_| SealError::Keyring)?;
    let mut out = Secret([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(typed.0.as_bytes(), &salt.0, &mut out.0)
        .map_err(|_| SealError::Keyring)?;
    Ok(out)
}

fn aad(role: &str) -> Vec<u8> {
    [b"fotela v1 keyring", role.as_bytes()].concat()
}

impl Sealed {
    fn seal(under: &Secret, key: &Secret, role: &str, dice: &mut Dice) -> Result<Self> {
        let nonce = Hex(roll(dice)?);
        let payload = Payload {
            msg: &key.0,
            aad: &aad(role),
        };
        let sealed = XChaCha20Poly1305::new(&under.0.into())
            .encrypt(&nonce.0.into(), payload)
            .expect("32 bytes are not too many");
        Ok(Self {
            nonce,
            sealed: Hex(sealed.try_into().expect("32 bytes and a tag")),
        })
    }
}

fn open(under: &Secret, nonce: &Hex<24>, sealed: &Hex<48>, role: &str) -> Option<Secret> {
    let payload = Payload {
        msg: &sealed.0,
        aad: &aad(role),
    };
    let key = XChaCha20Poly1305::new(&under.0.into())
        .decrypt(&nonce.0.into(), payload)
        .ok()?;
    Some(Secret(Zeroizing::new(key)[..].try_into().ok()?))
}

/// Bytes written as lowercase hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Hex<const N: usize>([u8; N]);

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl<const N: usize> From<Hex<N>> for String {
    fn from(h: Hex<N>) -> Self {
        hex(&h.0)
    }
}

impl<const N: usize> TryFrom<String> for Hex<N> {
    type Error = &'static str;

    fn try_from(s: String) -> std::result::Result<Self, Self::Error> {
        let digit = |c: u8| match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            _ => Err("not lowercase hexadecimal"),
        };
        if s.len() != 2 * N {
            return Err("not the right length");
        }
        let mut out = [0; N];
        for (byte, pair) in out.iter_mut().zip(s.as_bytes().as_chunks::<2>().0) {
            *byte = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Ok(Self(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vectors::library_id;

    const OWN: &str = "nine green bicycles sing";

    fn own(words: &str) -> Passphrase {
        Typed::new(words).new_passphrase().unwrap()
    }

    fn ring() -> (Keyring, MasterKey, RecoveryCode) {
        let code = RecoveryCode::random().unwrap();
        let (mut ring, master) = Keyring::create(&own(OWN), &code, Cost::NONE).unwrap();
        ring.add_library(&master, &library_id()).unwrap();
        (ring, master, code)
    }

    #[test]
    fn the_passphrase_and_the_recovery_code_open_the_same_keys_and_nothing_else_does() {
        let (ring, master, code) = ring();
        let ring = Keyring::parse(&ring.to_bytes()).unwrap();
        for opened in [ring.unlock(&Typed::new(OWN)), ring.recover(&Typed::new(&code.grouped()))] {
            let opened = opened.unwrap();
            assert_eq!(opened.0.0, master.0.0);
            let (a, b) = (ring.system_key(&opened).unwrap(), ring.system_key(&master).unwrap());
            assert_eq!(a.database_key(), b.database_key());
            assert!(ring.library_key(&opened, &library_id()).unwrap().is_some());
        }
        let wrong = SealError::WrongPassphrase;
        assert_eq!(ring.unlock(&Typed::new("nine green bicycles sinG")).err(), Some(wrong));
        assert_eq!(ring.unlock(&code.typed()).err(), Some(wrong), "the code is no passphrase");
        assert_eq!(ring.recover(&Typed::new(OWN)).err(), Some(wrong));
        assert_eq!(ring.system_key(&MasterKey::random().unwrap()).err(), Some(SealError::Keyring));
    }

    #[test]
    fn a_new_passphrase_changes_its_own_entry_and_no_key() {
        let (mut ring, master, code) = ring();
        let before = ring.clone();
        ring.set_passphrase(&master, &own("another one, just as long")).unwrap();
        assert_ne!(ring.passphrase, before.passphrase);
        assert_eq!(
            Keyring {
                passphrase: before.passphrase.clone(),
                ..ring.clone()
            },
            before
        );
        assert!(ring.unlock(&Typed::new(OWN)).is_err());
        assert_eq!(ring.unlock(&Typed::new("another one, just as long")).unwrap().0.0, master.0.0);
        assert_eq!(ring.recover(&code.typed()).unwrap().0.0, master.0.0);

        let kept = ring.clone();
        let stranger = MasterKey::random().unwrap();
        assert!(ring.set_passphrase(&stranger, &own(OWN)).is_err());
        assert_eq!(ring, kept);
    }

    #[test]
    fn no_entry_takes_the_place_of_another() {
        let (mut ring, master, _) = ring();
        let other = LibraryId::from_u128(9);
        ring.add_library(&master, &other).unwrap();
        let mut swapped = ring.clone();
        swapped.libraries[0].library_id = other.clone();
        swapped.libraries[1].library_id = library_id();
        assert_eq!(swapped.library_key(&master, &other).err(), Some(SealError::Keyring));

        let mut swapped = ring.clone();
        swapped.system = Sealed {
            nonce: ring.libraries[0].nonce.clone(),
            sealed: ring.libraries[0].sealed.clone(),
        };
        assert_eq!(swapped.system_key(&master).err(), Some(SealError::Keyring));

        let mut swapped = ring.clone();
        swapped.recovery = ring.passphrase.clone();
        assert!(swapped.recover(&Typed::new(OWN)).is_err());
    }

    #[test]
    fn a_library_keeps_its_key_when_it_is_added_again() {
        let (mut ring, master, _) = ring();
        let before = ring.clone();
        let key = ring.add_library(&master, &library_id()).unwrap();
        assert_eq!(key.0.0, ring.library_key(&master, &library_id()).unwrap().unwrap().0.0);
        assert_eq!(ring, before);
        assert!(ring.library_key(&master, &LibraryId::from_u128(9)).unwrap().is_none());
    }

    #[test]
    fn a_code_is_the_same_however_it_is_typed() {
        let code = RecoveryCode(ulid_string(0x0123_4567_89AB_CDEF_0110_3254_7698_BADC));
        let shown = code.grouped();
        assert_eq!(shown.len(), 30);
        assert_eq!(shown.split('-').map(str::len).collect::<Vec<_>>(), [5, 5, 5, 5, 6]);
        for typed in [
            shown.to_string(),
            shown.to_lowercase(),
            shown.replace('-', " "),
            shown.replace('-', "").replace('0', "o").replace('1', "l") + "\r\n",
        ] {
            assert_eq!(Typed::new(&typed).0, code.0, "{typed}");
        }
        // A person's own words are kept as they are, their spaces and case too.
        assert_eq!(Typed::new(" Nine-green \n").0, " Nine-green ");
    }

    #[test]
    fn a_short_passphrase_or_one_another_keyboard_builds_differently_is_refused() {
        let refused = |words: &str| Typed::new(words).new_passphrase().err();
        assert_eq!(refused("password1"), Some(WeakPassphrase::Short));
        assert_eq!(refused("fifteen letters"), Some(WeakPassphrase::Short));
        assert_eq!(refused("le café près du lac"), Some(WeakPassphrase::Characters));
        assert_eq!(refused(OWN), None);
        assert_eq!(refused(&RecoveryCode::random().unwrap().grouped()), None);
    }

    #[test]
    fn a_keyring_of_another_version_or_with_absurd_numbers_is_refused() {
        let (ring, _, _) = ring();
        let text = String::from_utf8(ring.to_bytes()).unwrap();
        let other = text.replace("\"v\": 0", "\"v\": 1");
        assert_eq!(Keyring::parse(other.as_bytes()), Err(SealError::Version(1)));
        assert_eq!(Keyring::parse(b"{\"v\": 0}"), Err(SealError::Keyring));
        let huge = text.replace("\"m_kib\": 8,", "\"m_kib\": 4000000000,");
        assert_ne!(huge, text);
        let huge = Keyring::parse(huge.as_bytes()).unwrap();
        assert_eq!(huge.unlock(&Typed::new(OWN)).err(), Some(SealError::Keyring));
    }
}
