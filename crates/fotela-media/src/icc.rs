//! ICC colour profiles, as far as thumbnails need to know them.
//!
//! A thumbnail is always RGB. A profile is carried from a picture into its
//! thumbnail only if it describes RGB data: a grey or CMYK profile attached
//! to RGB pixels would make them wrong.

/// The fixed-size header every ICC profile starts with.
const HEADER_LEN: usize = 128;

/// Whether `profile` is an ICC profile for RGB data: long enough to have a
/// header, signed `acsp` at offset 36, colour space `RGB ` at offset 16.
pub(crate) fn is_rgb_profile(profile: &[u8]) -> bool {
    profile.len() >= HEADER_LEN && &profile[36..40] == b"acsp" && &profile[16..20] == b"RGB "
}

/// A header-only profile that claims the given colour space, for tests.
/// `tail` is appended so that two profiles can be told apart.
#[cfg(test)]
pub(crate) fn synthetic(space: &[u8; 4], tail: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; HEADER_LEN];
    p[16..20].copy_from_slice(space);
    p[36..40].copy_from_slice(b"acsp");
    p.extend_from_slice(tail);
    let len = u32::try_from(p.len()).unwrap();
    p[0..4].copy_from_slice(&len.to_be_bytes());
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_that_is_not_rgb_is_refused() {
        assert!(is_rgb_profile(&synthetic(b"RGB ", b"")));
        assert!(is_rgb_profile(&synthetic(b"RGB ", b"more")));
        assert!(!is_rgb_profile(&[]));
        assert!(!is_rgb_profile(&synthetic(b"RGB ", b"")[..127]));
        let mut bad_signature = synthetic(b"RGB ", b"");
        bad_signature[36] = b'x';
        assert!(!is_rgb_profile(&bad_signature));
        assert!(!is_rgb_profile(&synthetic(b"GRAY", b"")));
        assert!(!is_rgb_profile(&synthetic(b"CMYK", b"")));
    }
}
