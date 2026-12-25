//! `fotela reextract` (design doc §5.3): read the facts of older sidecars
//! again with the current extractor.
//!
//! Only the importer writes sidecars; this is the importer's second reason to
//! rewrite one, after an [`EXTRACTOR_VERSION`] bump. A sidecar is rewritten
//! only in its `exif` section and `extractor` field; everything else is kept
//! as it was, unknown keys included. Paths never move.
//!
//! What a version bump is meant to change is spelled out in
//! [`may_change`]. An asset whose facts would change in any other way is left
//! at its old version and listed, so that a person looks before, say, a
//! capture time or an orientation changes under the timeline.
//!
//! Crash safety is the import's: the `.importing` marker is put down before
//! the first sidecar is rewritten and removed after the index has them all,
//! so an interrupted run makes the next writer re-read every sidecar, and
//! `serve` refuses to open in between.

use crate::instance::IMPORTING;
use crate::rebuild::read_sidecar;
use crate::{Instance, Result, failpoint};
use fotela_index as index;
use fotela_media::Sniff;
use fotela_protocol::sidecar::role;
use fotela_protocol::{EXTRACTOR_VERSION, Exif, Exposure, SidecarFile, SidecarKey};
use fotela_store::DocScope;
use std::io::{Read, Seek, SeekFrom};

/// How many rewritten sidecars go into the index in one transaction.
const BATCH: usize = 500;

/// One asset that was not rewritten, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Held {
    pub asset_id: String,
    pub sidecar: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ReextractReport {
    /// False for a dry run.
    pub applied: bool,
    /// The extractor version sidecars are brought to.
    pub extractor: u32,
    /// Asset sidecars looked at (merge stubs are not counted).
    pub sidecars: u64,
    /// Already at this version.
    pub current: u64,
    /// Written by a newer extractor than this program's; left alone.
    pub newer: u64,
    /// Rewritten (or, in a dry run, to be rewritten).
    pub rewritten: u64,
    /// Of those: had no size, now have one.
    pub size_filled: u64,
    /// Of those: had a size, and the file header gives another.
    pub size_corrected: u64,
    /// Of those: gained Apple's content identifier.
    pub identifier_filled: u64,
    /// Of those: a video that gained its rotation.
    pub rotation_filled: u64,
    /// Of those: a picture that gained its lens and exposure.
    pub exposure_filled: u64,
    /// Would have changed in a way this version is not meant to change.
    pub held: Vec<Held>,
    /// The original or the sidecar could not be read, or the original no
    /// longer matches its hash (`fotela verify --full` says more).
    pub unreadable: Vec<Held>,
}

/// The fields a sidecar written by extractor `from` may have changed on its
/// way to [`EXTRACTOR_VERSION`]:
///
/// * from 1 (what version 2 brought): width and height, and only to a value
///   (never from one to none);
/// * from 1 or 2 (what version 3 brought): the content identifier, and only
///   from none to a value;
/// * from 1, 2 or 3 (what version 4 brought): a video's rotation, and only
///   from none to a value;
/// * from 1 to 4 (what version 5 brought): a picture's lens and exposure, and
///   only where it had none of them.
fn may_change(from: u32, old: &Exif, new: &Exif) -> std::result::Result<(), Vec<&'static str>> {
    let mut a = old.clone();
    let mut b = new.clone();
    let mut changed = Vec::new();
    let size_changed = if from < 2 {
        new.width.is_none() != new.height.is_none() || (new.width.is_none() && old.width.is_some())
    } else {
        (old.width, old.height) != (new.width, new.height)
    };
    if size_changed {
        changed.push("width/height");
    }
    (a.width, a.height, b.width, b.height) = (None, None, None, None);
    if old.content_identifier.is_some() && old.content_identifier != new.content_identifier {
        changed.push("content_identifier");
    }
    (a.content_identifier, b.content_identifier) = (None, None);
    if old.rotation.is_some() && old.rotation != new.rotation {
        changed.push("rotation");
    }
    (a.rotation, b.rotation) = (None, None);
    if old.exposure != Exposure::default() && old.exposure != new.exposure {
        changed.push("lens and exposure");
    }
    (a.exposure, b.exposure) = (Exposure::default(), Exposure::default());
    if a.captured_local != b.captured_local {
        changed.push("captured_local");
    }
    if a.captured_offset_min != b.captured_offset_min {
        changed.push("captured_offset_min");
    }
    if a.orientation != b.orientation {
        changed.push("orientation");
    }
    if a.gps != b.gps {
        changed.push("gps");
    }
    if a.camera_make != b.camera_make {
        changed.push("camera_make");
    }
    if a.camera_model != b.camera_model {
        changed.push("camera_model");
    }
    if a.duration_ms != b.duration_ms {
        changed.push("duration_ms");
    }
    if changed.is_empty() && a != b {
        changed.push("another field");
    }
    if changed.is_empty() { Ok(()) } else { Err(changed) }
}

impl Instance {
    /// Bring the sidecars of library `slug` to the current extractor. With
    /// `apply` false nothing is written anywhere.
    pub fn reextract(&self, slug: &str, apply: bool) -> Result<ReextractReport> {
        self.writable()?;
        let lib = self.library(slug)?.clone();
        let id = &lib.library_id;
        let scope = DocScope::Library(id.clone());
        let mut report = ReextractReport {
            applied: apply,
            extractor: EXTRACTOR_VERSION,
            ..Default::default()
        };

        let keys: Vec<SidecarKey> = self.meta().list_sidecars(id)?.collect::<std::result::Result<_, _>>()?;
        let mut marked = false;
        let mut pending: Vec<(SidecarKey, SidecarFile)> = Vec::new();
        let flush = |pending: &mut Vec<(SidecarKey, SidecarFile)>| -> Result<()> {
            if pending.is_empty() {
                return Ok(());
            }
            self.index().tx(|conn| -> Result<()> {
                for (key, file) in pending.iter() {
                    index::put_sidecar(conn, id, key, file)?;
                }
                Ok(())
            })?;
            pending.clear();
            Ok(())
        };

        for key in keys {
            let unreadable = |asset_id: &str, reason: String| Held {
                asset_id: asset_id.to_owned(),
                sidecar: key.to_string(),
                reason,
            };
            let parsed = read_sidecar(self.meta(), id, &key)?;
            let mut sidecar = match parsed {
                Some(Ok(SidecarFile::Asset(s))) => s,
                Some(Ok(SidecarFile::Stub(_))) => continue,
                Some(Err(e)) => {
                    report.sidecars += 1;
                    report
                        .unreadable
                        .push(unreadable("", format!("the sidecar cannot be read: {e}")));
                    continue;
                }
                None => continue,
            };
            report.sidecars += 1;
            let asset_id = sidecar.asset_id.to_string();
            if sidecar.extractor == EXTRACTOR_VERSION {
                report.current += 1;
                continue;
            }
            if sidecar.extractor > EXTRACTOR_VERSION {
                report.newer += 1;
                continue;
            }
            let Some(primary) = sidecar.blobs.iter().find(|b| b.role == role::PRIMARY).cloned() else {
                report
                    .unreadable
                    .push(unreadable(&asset_id, "the sidecar lists no primary blob".into()));
                continue;
            };

            // Facts are read only from content that is what the sidecar says
            // it is: a damaged original must not rewrite them.
            let mut reader = match self.blobs().open(id, &primary.locator) {
                Ok(r) => r,
                Err(e) => {
                    report
                        .unreadable
                        .push(unreadable(&asset_id, format!("the original cannot be opened: {e}")));
                    continue;
                }
            };
            let mut hasher = blake3::Hasher::new();
            let mut buf = vec![0u8; 1 << 16];
            let read = loop {
                match reader.read(&mut buf) {
                    Ok(0) => break Ok(()),
                    Ok(n) => {
                        hasher.update(&buf[..n]);
                    }
                    Err(e) => break Err(e),
                }
            };
            if let Err(e) = read.and_then(|()| reader.seek(SeekFrom::Start(0)).map(|_| ())) {
                report
                    .unreadable
                    .push(unreadable(&asset_id, format!("the original cannot be read: {e}")));
                continue;
            }
            if hasher.finalize().to_hex().as_str() != primary.content_hash.as_str() {
                report.unreadable.push(unreadable(
                    &asset_id,
                    "the original no longer matches its recorded hash".into(),
                ));
                continue;
            }
            let kind = match fotela_media::sniff(&mut reader) {
                Ok(Sniff::Supported(kind)) if kind.mime == primary.mime => kind,
                Ok(Sniff::Supported(kind)) => {
                    report.held.push(unreadable(
                        &asset_id,
                        format!("its type now reads as {}, not {}", kind.mime, primary.mime),
                    ));
                    continue;
                }
                Ok(_) => {
                    report
                        .held
                        .push(unreadable(&asset_id, "its type is no longer recognised".into()));
                    continue;
                }
                Err(e) => {
                    report
                        .unreadable
                        .push(unreadable(&asset_id, format!("the original cannot be read: {e}")));
                    continue;
                }
            };
            let exif = fotela_media::extract(&mut reader, &kind);
            if let Err(fields) = may_change(sidecar.extractor, &sidecar.exif, &exif) {
                report
                    .held
                    .push(unreadable(&asset_id, format!("would change {}", fields.join(", "))));
                continue;
            }

            report.rewritten += 1;
            match (sidecar.exif.width, exif.width) {
                (None, Some(_)) => report.size_filled += 1,
                (Some(_), Some(_)) if (sidecar.exif.width, sidecar.exif.height) != (exif.width, exif.height) => {
                    report.size_corrected += 1
                }
                _ => {}
            }
            if sidecar.exif.content_identifier.is_none() && exif.content_identifier.is_some() {
                report.identifier_filled += 1;
            }
            if sidecar.exif.rotation.is_none() && exif.rotation.is_some() {
                report.rotation_filled += 1;
            }
            if sidecar.exif.exposure == Exposure::default() && exif.exposure != Exposure::default() {
                report.exposure_filled += 1;
            }
            if !apply {
                continue;
            }
            if !marked {
                self.meta()
                    .put_doc(&scope, IMPORTING, self.env.clock.now().to_string().as_bytes())?;
                marked = true;
            }
            sidecar.exif = exif;
            sidecar.extractor = EXTRACTOR_VERSION;
            self.meta().put_sidecar(id, &key, &sidecar.to_bytes())?;
            failpoint::hit("reextract.sidecar_one");
            pending.push((key, SidecarFile::Asset(sidecar)));
            if pending.len() >= BATCH {
                flush(&mut pending)?;
            }
        }
        failpoint::hit("reextract.sidecars");
        flush(&mut pending)?;
        if marked {
            self.meta().delete_doc(&scope, IMPORTING)?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_protocol::LocalDateTime;

    fn dated() -> Exif {
        Exif {
            captured_local: LocalDateTime::parse("2019-06-12T08:31:00"),
            orientation: Some(6),
            ..Default::default()
        }
    }

    #[test]
    fn a_size_may_be_filled_in_or_corrected_and_nothing_else_may_change() {
        let old = dated();
        let filled = Exif {
            width: Some(64),
            height: Some(48),
            ..dated()
        };
        assert_eq!(may_change(1, &old, &filled), Ok(()));
        let corrected = Exif {
            width: Some(32),
            height: Some(24),
            ..dated()
        };
        assert_eq!(may_change(1, &filled, &corrected), Ok(()));
        assert_eq!(may_change(1, &old, &old), Ok(()));

        assert_eq!(may_change(1, &filled, &old), Err(vec!["width/height"]));
        let turned = Exif {
            orientation: Some(1),
            ..filled.clone()
        };
        assert_eq!(may_change(1, &filled, &turned), Err(vec!["orientation"]));
        let undated = Exif {
            captured_local: None,
            ..filled.clone()
        };
        assert_eq!(may_change(1, &filled, &undated), Err(vec!["captured_local"]));
    }

    #[test]
    fn from_version_2_only_the_content_identifier_may_appear() {
        let old = Exif {
            width: Some(64),
            height: Some(48),
            ..dated()
        };
        let with = |id: &str| Exif {
            content_identifier: Some(id.into()),
            ..old.clone()
        };
        let a = with("5A1B2C3D-0000-4000-8000-123456789ABC");
        let b = with("5A1B2C3D-0000-4000-8000-000000000000");
        for from in [1, 2] {
            assert_eq!(may_change(from, &old, &old), Ok(()), "from {from}");
            assert_eq!(may_change(from, &old, &a), Ok(()), "from {from}");
            assert_eq!(may_change(from, &a, &a), Ok(()), "from {from}");
            assert_eq!(may_change(from, &a, &old), Err(vec!["content_identifier"]), "from {from}");
            assert_eq!(may_change(from, &a, &b), Err(vec!["content_identifier"]), "from {from}");
        }
        // The size is version 2's to change: a sidecar already there keeps it.
        let resized = Exif {
            width: Some(32),
            height: Some(24),
            ..a.clone()
        };
        assert_eq!(may_change(1, &old, &resized), Ok(()));
        assert_eq!(may_change(2, &old, &resized), Err(vec!["width/height"]));
        let unsized_ = Exif {
            width: None,
            height: None,
            ..old.clone()
        };
        assert_eq!(may_change(2, &unsized_, &old), Err(vec!["width/height"]));
        let turned = Exif {
            orientation: Some(1),
            ..a.clone()
        };
        assert_eq!(may_change(2, &old, &turned), Err(vec!["orientation"]));
    }

    #[test]
    fn from_version_3_only_a_rotation_may_appear() {
        let clip = Exif {
            width: Some(1920),
            height: Some(1080),
            duration_ms: Some(2500),
            ..Default::default()
        };
        let turned = |degrees: u16| Exif {
            rotation: Some(degrees),
            ..clip.clone()
        };
        for from in [1, 2, 3] {
            assert_eq!(may_change(from, &clip, &clip), Ok(()), "from {from}");
            assert_eq!(may_change(from, &clip, &turned(90)), Ok(()), "from {from}");
            assert_eq!(may_change(from, &turned(90), &turned(90)), Ok(()), "from {from}");
            assert_eq!(may_change(from, &turned(90), &clip), Err(vec!["rotation"]), "from {from}");
            assert_eq!(
                may_change(from, &turned(90), &turned(270)),
                Err(vec!["rotation"]),
                "from {from}"
            );
        }
        let longer = Exif {
            duration_ms: Some(2600),
            ..turned(90)
        };
        assert_eq!(may_change(3, &clip, &longer), Err(vec!["duration_ms"]));
    }

    #[test]
    fn from_version_4_only_lens_and_exposure_may_appear() {
        let photo = Exif {
            width: Some(64),
            height: Some(48),
            ..dated()
        };
        let shot = |iso: u32| Exif {
            exposure: Exposure {
                lens_model: Some("RF35mm F1.8 MACRO IS STM".into()),
                f_number: Some(4.0),
                iso: Some(iso),
                ..Default::default()
            },
            ..photo.clone()
        };
        let mut equivalent = shot(100);
        equivalent.exposure.focal_length_35mm = Some(56);
        for from in [1, 2, 3, 4] {
            assert_eq!(may_change(from, &photo, &photo), Ok(()), "from {from}");
            assert_eq!(may_change(from, &photo, &shot(100)), Ok(()), "from {from}");
            assert_eq!(may_change(from, &photo, &equivalent), Ok(()), "from {from}");
            assert_eq!(may_change(from, &shot(100), &shot(100)), Ok(()), "from {from}");
            // The seven keys come as one: a sidecar that has some keeps them, even to gain another.
            assert_eq!(
                may_change(from, &shot(100), &equivalent),
                Err(vec!["lens and exposure"]),
                "from {from}"
            );
            assert_eq!(
                may_change(from, &shot(100), &photo),
                Err(vec!["lens and exposure"]),
                "from {from}"
            );
            assert_eq!(
                may_change(from, &shot(100), &shot(200)),
                Err(vec!["lens and exposure"]),
                "from {from}"
            );
        }
        let turned = Exif {
            orientation: Some(1),
            ..shot(100)
        };
        assert_eq!(may_change(4, &photo, &turned), Err(vec!["orientation"]));
    }
}
