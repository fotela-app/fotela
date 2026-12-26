//! Parsing one Takeout album file. Google translates its name, so it is told
//! by what is in it, and read as defensively as a sidecar.

use serde_json::Value;

use super::sidecar::timestamp_seconds;

/// The description Google gives the albums it makes of a day's uploads.
const AUTOMATIC: &str = "Album for automatically uploaded content from cameras and mobile devices";

/// How a year folder's name begins: the languages other tools list, not
/// checked on exports.
const YEAR_PREFIXES: [&str; 9] = [
    "Photos from",
    "Fotos del",
    "Fotos de",
    "Fotos von",
    "Foto da",
    "Foto's van",
    "Foto_s van",
    "Photos de",
    "תמונות משנת",
];

/// What an album file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    /// `title`, trimmed; empty when there is none.
    pub title: String,
    /// `date.timestamp`: seconds since the epoch, UTC.
    pub date: Option<i64>,
    /// A description a person wrote: not empty, and not Google's own sentence.
    pub described: bool,
    /// How many `enrichments` and `sharedAlbumComments` there are together.
    pub texts: u64,
    /// The description is Google's sentence for a day's uploads.
    automatic: bool,
}

/// What an album is, as far as its file tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Album,
    Day,
    Year,
    Untitled,
}

/// `None` when this is no album file.
pub fn parse(bytes: &[u8]) -> Option<Album> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let top = value.as_object()?;
    let obj = match top.get("albumData").and_then(Value::as_object) {
        Some(data) => data,
        None => {
            let shaped = !top.contains_key("photoTakenTime")
                && top.get("title").is_some_and(Value::is_string)
                && ["description", "access", "date"].iter().any(|k| top.contains_key(*k));
            shaped.then_some(top)?
        }
    };
    let text = |key: &str| obj.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default();
    let entries = |key: &str| obj.get(key).and_then(Value::as_array).map_or(0, |list| list.len() as u64);
    let description = text("description");
    let automatic = description == AUTOMATIC;
    Some(Album {
        title: text("title").to_owned(),
        date: obj.get("date").and_then(|d| d.get("timestamp")).and_then(timestamp_seconds),
        described: !description.is_empty() && !automatic,
        texts: entries("enrichments") + entries("sharedAlbumComments"),
        automatic,
    })
}

impl Album {
    /// The first that holds: a day, a year, untitled, else an album.
    pub fn kind(&self) -> Kind {
        if self.automatic || is_day(&self.title) {
            Kind::Day
        } else if is_year(&self.title) {
            Kind::Year
        } else if self.title.is_empty() {
            Kind::Untitled
        } else {
            Kind::Album
        }
    }

    /// The title, a line feed, and the date's seconds (nothing when there is none).
    pub fn key(&self) -> String {
        let date = self.date.map(|d| d.to_string()).unwrap_or_default();
        format!("{}\n{date}", self.title)
    }
}

/// A title of the form `9999-99-99`.
fn is_day(title: &str) -> bool {
    title.len() == 10
        && title.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// Whether a folder of this name, or an album of this title, is one Google makes for a year.
pub fn is_year(name: &str) -> bool {
    YEAR_PREFIXES.iter().any(|prefix| {
        let Some(year) = name.strip_prefix(prefix).and_then(|rest| rest.strip_prefix(' ')) else {
            return false;
        };
        year.len() == 4
            && year.bytes().all(|b| b.is_ascii_digit())
            && ["18", "19", "20"].iter().any(|century| year.starts_with(century))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(title: &str, date: Option<i64>, described: bool, texts: u64) -> Album {
        Album {
            title: title.to_owned(),
            date,
            described,
            texts,
            automatic: false,
        }
    }

    #[test]
    fn an_album_file_of_either_shape_is_read() {
        let table: Vec<(&str, Album)> = vec![
            (
                r#"{"title":" Lakeside ","description":" Two days out ","access":"protected",
                    "date":{"timestamp":"1436036400","formatted":"..."},
                    "enrichments":[{},{}],"sharedAlbumComments":[{}]}"#,
                album("Lakeside", Some(1436036400), true, 3),
            ),
            (
                r#"{"albumData":{"title":"Lakeside","description":"","date":{"timestamp":"5"},"enrichments":[{}]}}"#,
                album("Lakeside", Some(5), false, 1),
            ),
            (r#"{"albumData":{}}"#, album("", None, false, 0)),
            (
                r#"{"title":"Lakeside","access":"protected"}"#,
                album("Lakeside", None, false, 0),
            ),
            (
                r#"{"title":"Lakeside","date":{"timestamp":"soon"},"enrichments":{},"sharedAlbumComments":"x"}"#,
                album("Lakeside", None, false, 0),
            ),
        ];
        for (json, expected) in table {
            assert_eq!(parse(json.as_bytes()), Some(expected), "{json}");
        }
    }

    #[test]
    fn what_is_no_album_file_is_none() {
        let inputs = [
            r#"{"title":"IMG_0001.jpg","description":"","photoTakenTime":{"timestamp":"1"}}"#,
            r#"{"title":"x"}"#,
            r#"{"title":5,"description":""}"#,
            r#"{"description":""}"#,
            r#"{"albumData":"x"}"#,
            r#"[{"title":"x","access":""}]"#,
            r#"{"title":"x","access":"#,
            "",
        ];
        for json in inputs {
            assert_eq!(parse(json.as_bytes()), None, "{json}");
        }
    }

    #[test]
    fn days_years_and_untitled_ones_are_told_from_albums() {
        let automatic = format!(r#"{{"title":"Saturday","description":"{AUTOMATIC}"}}"#);
        let table: Vec<(&str, Kind)> = vec![
            (&automatic, Kind::Day),
            (r#"{"title":"2019-06-12","access":""}"#, Kind::Day),
            (r#"{"title":"Photos from 2019","access":""}"#, Kind::Year),
            (r#"{"title":"Fotos del 2019","access":""}"#, Kind::Year),
            (r#"{"title":"תמונות משנת 2019","access":""}"#, Kind::Year),
            (r#"{"title":"  ","access":""}"#, Kind::Untitled),
            (r#"{"albumData":{}}"#, Kind::Untitled),
            (r#"{"title":"Paris 2019","access":""}"#, Kind::Album),
            (r#"{"title":"2019-06-1x","access":""}"#, Kind::Album),
        ];
        for (json, expected) in table {
            assert_eq!(parse(json.as_bytes()).map(|a| a.kind()), Some(expected), "{json}");
        }
        assert!(!parse(automatic.as_bytes()).is_some_and(|a| a.described));
    }

    #[test]
    fn a_year_folder_is_a_known_beginning_and_a_year() {
        for name in ["Photos from 1899", "Fotos de 2019", "Foto's van 2001", "Photos de 2024"] {
            assert!(is_year(name), "{name}");
        }
        for name in [
            "Paris 2019",
            "Photos from 1700",
            "Photos from 201",
            "Photos from 20190",
            "Photos from 2019 ",
            "Photos from2019",
            "Photos from ２０１９",
            "Photos from",
            "",
        ] {
            assert!(!is_year(name), "{name}");
        }
    }

    #[test]
    fn a_key_is_the_title_and_the_date() {
        assert_eq!(album("Lakeside", Some(-5), false, 0).key(), "Lakeside\n-5");
        assert_eq!(album("Lakeside", None, true, 2).key(), "Lakeside\n");
    }
}
