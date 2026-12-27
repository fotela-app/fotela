//! `instance.json` and `library.json`.

use crate::{FORMAT_VERSION, FormatError, InstanceId, LibraryId, Slug, Timestamp};
use serde::{Deserialize, Serialize};

/// Chosen at `init`, never switched in place (plan D1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Plain,
    Encrypted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceDoc {
    pub format_version: u32,
    pub instance_id: InstanceId,
    pub mode: Mode,
    pub created_at: Timestamp,
    /// The originals of its libraries are, all or some, in a storage that `config.toml` names, and
    /// a server that does not know it would miss them. Absent where they are in the data directory.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub originals_elsewhere: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryDoc {
    pub v: u32,
    pub library_id: LibraryId,
    pub slug: Slug,
    pub name: String,
    pub created_at: Timestamp,
    /// For an external library: the absolute path of the folder its
    /// originals live in, which belongs to the user and is never written to.
    /// Absent for a library whose originals are inside the data directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_root: Option<String>,
}

fn pretty(value: &impl Serialize) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(value).expect("document serialises");
    out.push(b'\n');
    out
}

impl InstanceDoc {
    pub fn to_bytes(&self) -> Vec<u8> {
        pretty(self)
    }

    /// Refuses a directory written by a newer format: no attempt to read it.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let found = value
            .get("format_version")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| FormatError::Invalid("instance.json has no format_version".into()))?;
        if found == 0 || found > FORMAT_VERSION as u64 {
            return Err(FormatError::Version {
                what: "data directory format",
                found,
                max: FORMAT_VERSION,
            });
        }
        Ok(serde_json::from_value(value)?)
    }
}

impl LibraryDoc {
    pub fn to_bytes(&self) -> Vec<u8> {
        pretty(self)
    }
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let doc: Self = serde_json::from_slice(bytes)?;
        if doc.v != 1 {
            return Err(FormatError::Version {
                what: "library.json",
                found: doc.v as u64,
                max: 1,
            });
        }
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_newer_format() {
        let doc = InstanceDoc {
            format_version: FORMAT_VERSION,
            instance_id: InstanceId::from_u128(7),
            mode: Mode::Plain,
            created_at: Timestamp::from_unix_seconds(0),
            originals_elsewhere: false,
        };
        assert_eq!(InstanceDoc::parse(&doc.to_bytes()).unwrap(), doc);
        let newer = String::from_utf8(doc.to_bytes())
            .unwrap()
            .replace("\"format_version\": 1", "\"format_version\": 2");
        assert!(matches!(
            InstanceDoc::parse(newer.as_bytes()),
            Err(FormatError::Version { .. })
        ));
    }

    #[test]
    fn that_the_originals_are_elsewhere_is_one_line_more_and_else_nothing_is_said() {
        let here = InstanceDoc {
            format_version: FORMAT_VERSION,
            instance_id: InstanceId::from_u128(7),
            mode: Mode::Encrypted,
            created_at: Timestamp::from_unix_seconds(0),
            originals_elsewhere: false,
        };
        let text = "{
  \"format_version\": 1,
  \"instance_id\": \"00000000000000000000000007\",
  \"mode\": \"encrypted\",
  \"created_at\": \"1970-01-01T00:00:00Z\"
}
";
        assert_eq!(String::from_utf8(here.to_bytes()).unwrap(), text);
        assert_eq!(InstanceDoc::parse(text.as_bytes()).unwrap(), here);
        let elsewhere = InstanceDoc {
            originals_elsewhere: true,
            ..here
        };
        let text = text.replace("Z\"\n", "Z\",\n  \"originals_elsewhere\": true\n");
        assert_eq!(String::from_utf8(elsewhere.to_bytes()).unwrap(), text);
        assert_eq!(InstanceDoc::parse(text.as_bytes()).unwrap(), elsewhere);
    }

    fn library(external_root: Option<&str>) -> LibraryDoc {
        LibraryDoc {
            v: 1,
            library_id: LibraryId::from_u128(7),
            slug: Slug::parse("family").unwrap(),
            name: "Family".into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: external_root.map(str::to_owned),
        }
    }

    /// `library.json` as every build before this field wrote it.
    const BEFORE: &str = "{
  \"v\": 1,
  \"library_id\": \"00000000000000000000000007\",
  \"slug\": \"family\",
  \"name\": \"Family\",
  \"created_at\": \"1970-01-01T00:00:00Z\"
}
";

    const EXTERNAL: &str = "{
  \"v\": 1,
  \"library_id\": \"00000000000000000000000007\",
  \"slug\": \"family\",
  \"name\": \"Family\",
  \"created_at\": \"1970-01-01T00:00:00Z\",
  \"external_root\": \"/Volumes/Photos/Trips\"
}
";

    #[test]
    fn a_library_without_an_external_root_is_written_exactly_as_before() {
        assert_eq!(String::from_utf8(library(None).to_bytes()).unwrap(), BEFORE);
    }

    #[test]
    fn an_external_root_is_the_last_key_and_reads_back() {
        let doc = library(Some("/Volumes/Photos/Trips"));
        assert_eq!(String::from_utf8(doc.to_bytes()).unwrap(), EXTERNAL);
        assert_eq!(LibraryDoc::parse(EXTERNAL.as_bytes()).unwrap(), doc);
    }

    #[test]
    fn a_null_external_root_reads_as_absent() {
        let null = EXTERNAL.replace("\"/Volumes/Photos/Trips\"", "null");
        assert_eq!(LibraryDoc::parse(null.as_bytes()).unwrap(), library(None));
    }

    #[test]
    fn a_library_json_written_before_this_field_still_reads() {
        assert_eq!(LibraryDoc::parse(BEFORE.as_bytes()).unwrap(), library(None));
    }
}
