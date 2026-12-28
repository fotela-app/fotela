//! `originals.txt`, in the cut of a backup whose originals lie as sealed copies beside restic's
//! files: what the backup needs of them.
//!
//! It must stay readable: old backups carry it for good. The first line names the form. Then
//! comes a line for each original that the backup's sidecars name, in the order of the asset ids
//! and for one asset in the order of its sidecar:
//!
//! ```text
//! <library id> <name> <length> <whole|damaged|absent> <BLAKE3 of the sealed file, or ->
//! ```
//!
//! UTF-8, one space between fields, a line feed after every line. It holds nothing that the names
//! and sizes of the files do not tell, as whoever prunes or checks a backup has no passphrase.

use crate::{FormatError, LibraryId};

/// The list's name, in the cut.
pub const ORIGINALS_LIST: &str = "originals.txt";
pub const ORIGINALS_LIST_VERSION: u32 = 1;
const FORM: &str = "fotela originals ";

/// How an original's copy was when the backup was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyState {
    /// Under its name, and what its sidecar says. With the BLAKE3 of the sealed file.
    Whole([u8; 32]),
    /// Only as `<name>.damaged`: what could be had is not what its sidecar says.
    Damaged([u8; 32]),
    /// Nothing could be had.
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedOriginal {
    pub library: LibraryId,
    /// 64 lower-case hexadecimal digits.
    pub name: String,
    /// Of the sealed file; what it should be for one that is absent.
    pub len: u64,
    pub state: CopyState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginalsList(pub Vec<ListedOriginal>);

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if !is_hex(text) {
        return None;
    }
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(out)
}

impl ListedOriginal {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split(' ');
        let (library, name, len) = (fields.next()?, fields.next()?, fields.next()?);
        let (state, blake3) = (fields.next()?, fields.next()?);
        let number: u64 = len.parse().ok()?;
        // Only what is written comes back: `+1` and `01` are numbers too.
        if fields.next().is_some() || !is_hex(name) || number.to_string() != len {
            return None;
        }
        Some(Self {
            library: LibraryId::parse(library).ok()?,
            name: name.to_owned(),
            len: number,
            state: match (state, blake3) {
                ("whole", blake3) => CopyState::Whole(unhex(blake3)?),
                ("damaged", blake3) => CopyState::Damaged(unhex(blake3)?),
                ("absent", "-") => CopyState::Absent,
                _ => return None,
            },
        })
    }
}

impl OriginalsList {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = format!("{FORM}{ORIGINALS_LIST_VERSION}\n");
        for one in &self.0 {
            let (state, blake3) = match &one.state {
                CopyState::Whole(blake3) => ("whole", hex(blake3)),
                CopyState::Damaged(blake3) => ("damaged", hex(blake3)),
                CopyState::Absent => ("absent", "-".to_owned()),
            };
            out.push_str(&format!("{} {} {} {state} {blake3}\n", one.library, one.name, one.len));
        }
        out.into_bytes()
    }

    /// Refuses a list that does not read to its last line. One cut off between two lines cannot
    /// be told from a shorter one here: whoever reads it from restic compares its length with the one
    /// restic lists.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let unreadable = || FormatError::Invalid(format!("{ORIGINALS_LIST} is not a list fotela can read"));
        let text = std::str::from_utf8(bytes).map_err(|_| unreadable())?;
        let mut lines = text.strip_suffix('\n').ok_or_else(unreadable)?.split('\n');
        let version = lines.next().and_then(|line| line.strip_prefix(FORM)).ok_or_else(unreadable)?;
        let found: u64 = version.parse().map_err(|_| unreadable())?;
        if found.to_string() != version {
            return Err(unreadable());
        }
        if found != u64::from(ORIGINALS_LIST_VERSION) {
            return Err(FormatError::Version {
                what: "list of originals",
                found,
                max: ORIGINALS_LIST_VERSION,
            });
        }
        let all: Option<Vec<_>> = lines.map(ListedOriginal::parse).collect();
        all.map(Self).ok_or_else(unreadable)
    }

    /// The bytes of what is whole.
    pub fn whole_bytes(&self) -> u64 {
        let whole = self.0.iter().filter(|one| matches!(one.state, CopyState::Whole(_)));
        // The lengths come from a file: no sum of them may panic.
        whole.fold(0, |sum, one| sum.saturating_add(one.len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = "fotela originals 1
00000000000000000000000001 aa00000000000000000000000000000000000000000000000000000000000000 1234567 whole 0101010101010101010101010101010101010101010101010101010101010101
00000000000000000000000002 bb00000000000000000000000000000000000000000000000000000000000000 81 damaged abababababababababababababababababababababababababababababababab
00000000000000000000000001 cc00000000000000000000000000000000000000000000000000000000000000 0 absent -
";

    fn list() -> OriginalsList {
        let one = |library, name: &str, len, state| ListedOriginal {
            library: LibraryId::from_u128(library),
            name: format!("{name}{}", "0".repeat(62)),
            len,
            state,
        };
        OriginalsList(vec![
            one(1, "aa", 1_234_567, CopyState::Whole([1; 32])),
            one(2, "bb", 81, CopyState::Damaged([0xab; 32])),
            one(1, "cc", 0, CopyState::Absent),
        ])
    }

    #[test]
    fn the_list_is_written_byte_for_byte_as_pinned_and_reads_back() {
        assert_eq!(String::from_utf8(list().to_bytes()).unwrap(), GOLDEN);
        assert_eq!(OriginalsList::parse(GOLDEN.as_bytes()).unwrap(), list());
        assert_eq!(list().whole_bytes(), 1_234_567);
        let empty = OriginalsList::default();
        assert_eq!(empty.to_bytes(), b"fotela originals 1\n");
        assert_eq!(OriginalsList::parse(&empty.to_bytes()).unwrap(), empty);
    }

    #[test]
    fn a_list_that_was_cut_off_or_changed_is_refused() {
        for end in 0..GOLDEN.len() {
            let whole_lines = GOLDEN[..end].ends_with('\n');
            assert_eq!(
                OriginalsList::parse(&GOLDEN.as_bytes()[..end]).is_ok(),
                whole_lines,
                "cut at {end}"
            );
        }
        for (from, to) in [
            (" whole ", " Whole "),
            (" whole ", " absent "),
            (" absent -", " whole -"),
            (" absent -", " absent"),
            (" absent -", " absent - "),
            (
                " damaged abababababababababababababababababababababababababababababababab",
                " damaged -",
            ),
            (" damaged abab", " damaged ABab"),
            ("originals 1", "originals 01"),
            ("originals 1", "originals +1"),
            (" 81 ", " 081 "),
            (" 81 ", " +81 "),
            (" 81 ", " -81 "),
            (" 81 ", "  81 "),
            (" bb00", " BB00"),
            (" bb00", " bb0"),
            ("\n00", "\n\n00"),
            ("\n00", "\r\n00"),
            ("\n00000000000000000000000002", "\n../2"),
        ] {
            let bad = GOLDEN.replacen(from, to, 1);
            assert_ne!(bad, GOLDEN);
            assert!(OriginalsList::parse(bad.as_bytes()).is_err(), "{from:?} as {to:?}");
        }
    }

    #[test]
    fn a_list_of_another_version_is_refused() {
        for v in ["0", "2", "99"] {
            let other = GOLDEN.replacen("originals 1", &format!("originals {v}"), 1);
            let refused = OriginalsList::parse(other.as_bytes());
            assert!(matches!(refused, Err(FormatError::Version { .. })), "{v}");
        }
    }
}
