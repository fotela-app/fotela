//! The little XML that S3 speaks. Only elements without attributes are read, and what an answer says
//! beside them is passed over.

/// What stands in every element `name` of `xml`, in order. For elements that do not hold one of
/// their own name.
pub(super) fn all<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut rest = xml;
    let mut found = Vec::new();
    while let Some((_, after)) = rest.split_once(&open)
        && let Some((text, after)) = after.split_once(&close)
    {
        found.push(text);
        rest = after;
    }
    found
}

/// The text of the first element `name`.
pub(super) fn text(xml: &str, name: &str) -> Option<String> {
    let found = all(xml, name);
    unescape(found.first()?)
}

/// `None` for an entity that XML does not know.
fn unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        let (entity, after) = after.split_once(';')?;
        out.push_str(before);
        out.push(match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = entity.strip_prefix('#')?;
                let code = match number.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_are_found_and_their_text_is_read() {
        let xml = "<?xml version=\"1.0\"?>\n<R xmlns=\"x\"><Name>b</Name><C><Key>a&amp;b</Key><Size>3</Size></C>\
                   <C><Key>&#252;&#x4E2D;</Key><Size>4</Size></C><NextContinuationToken/></R>";
        let found = all(xml, "C");
        assert_eq!(found.len(), 2);
        assert_eq!(text(found[0], "Key").unwrap(), "a&b");
        assert_eq!(text(found[1], "Key").unwrap(), "ü中");
        assert_eq!(text(found[1], "Size").unwrap(), "4");
        assert_eq!(text(xml, "NextContinuationToken"), None);
        assert_eq!(text("<Key>a&nbsp;b</Key>", "Key"), None);
        assert_eq!(text("<Key>cut off", "Key"), None);
    }

    #[test]
    fn what_is_escaped_reads_back() {
        let tag = "\"5d41&<x>\"";
        assert_eq!(text(&format!("<ETag>{}</ETag>", escape(tag)), "ETag").unwrap(), tag);
    }
}
