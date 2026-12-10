//! Sidecar v1 (design doc §5.3): one JSON file per asset.
//!
//! Byte-stability rules, frozen with v1:
//!
//! * UTF-8, two-space pretty printing, one trailing newline.
//! * Keys in the order of the struct fields below; unknown top-level keys are
//!   preserved and written after the known ones, sorted.
//! * An absent optional value is **omitted**, never written as `null`.
//!   Readers accept `null` as absent.
//! * Floats are written in shortest round-trip form. The extractor rounds
//!   coordinates before they get here, so re-serialising never changes them.

use crate::{AssetId, ContentHash, FormatError, LocalDateTime, Locator, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SIDECAR_VERSION: u32 = 1;

/// Blob roles. Stored as plain strings so that a newer writer can add roles
/// without making older readers fail.
pub mod role {
    pub const PRIMARY: &str = "primary";
    pub const LIVE_VIDEO: &str = "live_video";
    pub const RAW: &str = "raw";
    pub const EDITED: &str = "edited";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sidecar {
    pub v: u32,
    pub asset_id: AssetId,
    pub imported_at: Timestamp,
    pub extractor: u32,
    pub blobs: Vec<BlobEntry>,
    #[serde(default)]
    pub exif: Exif,
    #[serde(default)]
    pub sources: Vec<Source>,
    /// Top-level keys this build does not know. Kept so that rewriting a
    /// sidecar written by a newer version does not drop its data.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlobEntry {
    pub role: String,
    pub content_hash: ContentHash,
    pub size: u64,
    pub mime: String,
    pub locator: Locator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
}

/// Facts read out of the file itself. Never edited by users: their
/// corrections go to the journal as `field.set`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Exif {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_local: Option<LocalDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_offset_min: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gps: Option<Gps>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_make: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Apple's content identifier: the same on a Live Photo's picture and its video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_identifier: Option<String>,
    /// Of a video (from extractor 4): how far to turn the stored frames clockwise to show them
    /// upright, 90, 180 or 270 degrees, from the video track's display matrix. Absent when no turn
    /// is needed, or the matrix is not a plain quarter turn. A picture's turn is `orientation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<u16>,
    /// Of a picture (from extractor 5). Its keys follow `rotation`, last in `exif`.
    #[serde(flatten)]
    pub exposure: Exposure,
}

/// How a picture was taken, from its EXIF. Each key is written only when the file has it; zero
/// means unknown for all but the bias. Fractional numbers are rounded to 2 decimals (an iPhone's
/// f/1.78 and 6.86 mm stay as written); the exposure time is the file's fraction in lowest terms.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Exposure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_model: Option<String>,
    /// The physical focal length, not the 35 mm equivalent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<f64>,
    /// The 35 mm equivalent, whole millimetres, as the file states it: 26 for an iPhone's 4.25 mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_35mm: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f_number: Option<f64>,
    /// Seconds: `"1/500"`, `"2"`, `"13/10"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_bias_ev: Option<f64>,
}

impl Exposure {
    /// Round to the 2 decimals the format stores. `None` for a value that is not finite; `-0.0`
    /// becomes `0.0`.
    pub fn rounded(v: f64) -> Option<f64> {
        let r = (v * 100.0).round() / 100.0;
        r.is_finite().then_some(r + 0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Gps {
    pub lat: f64,
    pub lon: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<f64>,
}

impl Gps {
    /// Round to the precision the format stores: 1e-7 degrees (about a
    /// centimetre) and 0.1 m. Returns `None` for out-of-range or non-finite
    /// input.
    pub fn rounded(lat: f64, lon: f64, alt: Option<f64>) -> Option<Self> {
        if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 || lon.abs() > 180.0 {
            return None;
        }
        let r = |v: f64, scale: f64| (v * scale).round() / scale;
        Some(Self {
            lat: r(lat, 1e7),
            lon: r(lon, 1e7),
            alt: alt.filter(|a| a.is_finite()).map(|a| r(a, 10.0)),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub kind: String,
    pub at: Timestamp,
}

/// What is left at a sidecar's key after its asset was merged into another
/// one. The file never moves; rebuild turns it into an alias.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stub {
    pub v: u32,
    pub asset_id: AssetId,
    pub merged_into: AssetId,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SidecarFile {
    Asset(Box<Sidecar>),
    Stub(Stub),
}

fn pretty(value: &impl Serialize) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(value).expect("sidecar serialises");
    out.push(b'\n');
    out
}

fn check_version(found: u64) -> Result<(), FormatError> {
    if found == 0 || found > SIDECAR_VERSION as u64 {
        return Err(FormatError::Version {
            what: "sidecar",
            found,
            max: SIDECAR_VERSION,
        });
    }
    Ok(())
}

impl Sidecar {
    pub fn to_bytes(&self) -> Vec<u8> {
        pretty(self)
    }

    pub fn primary(&self) -> Option<&BlobEntry> {
        self.blobs.iter().find(|b| b.role == role::PRIMARY)
    }

    fn validate(&self) -> Result<(), FormatError> {
        if self.blobs.is_empty() {
            return Err(FormatError::Invalid(format!("sidecar {} lists no blobs", self.asset_id)));
        }
        if self.blobs.iter().filter(|b| b.role == role::PRIMARY).count() != 1 {
            return Err(FormatError::Invalid(format!(
                "sidecar {} must have exactly one primary blob",
                self.asset_id
            )));
        }
        Ok(())
    }
}

impl Stub {
    pub fn to_bytes(&self) -> Vec<u8> {
        pretty(self)
    }
}

impl SidecarFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let v = value
            .get("v")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| FormatError::Invalid("sidecar has no version field `v`".into()))?;
        check_version(v)?;
        if value.get("merged_into").is_some_and(|m| !m.is_null()) {
            return Ok(Self::Stub(serde_json::from_value(value)?));
        }
        let sidecar: Sidecar = serde_json::from_value(value)?;
        sidecar.validate()?;
        Ok(Self::Asset(Box::new(sidecar)))
    }

    pub fn asset_id(&self) -> &AssetId {
        match self {
            Self::Asset(s) => &s.asset_id,
            Self::Stub(s) => &s.asset_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Sidecar {
        Sidecar {
            v: 1,
            asset_id: AssetId::parse("01JDXK3M8Q4T7W2N5R9B6C0FHZ").unwrap(),
            imported_at: Timestamp::parse("2026-11-25T08:12:44Z").unwrap(),
            extractor: 1,
            blobs: vec![BlobEntry {
                role: role::PRIMARY.into(),
                content_hash: ContentHash::from_bytes(&[0xab; 32]),
                size: 2_481_923,
                mime: "image/heic".into(),
                locator: Locator::from_raw("p:2019/06/20190612-083100-abababab.heic"),
                original_name: Some("IMG_1234.HEIC".into()),
            }],
            exif: Exif {
                captured_local: LocalDateTime::parse("2019-06-12T08:31:00"),
                captured_offset_min: Some(480),
                gps: Gps::rounded(22.278_300_04, 114.174_700_01, Some(12.04)),
                ..Exif::default()
            },
            sources: vec![Source {
                kind: "dir".into(),
                at: Timestamp::parse("2026-11-25T08:12:44Z").unwrap(),
            }],
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn bytes_are_stable_across_a_round_trip() {
        let a = sample().to_bytes();
        let SidecarFile::Asset(parsed) = SidecarFile::parse(&a).unwrap() else {
            panic!()
        };
        assert_eq!(parsed.to_bytes(), a);
        assert!(a.ends_with(b"}\n"));
        let text = String::from_utf8(a).unwrap();
        assert!(!text.contains("null"), "absent values are omitted:\n{text}");
        assert!(text.contains("\"lat\": 22.2783,"), "{text}");
        assert!(text.contains("\"alt\": 12.0"), "{text}");
    }

    #[test]
    fn golden_bytes() {
        // Frozen with sidecar v1. If this test fails, the on-disk format changed.
        let expected = r#"{
  "v": 1,
  "asset_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ",
  "imported_at": "2026-11-25T08:12:44Z",
  "extractor": 1,
  "blobs": [
    {
      "role": "primary",
      "content_hash": "abababababababababababababababababababababababababababababababab",
      "size": 2481923,
      "mime": "image/heic",
      "locator": "p:2019/06/20190612-083100-abababab.heic",
      "original_name": "IMG_1234.HEIC"
    }
  ],
  "exif": {
    "captured_local": "2019-06-12T08:31:00",
    "captured_offset_min": 480,
    "gps": {
      "lat": 22.2783,
      "lon": 114.1747,
      "alt": 12.0
    }
  },
  "sources": [
    {
      "kind": "dir",
      "at": "2026-11-25T08:12:44Z"
    }
  ]
}
"#;
        assert_eq!(String::from_utf8(sample().to_bytes()).unwrap(), expected);
    }

    #[test]
    fn a_content_identifier_is_written_last_in_exif_and_only_when_present() {
        // Added to sidecar v1 with extractor 3: a new optional key, after every
        // key `golden_bytes` froze. If this test fails, the on-disk format changed.
        let mut sidecar = sample();
        sidecar.exif.duration_ms = Some(2800);
        sidecar.exif.content_identifier = Some("5A1B2C3D-0000-4000-8000-123456789ABC".into());
        let expected = r#"{
  "v": 1,
  "asset_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ",
  "imported_at": "2026-11-25T08:12:44Z",
  "extractor": 1,
  "blobs": [
    {
      "role": "primary",
      "content_hash": "abababababababababababababababababababababababababababababababab",
      "size": 2481923,
      "mime": "image/heic",
      "locator": "p:2019/06/20190612-083100-abababab.heic",
      "original_name": "IMG_1234.HEIC"
    }
  ],
  "exif": {
    "captured_local": "2019-06-12T08:31:00",
    "captured_offset_min": 480,
    "gps": {
      "lat": 22.2783,
      "lon": 114.1747,
      "alt": 12.0
    },
    "duration_ms": 2800,
    "content_identifier": "5A1B2C3D-0000-4000-8000-123456789ABC"
  },
  "sources": [
    {
      "kind": "dir",
      "at": "2026-11-25T08:12:44Z"
    }
  ]
}
"#;
        let bytes = sidecar.to_bytes();
        assert_eq!(String::from_utf8(bytes.clone()).unwrap(), expected);
        let SidecarFile::Asset(parsed) = SidecarFile::parse(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(parsed.to_bytes(), bytes);

        sidecar.exif.content_identifier = None;
        let text = String::from_utf8(sidecar.to_bytes()).unwrap();
        assert!(!text.contains("content_identifier"), "{text}");
    }

    #[test]
    fn a_rotation_is_written_last_in_exif_and_only_when_present() {
        // Added to sidecar v1 with extractor 4: a new optional key, after every key
        // written before it. If this test fails, the on-disk format changed.
        let mut sidecar = sample();
        sidecar.blobs[0].mime = "video/quicktime".into();
        sidecar.exif.duration_ms = Some(2800);
        sidecar.exif.content_identifier = Some("5A1B2C3D-0000-4000-8000-123456789ABC".into());
        sidecar.exif.rotation = Some(90);
        let text = String::from_utf8(sidecar.to_bytes()).unwrap();
        assert!(
            text.contains("    \"content_identifier\": \"5A1B2C3D-0000-4000-8000-123456789ABC\",\n    \"rotation\": 90\n  },"),
            "{text}"
        );
        let SidecarFile::Asset(parsed) = SidecarFile::parse(text.as_bytes()).unwrap() else {
            panic!()
        };
        assert_eq!(parsed.exif.rotation, Some(90));
        assert_eq!(parsed.to_bytes(), text.as_bytes());

        sidecar.exif.rotation = None;
        let without = String::from_utf8(sidecar.to_bytes()).unwrap();
        assert!(!without.contains("rotation"), "{without}");
        assert!(
            without.contains("\"content_identifier\": \"5A1B2C3D-0000-4000-8000-123456789ABC\"\n  },"),
            "{without}"
        );
    }

    #[test]
    fn lens_and_exposure_are_written_last_in_exif_and_only_when_present() {
        // Added to sidecar v1 with extractor 5: new optional keys, after every key written
        // before them. If this test fails, the on-disk format changed.
        let mut sidecar = sample();
        sidecar.exif.content_identifier = Some("5A1B2C3D-0000-4000-8000-123456789ABC".into());
        sidecar.exif.rotation = Some(90);
        sidecar.exif.exposure = Exposure {
            lens_model: Some("iPhone 8 back camera 3.99mm f/1.8".into()),
            focal_length_mm: Some(3.99),
            focal_length_35mm: Some(28),
            f_number: Some(1.8),
            exposure_time: Some("1/500".into()),
            iso: Some(20),
            exposure_bias_ev: Some(0.0),
        };
        let expected = r#"{
  "v": 1,
  "asset_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ",
  "imported_at": "2026-11-25T08:12:44Z",
  "extractor": 1,
  "blobs": [
    {
      "role": "primary",
      "content_hash": "abababababababababababababababababababababababababababababababab",
      "size": 2481923,
      "mime": "image/heic",
      "locator": "p:2019/06/20190612-083100-abababab.heic",
      "original_name": "IMG_1234.HEIC"
    }
  ],
  "exif": {
    "captured_local": "2019-06-12T08:31:00",
    "captured_offset_min": 480,
    "gps": {
      "lat": 22.2783,
      "lon": 114.1747,
      "alt": 12.0
    },
    "content_identifier": "5A1B2C3D-0000-4000-8000-123456789ABC",
    "rotation": 90,
    "lens_model": "iPhone 8 back camera 3.99mm f/1.8",
    "focal_length_mm": 3.99,
    "focal_length_35mm": 28,
    "f_number": 1.8,
    "exposure_time": "1/500",
    "iso": 20,
    "exposure_bias_ev": 0.0
  },
  "sources": [
    {
      "kind": "dir",
      "at": "2026-11-25T08:12:44Z"
    }
  ]
}
"#;
        let bytes = sidecar.to_bytes();
        assert_eq!(String::from_utf8(bytes.clone()).unwrap(), expected);
        let SidecarFile::Asset(parsed) = SidecarFile::parse(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(parsed.exif, sidecar.exif);
        assert_eq!(parsed.to_bytes(), bytes);

        // Each key stands alone: one known fact is written as that one key.
        sidecar.exif.exposure = Exposure {
            iso: Some(100),
            ..Exposure::default()
        };
        let text = String::from_utf8(sidecar.to_bytes()).unwrap();
        assert!(text.contains("    \"rotation\": 90,\n    \"iso\": 100\n  },"), "{text}");
        for key in [
            "lens_model",
            "focal_length_mm",
            "focal_length_35mm",
            "f_number",
            "exposure_time",
            "exposure_bias_ev",
        ] {
            assert!(!text.contains(key), "{key} in {text}");
        }

        // Without them the bytes are those written before extractor 5, and `null` is absent.
        sidecar.exif.exposure = Exposure::default();
        let without = String::from_utf8(sidecar.to_bytes()).unwrap();
        assert!(without.contains("    \"rotation\": 90\n  },"), "{without}");
        let json = r#"{"v":1,"asset_id":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","imported_at":"2026-11-25T08:12:44Z",
            "extractor":4,
            "blobs":[{"role":"primary","content_hash":"abababababababababababababababababababababababababababababababab",
                      "size":1,"mime":"image/jpeg","locator":"p:undated/abababababab.jpg"}],
            "exif":{"lens_model":null,"focal_length_35mm":null,"f_number":null,"iso":null,"exposure_bias_ev":null}}"#;
        let SidecarFile::Asset(s) = SidecarFile::parse(json.as_bytes()).unwrap() else {
            panic!()
        };
        assert_eq!(s.exif, Exif::default());
    }

    #[test]
    fn exposure_numbers_keep_two_decimals_and_no_negative_zero() {
        assert_eq!(Exposure::rounded(1_244_236.0 / 699_009.0), Some(1.78));
        assert_eq!(Exposure::rounded(343.0 / 50.0), Some(6.86));
        assert_eq!(Exposure::rounded(35.0), Some(35.0));
        assert_eq!(Exposure::rounded(-1.0 / 3.0), Some(-0.33));
        assert_eq!(Exposure::rounded(2.0 / 3.0), Some(0.67));
        let tiny = Exposure::rounded(-0.004).unwrap();
        assert!(tiny == 0.0 && tiny.is_sign_positive(), "{tiny}");
        assert_eq!(Exposure::rounded(f64::NAN), None);
        assert_eq!(Exposure::rounded(f64::INFINITY), None);
    }

    #[test]
    fn null_reads_as_absent_and_unknown_keys_survive() {
        let json = r#"{"v":1,"asset_id":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","imported_at":"2026-11-25T08:12:44Z",
            "extractor":1,"future_field":{"x":1},
            "blobs":[{"role":"primary","content_hash":"abababababababababababababababababababababababababababababababab",
                      "size":1,"mime":"image/png","locator":"p:undated/abababababab.png","original_name":null}],
            "exif":{"duration_ms":null,"content_identifier":null,"something_new":7}}"#;
        let SidecarFile::Asset(s) = SidecarFile::parse(json.as_bytes()).unwrap() else {
            panic!()
        };
        assert_eq!(s.blobs[0].original_name, None);
        assert_eq!(s.exif.duration_ms, None);
        assert_eq!(s.exif.content_identifier, None);
        let text = String::from_utf8(s.to_bytes()).unwrap();
        assert!(text.contains("\"future_field\""), "{text}");
    }

    #[test]
    fn stub_and_bad_versions() {
        let stub = Stub {
            v: 1,
            asset_id: AssetId::parse("01JDXK3M8Q4T7W2N5R9B6C0FHZ").unwrap(),
            merged_into: AssetId::parse("01JDXK3M8Q4T7W2N5R9B6C0FHY").unwrap(),
        };
        assert_eq!(SidecarFile::parse(&stub.to_bytes()).unwrap(), SidecarFile::Stub(stub));
        let newer = r#"{"v":2,"asset_id":"01JDXK3M8Q4T7W2N5R9B6C0FHZ"}"#;
        assert!(matches!(
            SidecarFile::parse(newer.as_bytes()),
            Err(FormatError::Version { .. })
        ));
        assert!(SidecarFile::parse(b"{}").is_err());
        assert!(SidecarFile::parse(b"not json").is_err());
    }

    #[test]
    fn rejects_sidecar_without_exactly_one_primary() {
        let mut s = sample();
        s.blobs[0].role = role::LIVE_VIDEO.into();
        assert!(SidecarFile::parse(&s.to_bytes()).is_err());
    }
}
