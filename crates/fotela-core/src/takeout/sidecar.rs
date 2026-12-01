//! Parsing one Takeout sidecar. Google's files are loosely typed (numbers as
//! strings, zeros for "unknown"), so every field is read defensively and a bad
//! field is simply absent.

use serde_json::Value;

/// What a sidecar says, as far as fotela uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sidecar {
    /// `photoTakenTime.timestamp`: seconds since the epoch, UTC.
    pub taken: Option<i64>,
    /// `creationTime.timestamp`: when the file was uploaded.
    pub created: Option<i64>,
    /// `description`, trimmed; `None` when absent or empty after trimming.
    pub description: Option<String>,
    /// `geoData.latitude` and `geoData.longitude`; `None` when absent, not
    /// numbers, both exactly 0.0 (Google's "no place"), or out of range
    /// (|lat| > 90 or |lon| > 180).
    pub place: Option<(f64, f64)>,
    /// `favorited`; false when absent or not a boolean.
    pub favorited: bool,
    /// `title`: the name of the file the sidecar describes.
    pub title: Option<String>,
}

/// Parse a sidecar. `None` when the bytes are not a JSON object.
/// Every field is optional: a missing or malformed field is `None` / false,
/// never an error.
pub fn parse(bytes: &[u8]) -> Option<Sidecar> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let obj = value.as_object()?;
    let timestamp = |key: &str| obj.get(key)?.get("timestamp").and_then(timestamp_seconds);
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let place = obj.get("geoData").and_then(|geo| {
        let lat = geo.get("latitude")?.as_f64()?;
        let lon = geo.get("longitude")?.as_f64()?;
        let in_range = lat.abs() <= 90.0 && lon.abs() <= 180.0;
        (in_range && !(lat == 0.0 && lon == 0.0)).then_some((lat, lon))
    });
    Some(Sidecar {
        taken: timestamp("photoTakenTime"),
        created: timestamp("creationTime"),
        description,
        place,
        favorited: obj.get("favorited").and_then(Value::as_bool).unwrap_or(false),
        title: obj.get("title").and_then(Value::as_str).map(str::to_owned),
    })
}

/// A timestamp is a string of decimal digits (optionally with a leading `-`)
/// or a JSON integer; anything else is not one.
fn timestamp_seconds(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => {
            let digits = s.strip_prefix('-').unwrap_or(s);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        }
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_sidecar_is_read() {
        let json = r#"{"title":"IMG_0001.jpg","description":"  At the beach ","imageViews":"3",
            "creationTime":{"timestamp":"1436100000","formatted":"..."},
            "photoTakenTime":{"timestamp":"1436036400","formatted":"..."},
            "geoData":{"latitude":40.7,"longitude":-74.0,"altitude":10.0,"latitudeSpan":0.0,"longitudeSpan":0.0},
            "geoDataExif":{"latitude":0.0,"longitude":0.0,"altitude":0.0,"latitudeSpan":0.0,"longitudeSpan":0.0},
            "favorited":true}"#;
        assert_eq!(
            parse(json.as_bytes()),
            Some(Sidecar {
                taken: Some(1436036400),
                created: Some(1436100000),
                description: Some("At the beach".into()),
                place: Some((40.7, -74.0)),
                favorited: true,
                title: Some("IMG_0001.jpg".into()),
            })
        );
    }

    #[test]
    fn missing_and_malformed_fields_are_absent_not_errors() {
        let empty = Sidecar {
            taken: None,
            created: None,
            description: None,
            place: None,
            favorited: false,
            title: None,
        };
        let with = |f: fn(&mut Sidecar)| {
            let mut s = empty.clone();
            f(&mut s);
            s
        };
        let table: Vec<(&str, Sidecar)> = vec![
            ("{}", empty.clone()),
            (r#"{"photoTakenTime":{}}"#, empty.clone()),
            (r#"{"photoTakenTime":{"timestamp":""}}"#, empty.clone()),
            (r#"{"photoTakenTime":{"timestamp":"abc"}}"#, empty.clone()),
            (r#"{"photoTakenTime":{"timestamp":"-"}}"#, empty.clone()),
            (r#"{"photoTakenTime":{"timestamp":"-5x"}}"#, empty.clone()),
            (r#"{"photoTakenTime":{"timestamp":1.5}}"#, empty.clone()),
            (r#"{"photoTakenTime":{"timestamp":123}}"#, with(|s| s.taken = Some(123))),
            (r#"{"photoTakenTime":{"timestamp":"-123"}}"#, with(|s| s.taken = Some(-123))),
            (r#"{"description":"   "}"#, empty.clone()),
            (r#"{"geoData":{"latitude":0.0,"longitude":0.0}}"#, empty.clone()),
            (r#"{"geoData":{"latitude":91,"longitude":10}}"#, empty.clone()),
            (r#"{"geoData":{"latitude":"40.7","longitude":10}}"#, empty.clone()),
            (r#"{"favorited":"true"}"#, empty.clone()),
        ];
        for (json, expected) in table {
            assert_eq!(parse(json.as_bytes()), Some(expected), "{json}");
        }
    }

    #[test]
    fn what_is_not_a_json_object_is_not_a_sidecar() {
        let inputs: [&[u8]; 5] = [b"", b"not json", b"[1,2]", b"\"x\"", &[0xff, 0xfe, b'{', 0x80]];
        for input in inputs {
            assert_eq!(parse(input), None, "{input:?}");
        }
    }
}
