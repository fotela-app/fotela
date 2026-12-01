//! The `Range` header of a request for an original: one byte range, in
//! one of three forms, or nothing (RFC 9110, section 14). Anything else a
//! client sends is ignored and the whole file is sent, which the RFC allows.

/// What to send in answer to a `Range` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    /// The whole file, with status 200.
    Whole,
    /// Bytes `start..=end` (both inclusive, `end < length`), with status 206.
    Part { start: u64, end: u64 },
    /// Nothing can be sent: status 416.
    Unsatisfiable,
}

/// Decide what to send for the header value `header` (None when the
/// request has no `Range` header) and a file of `length` bytes.
pub fn parse(header: Option<&str>, length: u64) -> Range {
    let Some(header) = header else {
        return Range::Whole;
    };
    let value = header.trim_matches(|c: char| c.is_ascii_whitespace());
    let (Some(unit), Some(spec)) = (value.get(..6), value.get(6..)) else {
        return Range::Whole;
    };
    if !unit.eq_ignore_ascii_case("bytes=") {
        return Range::Whole;
    }
    if spec.contains(',') {
        return Range::Whole;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return Range::Whole;
    };
    if last.contains('-') {
        return Range::Whole;
    }
    let (Some(first), Some(last)) = (digits(first), digits(last)) else {
        return Range::Whole;
    };
    match (first, last) {
        (None, None) => Range::Whole,
        // Suffix form: the last `n` bytes.
        (None, Some(n)) => {
            if n == 0 || length == 0 {
                Range::Unsatisfiable
            } else {
                Range::Part {
                    start: length.saturating_sub(n),
                    end: length - 1,
                }
            }
        }
        // Open form: from `a` to the end.
        (Some(a), None) => {
            if a >= length {
                Range::Unsatisfiable
            } else {
                Range::Part {
                    start: a,
                    end: length - 1,
                }
            }
        }
        // Closed form: from `a` to `b`, `b` clamped to the last byte.
        (Some(a), Some(b)) => {
            if b < a {
                Range::Whole
            } else if a >= length {
                Range::Unsatisfiable
            } else {
                Range::Part {
                    start: a,
                    end: b.min(length - 1),
                }
            }
        }
    }
}

/// `Some(None)` for an empty field, `Some(Some(n))` for a number, and
/// `None` for anything that is not plain ASCII digits within `u64`.
fn digits(field: &str) -> Option<Option<u64>> {
    if field.is_empty() {
        return Some(None);
    }
    if !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    field.parse::<u64>().ok().map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_header_is_one_of_three_forms_or_ignored_or_unsatisfiable() {
        let rows: [(Option<&str>, u64, Range); 27] = [
            (None, 1000, Range::Whole),
            (Some("bytes=100-199"), 1000, Range::Part { start: 100, end: 199 }),
            (Some("bytes=900-"), 1000, Range::Part { start: 900, end: 999 }),
            (Some("bytes=-50"), 1000, Range::Part { start: 950, end: 999 }),
            (Some("bytes=900-5000"), 1000, Range::Part { start: 900, end: 999 }),
            (Some("bytes=0-0"), 1000, Range::Part { start: 0, end: 0 }),
            (Some("bytes=999-999"), 1000, Range::Part { start: 999, end: 999 }),
            (Some("bytes=-5000"), 1000, Range::Part { start: 0, end: 999 }),
            (Some("bytes=1000-"), 1000, Range::Unsatisfiable),
            (Some("bytes=1000-2000"), 1000, Range::Unsatisfiable),
            (Some("bytes=-0"), 1000, Range::Unsatisfiable),
            (Some("bytes=0-9,20-29"), 1000, Range::Whole),
            (Some("lines=1-2"), 1000, Range::Whole),
            (Some("bytes=abc"), 1000, Range::Whole),
            (Some("bytes=5-3"), 1000, Range::Whole),
            (Some("bytes=-"), 1000, Range::Whole),
            (Some("bytes= 1-2"), 1000, Range::Whole),
            (Some("bytes=+1-2"), 1000, Range::Whole),
            (Some("bytes=99999999999999999999999-"), 1000, Range::Whole),
            (Some("BYTES=100-199"), 1000, Range::Part { start: 100, end: 199 }),
            (Some("  bytes=100-199  "), 1000, Range::Part { start: 100, end: 199 }),
            (Some(""), 1000, Range::Whole),
            (None, 0, Range::Whole),
            (Some("bytes=0-"), 0, Range::Unsatisfiable),
            (Some("bytes=-1"), 0, Range::Unsatisfiable),
            (Some("bytes=0-0"), 0, Range::Unsatisfiable),
            (Some("bytes=0-"), 1, Range::Part { start: 0, end: 0 }),
        ];
        for (header, length, want) in rows {
            assert_eq!(parse(header, length), want, "header {header:?} with length {length}");
        }
    }
}
