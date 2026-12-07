//! The picture the helper is given: a binary PPM (P6, 8 bits per channel).

/// Larger pictures are refused before any model runs. fotela finds faces on
/// its 1440-pixel preview; the limit is for a caller that sends an original.
pub const MAX_SIDE: usize = 4096;

/// 8-bit RGB, row by row, no padding.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Picture {
    /// The three channels at (x, y), or black outside the picture.
    pub fn at(&self, x: isize, y: isize) -> [u8; 3] {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return [0; 3];
        }
        let i = (y as usize * self.width + x as usize) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }
}

/// Reads `P6 <width> <height> 255` and exactly width x height x 3 bytes.
/// Comments (`#` to the end of the line) may stand between the header fields.
pub fn parse(bytes: &[u8]) -> Result<Picture, String> {
    let mut at = 0;
    if bytes.get(..2) != Some(b"P6") {
        return Err("the input is not a binary PPM (P6)".into());
    }
    at += 2;
    let mut fields = [0usize; 3];
    for field in &mut fields {
        loop {
            match bytes.get(at) {
                Some(b) if b.is_ascii_whitespace() => at += 1,
                Some(b'#') => {
                    while bytes.get(at).is_some_and(|&b| b != b'\n') {
                        at += 1;
                    }
                }
                _ => break,
            }
        }
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        *field = std::str::from_utf8(&bytes[start..at])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or("the PPM header is cut short or not a number")?;
    }
    let [width, height, max] = fields;
    if max != 255 {
        return Err(format!("the PPM has {max} as its largest value, not 255"));
    }
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!(
            "the picture is {width} x {height}; each side must be 1 to {MAX_SIDE}"
        ));
    }
    // Exactly one whitespace byte ends the header.
    if !bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        return Err("the PPM header is cut short".into());
    }
    let pixels = &bytes[at + 1..];
    if pixels.len() != width * height * 3 {
        return Err(format!(
            "a {width} x {height} PPM needs {} bytes of pixels, not {}",
            width * height * 3,
            pixels.len()
        ));
    }
    Ok(Picture {
        width,
        height,
        rgb: pixels.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ppm_with_a_comment_is_read_pixel_for_pixel() {
        let mut bytes = b"P6\n# made by hand\n2 1\n255\n".to_vec();
        bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let picture = parse(&bytes).unwrap();
        assert_eq!((picture.width, picture.height), (2, 1));
        assert_eq!(picture.at(1, 0), [4, 5, 6]);
        assert_eq!(picture.at(2, 0), [0, 0, 0]);
        assert_eq!(picture.at(-1, 0), [0, 0, 0]);
    }

    #[test]
    fn anything_but_a_whole_8_bit_p6_is_refused() {
        let cases: [&[u8]; 6] = [
            b"P5\n1 1\n255\n\0",
            b"P6\n1 1\n65535\n\0\0\0\0\0\0",
            b"P6\n2 2\n255\n\0\0\0",
            b"P6\n1 1\n255\n\0\0\0\0",
            b"P6\n0 1\n255\n",
            b"P6\n1",
        ];
        for bytes in cases {
            assert!(parse(bytes).is_err(), "{:?}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn a_picture_over_the_size_limit_is_refused_before_its_pixels_are_read() {
        let header = format!("P6\n{} 1\n255\n", MAX_SIDE + 1);
        let why = parse(header.as_bytes()).unwrap_err();
        assert!(why.contains("each side must be"), "{why}");
    }
}
