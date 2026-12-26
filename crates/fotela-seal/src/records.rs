//! Files that grow, a sealed record at a time (A.4).

use std::io::{self, Read};

use chacha20poly1305::aead::{Aead, AeadInOut, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use zeroize::Zeroizing;

use crate::header::{Form, HEADER_LEN, Header, Kind};
use crate::keys::{Scope, Secret};
use crate::{Dice, Result, SealError, roll, system_dice};

/// A record's length and its check, which come before it.
pub const RECORD_HEAD: usize = HEAD;
/// How much longer a record is than its text.
pub const RECORD_OVERHEAD: usize = HEAD + NONCE + TAG;
const HEAD: usize = 8;
const NONCE: usize = 24;
const TAG: usize = 16;
/// The longest text, so that a forged length cannot take the memory.
const MAX_TEXT: usize = 1 << 24;

/// Seals and opens the records of one file. Where they lie in it is the caller's to keep.
pub struct Records {
    header: [u8; HEADER_LEN],
    aead: XChaCha20Poly1305,
}

/// What comes next in a file of records.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// A record, and how many bytes of the file it takes.
    Record(Zeroizing<Vec<u8>>, u64),
    /// The file ends here, after a whole record.
    End,
    /// The rest was being written when the machine stopped, and can be cut off.
    Torn,
}

impl Records {
    /// Begins the file `name` of `scope`: write [`header`](Self::header) first.
    pub fn create(scope: &Scope, kind: Kind, name: &str) -> Result<Self> {
        Self::rolled(scope, kind, name, &mut system_dice)
    }

    pub(crate) fn rolled(scope: &Scope, kind: Kind, name: &str, dice: &mut Dice) -> Result<Self> {
        let header = Header {
            kind,
            library: scope.library,
            form: Form::Records,
            salt: roll(dice)?,
            prefix: [0; 7],
        };
        let (header, key) = header.seal(scope, name);
        Ok(Self::with(header, &key))
    }

    /// Goes on with a file that begins with `header`.
    pub fn open(scope: &Scope, kind: Kind, name: &str, header: &[u8; HEADER_LEN]) -> Result<Self> {
        let (_, key) = Header::open(header, scope, kind, Form::Records, name)?;
        Ok(Self::with(*header, &key))
    }

    fn with(header: [u8; HEADER_LEN], key: &Secret) -> Self {
        Self {
            header,
            aead: XChaCha20Poly1305::new(&key.0.into()),
        }
    }

    pub fn header(&self) -> &[u8; HEADER_LEN] {
        &self.header
    }

    /// The bytes to write for the file's record `number`, counted from 0. Different ones each time.
    pub fn seal(&self, number: u64, text: &[u8]) -> Result<Vec<u8>> {
        self.seal_rolled(number, text, &mut system_dice)
    }

    pub(crate) fn seal_rolled(&self, number: u64, text: &[u8], dice: &mut Dice) -> Result<Vec<u8>> {
        if text.len() > MAX_TEXT {
            return Err(SealError::TooLarge);
        }
        let nonce: [u8; NONCE] = roll(dice)?;
        let len = ((text.len() + TAG) as u32).to_be_bytes();
        let payload = Payload {
            msg: text,
            aad: &self.aad(number),
        };
        let sealed = self.aead.encrypt(&nonce.into(), payload).map_err(|_| SealError::TooLarge)?;
        Ok([&len[..], &check(len), &nonce, &sealed].concat())
    }

    /// Reads the file's record `number` from `file`, which stands where it begins. An error of
    /// [`SealError`] is damage: nothing after it may be cut off.
    pub fn next(&self, number: u64, file: &mut impl Read) -> io::Result<Next> {
        let mut head = [0; HEAD];
        match fill(file, &mut head)? {
            0 => return Ok(Next::End),
            HEAD => {}
            _ => return Ok(Next::Torn),
        }
        let len: [u8; 4] = head[..4].try_into().expect("4 bytes");
        if head[4..] != check(len) {
            return match head == [0; HEAD] && only_zeros(file)? {
                true => Ok(Next::Torn),
                false => Err(SealError::Damaged.into()),
            };
        }
        let len = u32::from_be_bytes(len) as usize;
        if !(TAG..=MAX_TEXT + TAG).contains(&len) {
            return Err(SealError::Damaged.into());
        }
        // Read as far as the file goes, so that a length alone reserves no memory.
        let mut body = Vec::new();
        file.take((NONCE + len) as u64).read_to_end(&mut body)?;
        if body.len() < NONCE + len {
            return Ok(Next::Torn);
        }
        let (nonce, sealed) = body.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into().expect("24 bytes");
        let payload = Payload {
            msg: sealed,
            aad: &self.aad(number),
        };
        match self.aead.decrypt(&nonce.into(), payload) {
            Ok(text) => Ok(Next::Record(Zeroizing::new(text), (HEAD + body.len()) as u64)),
            Err(_) if fill(file, &mut [0])? == 0 => Ok(Next::Torn),
            Err(_) => Err(SealError::Damaged.into()),
        }
    }

    /// How long the text of a record is that begins with `head`, by its own account: enough to
    /// find the next one. `None` for a length that cannot be.
    pub fn text_len(head: &[u8; RECORD_HEAD]) -> Option<usize> {
        let len: [u8; 4] = head[..4].try_into().expect("4 bytes");
        let text = (u32::from_be_bytes(len) as usize).checked_sub(TAG)?;
        (head[4..] == check(len) && text <= MAX_TEXT).then_some(text)
    }

    /// Opens the whole record `number` where it lies, and gives its text. For records of a known
    /// length: `None` for one that does not open, and what it held is then lost.
    pub fn open_in_place<'a>(&self, number: u64, record: &'a mut [u8]) -> Option<&'a [u8]> {
        let (head, body) = record.split_first_chunk_mut::<HEAD>()?;
        let (nonce, body) = body.split_first_chunk_mut::<NONCE>()?;
        let (text, tag) = body.split_last_chunk_mut::<TAG>()?;
        if Self::text_len(head) != Some(text.len()) {
            return None;
        }
        let (nonce, tag) = ((*nonce).into(), (*tag).into());
        self.aead
            .decrypt_inout_detached(&nonce, &self.aad(number), (&mut *text).into(), &tag)
            .ok()?;
        Some(text)
    }

    fn aad(&self, number: u64) -> [u8; HEADER_LEN + 8] {
        let mut aad = [0; HEADER_LEN + 8];
        aad[..HEADER_LEN].copy_from_slice(&self.header);
        aad[HEADER_LEN..].copy_from_slice(&number.to_be_bytes());
        aad
    }
}

/// Tells a damaged length from a record that was cut short. It keeps nobody out.
fn check(len: [u8; 4]) -> [u8; 4] {
    blake3::hash(&len).as_bytes()[..4].try_into().expect("4 bytes")
}

/// Reads until `buf` is full or the file ends.
fn fill(file: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut have = 0;
    while have < buf.len() {
        match file.read(&mut buf[have..]) {
            Ok(0) => break,
            Ok(n) => have += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(have)
}

fn only_zeros(file: &mut impl Read) -> io::Result<bool> {
    let mut buf = [0; 4096];
    loop {
        match fill(file, &mut buf)? {
            0 => return Ok(true),
            n if buf[..n].iter().any(|b| *b != 0) => return Ok(false),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LibraryKey;
    use crate::vectors::{library_id, scope};

    const TEXTS: [&[u8]; 3] = [b"{\"op\":\"one\"}", b"", b"{\"op\":\"three\"}"];

    fn file() -> (Records, Vec<Vec<u8>>) {
        let r = Records::create(&scope(), Kind::Segment, "seg-000000000001").unwrap();
        let sealed = TEXTS.iter().zip(0..).map(|(t, n)| r.seal(n, t).unwrap()).collect();
        (r, sealed)
    }

    /// The records before the end, and what the end is; `None` when it is damage.
    fn read(r: &Records, bytes: &[u8]) -> (Vec<Vec<u8>>, Option<Next>) {
        let (mut left, mut texts) = (bytes, Vec::new());
        loop {
            match r.next(texts.len() as u64, &mut left) {
                Ok(Next::Record(text, _)) => texts.push(text.to_vec()),
                Ok(end) => return (texts, Some(end)),
                Err(e) => {
                    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
                    return (texts, None);
                }
            }
        }
    }

    #[test]
    fn records_read_back_in_order_and_say_how_long_they_are() {
        let (r, sealed) = file();
        let again = Records::open(&scope(), Kind::Segment, "seg-000000000001", r.header()).unwrap();
        assert_eq!(
            read(&again, &sealed.concat()),
            (TEXTS.map(<[u8]>::to_vec).to_vec(), Some(Next::End))
        );
        let Next::Record(_, len) = again.next(0, &mut &sealed.concat()[..]).unwrap() else {
            panic!()
        };
        assert_eq!(len, sealed[0].len() as u64);
    }

    #[test]
    fn a_file_cut_anywhere_keeps_every_whole_record_and_the_rest_is_torn() {
        let (r, sealed) = file();
        let whole = sealed.concat();
        let ends = [0, sealed[0].len(), sealed[0].len() + sealed[1].len(), whole.len()];
        for len in 0..=whole.len() {
            let before = ends.iter().filter(|e| **e <= len).count() - 1;
            let (texts, end) = read(&r, &whole[..len]);
            assert_eq!(texts.len(), before, "{len}");
            let want = if ends.contains(&len) { Next::End } else { Next::Torn };
            assert_eq!(end, Some(want), "{len}");
        }
    }

    #[test]
    fn a_last_record_whose_bytes_never_arrived_is_torn() {
        let (r, sealed) = file();
        let mut body_lost = sealed.clone();
        body_lost[2][HEAD..].fill(0);
        assert_eq!(read(&r, &body_lost.concat()).1, Some(Next::Torn));
        let zeros = [sealed[0].clone(), vec![0; 10_000]].concat();
        assert_eq!(read(&r, &zeros), (vec![TEXTS[0].to_vec()], Some(Next::Torn)));
    }

    #[test]
    fn a_change_before_the_last_record_is_damage_and_never_a_torn_end() {
        let (r, sealed) = file();
        for at in 0..sealed[0].len() {
            let mut changed = sealed.concat();
            changed[at] ^= 0x40;
            assert_eq!(read(&r, &changed), (vec![], None), "byte {at}");
        }
        let zeros_between = [vec![0; 64], sealed[0].clone()].concat();
        assert_eq!(read(&r, &zeros_between).1, None);
    }

    #[test]
    fn a_record_opens_only_at_its_own_number_and_in_its_own_file() {
        let (r, sealed) = file();
        let moved = [&sealed[2][..], &sealed[0], &sealed[1]].concat();
        assert_eq!(read(&r, &moved), (vec![], None));
        let (other, _) = file();
        assert_eq!(read(&other, &sealed.concat()), (vec![], None));
    }

    #[test]
    fn a_record_opens_where_it_lies_and_only_as_itself() {
        let (r, sealed) = file();
        for (n, (text, sealed)) in TEXTS.iter().zip(&sealed).enumerate() {
            assert_eq!(sealed.len(), text.len() + RECORD_OVERHEAD);
            assert_eq!(Records::text_len(sealed.first_chunk().unwrap()), Some(text.len()));
            assert_eq!(r.open_in_place(n as u64, &mut sealed.clone()), Some(*text));
            assert_eq!(r.open_in_place(n as u64 + 1, &mut sealed.clone()), None);
            assert_eq!(r.open_in_place(n as u64, &mut sealed.clone()[1..]), None);
            for at in 0..sealed.len() {
                let mut changed = sealed.clone();
                changed[at] ^= 1;
                assert_eq!(r.open_in_place(n as u64, &mut changed), None, "byte {at}");
            }
        }
        assert_eq!(r.open_in_place(0, &mut [0; RECORD_OVERHEAD]), None);
    }

    /// With one record in the file, not opening it would look like a torn end, and be cut off.
    #[test]
    fn a_wrong_key_name_or_kind_is_refused_before_any_record_is_read() {
        let (r, _) = file();
        let open = |scope: &Scope, kind, name| Records::open(scope, kind, name, r.header()).err();
        let stranger = Scope::library(&library_id(), &LibraryKey::random().unwrap());
        assert_eq!(open(&scope(), Kind::Segment, "seg-000000000001"), None);
        assert_eq!(open(&stranger, Kind::Segment, "seg-000000000001"), Some(SealError::Damaged));
        assert_eq!(open(&scope(), Kind::Segment, "seg-000000000002"), Some(SealError::Damaged));
        assert_eq!(open(&scope(), Kind::Upload, "seg-000000000001"), Some(SealError::NotThis));
    }

    #[test]
    fn a_length_past_the_limit_is_damage_and_such_a_text_is_not_sealed() {
        let (r, _) = file();
        assert_eq!(r.seal(0, &vec![0; MAX_TEXT + 1]), Err(SealError::TooLarge));
        let longest = r.seal(0, &vec![0; MAX_TEXT]).unwrap();
        assert_eq!(read(&r, &longest).1, Some(Next::End));
        let len = ((MAX_TEXT + TAG + 1) as u32).to_be_bytes();
        assert_eq!(read(&r, &[len, check(len)].concat()), (vec![], None));
    }

    /// What the number as a nonce would have broken: a torn record is cut off and another takes
    /// its number, and a restored copy goes on from an older end.
    #[test]
    fn two_records_with_one_number_have_different_nonces() {
        let (r, _) = file();
        let again = Records::open(&scope(), Kind::Segment, "seg-000000000001", r.header()).unwrap();
        let (a, b) = (r.seal(7, b"torn").unwrap(), again.seal(7, b"next").unwrap());
        assert_ne!(a[HEAD..HEAD + NONCE], b[HEAD..HEAD + NONCE]);
    }
}
