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
    /// `people[].name`, trimmed, empty ones left out, each once.
    pub people: Vec<String>,
    /// `trashed`; false when absent or not a boolean.
    pub trashed: bool,
    /// `archived`; false when absent or not a boolean.
    pub archived: bool,
    /// `googlePhotosOrigin.fromPartnerSharing` is there and neither `null` nor `false`.
    pub partner: bool,
    /// `photoTakenTime` is there and is an object.
    pub is_photo: bool,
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
    let flag = |key: &str| obj.get(key).and_then(Value::as_bool).unwrap_or(false);
    let mut people: Vec<String> = Vec::new();
    for person in obj.get("people").and_then(Value::as_array).into_iter().flatten() {
        let name = person.get("name").and_then(Value::as_str).map(str::trim);
        if let Some(name) = name.filter(|n| !n.is_empty())
            && !people.iter().any(|p| p == name)
        {
            people.push(name.to_owned());
        }
    }
    let partner = obj
        .get("googlePhotosOrigin")
        .and_then(|origin| origin.get("fromPartnerSharing"))
        .is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)));
    Some(Sidecar {
        taken: timestamp("photoTakenTime"),
        created: timestamp("creationTime"),
        description,
        place,
        favorited: flag("favorited"),
        title: obj.get("title").and_then(Value::as_str).map(str::to_owned),
        people,
        trashed: flag("trashed"),
        archived: flag("archived"),
        partner,
        is_photo: obj.get("photoTakenTime").is_some_and(Value::is_object),
    })
}

/// A timestamp is a string of decimal digits (optionally with a leading `-`)
/// or a JSON integer; anything else is not one.
pub(super) fn timestamp_seconds(v: &Value) -> Option<i64> {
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
            "favorited":true,"trashed":true,"archived":true,
            "people":[{"name":" Ada "},{"name":"Bo"},{"name":"Ada"},{"name":"  "},{"name":7},"Cy",{}],
            "googlePhotosOrigin":{"fromPartnerSharing":{}}}"#;
        assert_eq!(
            parse(json.as_bytes()),
            Some(Sidecar {
                taken: Some(1436036400),
                created: Some(1436100000),
                description: Some("At the beach".into()),
                place: Some((40.7, -74.0)),
                favorited: true,
                title: Some("IMG_0001.jpg".into()),
                people: vec!["Ada".into(), "Bo".into()],
                trashed: true,
                archived: true,
                partner: true,
                is_photo: true,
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
            people: Vec::new(),
            trashed: false,
            archived: false,
            partner: false,
            is_photo: false,
        };
        let with = |f: fn(&mut Sidecar)| {
            let mut s = empty.clone();
            f(&mut s);
            s
        };
        let table: Vec<(&str, Sidecar)> = vec![
            ("{}", empty.clone()),
            (r#"{"photoTakenTime":{}}"#, with(|s| s.is_photo = true)),
            (r#"{"photoTakenTime":{"timestamp":""}}"#, with(|s| s.is_photo = true)),
            (r#"{"photoTakenTime":{"timestamp":"abc"}}"#, with(|s| s.is_photo = true)),
            (r#"{"photoTakenTime":{"timestamp":"-"}}"#, with(|s| s.is_photo = true)),
            (r#"{"photoTakenTime":{"timestamp":"-5x"}}"#, with(|s| s.is_photo = true)),
            (r#"{"photoTakenTime":{"timestamp":1.5}}"#, with(|s| s.is_photo = true)),
            (
                r#"{"photoTakenTime":{"timestamp":123}}"#,
                with(|s| (s.taken, s.is_photo) = (Some(123), true)),
            ),
            (
                r#"{"photoTakenTime":{"timestamp":"-123"}}"#,
                with(|s| (s.taken, s.is_photo) = (Some(-123), true)),
            ),
            (r#"{"description":"   "}"#, empty.clone()),
            (r#"{"geoData":{"latitude":0.0,"longitude":0.0}}"#, empty.clone()),
            (r#"{"geoData":{"latitude":91,"longitude":10}}"#, empty.clone()),
            (r#"{"geoData":{"latitude":"40.7","longitude":10}}"#, empty.clone()),
            (r#"{"favorited":"true"}"#, empty.clone()),
            (r#"{"photoTakenTime":null}"#, empty.clone()),
            (r#"{"photoTakenTime":"123"}"#, empty.clone()),
            (r#"{"people":{"name":"Ada"}}"#, empty.clone()),
            (
                r#"{"people":["Ada",null,{"name":null},{"name":1},{"name":" "},{}]}"#,
                empty.clone(),
            ),
            (r#"{"people":[{"name":"Ada"}]}"#, with(|s| s.people = vec!["Ada".into()])),
            (r#"{"trashed":"true","archived":1}"#, empty.clone()),
            (r#"{"trashed":false,"archived":null}"#, empty.clone()),
            (r#"{"trashed":true}"#, with(|s| s.trashed = true)),
            (r#"{"archived":true}"#, with(|s| s.archived = true)),
            (r#"{"googlePhotosOrigin":"fromPartnerSharing"}"#, empty.clone()),
            (r#"{"googlePhotosOrigin":{}}"#, empty.clone()),
            (r#"{"googlePhotosOrigin":{"fromPartnerSharing":null}}"#, empty.clone()),
            (r#"{"googlePhotosOrigin":{"fromPartnerSharing":false}}"#, empty.clone()),
            (
                r#"{"googlePhotosOrigin":{"fromPartnerSharing":true}}"#,
                with(|s| s.partner = true),
            ),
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
