//! The files of a source: which of them the library has, and bringing in the others.
//!
//! Reading, hashing and staging happen on the importer's own thread; the hands are asked twice for
//! a batch, briefly: for what the library has of these names and sizes, and to import what was
//! staged.
//!
//! In a check, names, sizes and what the source says of the time decide, and the numbers are an
//! estimate. It opens a file only where the library has several of its name and size, which a guess
//! would mix up. An import compares contents.

use super::report::Files;
use super::{Hands, STOPPED, Setup};
use crate::import::PURGED;
use crate::{Error, FileOutcome, Result, Skipped, StagedFile};
use fotela_index::NamedFile;
use fotela_protocol::ContentHash;
use fotela_sources::{FileRef, Found, Source, Stop, Trouble, When};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::time::Duration;

/// Where the content of a photo is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Place {
    /// An asset of the library that is not in the trash.
    Asset(String),
    /// In a check, a photo that would be new: the source's id of the first file of it.
    New(String),
}

/// What a check takes for one content: the same name, size and time taken.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Likeness {
    name: String,
    size: u64,
    taken: Option<When>,
}

/// Why the files ended early.
pub(super) enum Ended {
    /// The source has no more to give; what is said of the photos already here still holds.
    Source(Stop),
    /// No room, or the person had enough: nothing more is written.
    Here(String),
}

pub(super) struct Pass<'a, H: Hands> {
    pub hands: &'a H,
    pub source: &'a dyn Source,
    pub setup: &'a Setup,
    pub apply: bool,
    pub files: Files,
    /// Contents this run brought.
    fresh: HashSet<ContentHash>,
    /// In a check, which new photo each new file belongs to.
    coming: HashMap<Likeness, String>,
}

/// What reading one file gave.
enum Got<T> {
    Some(T),
    Unreadable(String),
    Ended(Ended),
}

/// A reader that remembers that reading failed: staging fails for either side, and only a
/// failure to write is the library's trouble.
struct Watched<R> {
    inner: R,
    failed: Option<String>,
}

impl<R: Read> Read for Watched<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let got = self.inner.read(buf);
        if let Err(e) = &got
            && e.kind() != std::io::ErrorKind::Interrupted
        {
            self.failed = Some(format!("cannot be read: {e}"));
        }
        got
    }
}

fn wrong_length(file: &FileRef, len: u64) -> Option<String> {
    if len > file.size {
        Some(format!("more than the {} bytes announced came", file.size))
    } else {
        (len < file.size).then(|| format!("{len} bytes came where {} were announced", file.size))
    }
}

/// One byte past what was announced is enough to know that there is more: no more is read, so a
/// source cannot fill the disk past the room made for it.
fn bounded(reader: impl Read, file: &FileRef) -> impl Read {
    reader.take(file.size.saturating_add(1))
}

impl<'a, H: Hands> Pass<'a, H> {
    pub fn new(hands: &'a H, source: &'a dyn Source, setup: &'a Setup, apply: bool, photos: &[Found]) -> Self {
        let mut files = Files::default();
        for photo in photos {
            files.total += photo.files.len() as u64;
            if let Some(reason) = &photo.left_out {
                files.leave_out(reason, photo.files.len() as u64);
            }
        }
        Self {
            hands,
            source,
            setup,
            apply,
            files,
            fresh: HashSet::new(),
            coming: HashMap::new(),
        }
    }

    /// Some photos: where each one's files are now (in a check, would be). The answer is as long as
    /// `photos`, also when the pass ended among them.
    pub fn batch(&mut self, photos: &[&Found], go_on: &mut dyn FnMut() -> bool) -> Result<(Vec<Vec<Place>>, Option<Ended>)> {
        let mut places: Vec<Vec<Place>> = vec![Vec::new(); photos.len()];
        let names: Vec<(String, u64)> = photos
            .iter()
            .flat_map(|p| p.files.iter().map(|f| (f.name.clone(), f.size)))
            .collect();
        let lib = self.setup.lib.clone();
        let mut known = self
            .hands
            .run(move |inst| {
                let conn = inst.index().conn();
                names
                    .iter()
                    .map(|(name, size)| Ok(fotela_index::blobs_named(conn, &lib, name, *size)?))
                    .collect::<Result<Vec<Vec<NamedFile>>>>()
            })?
            .into_iter();

        if !self.apply {
            let mut found = photos.iter().zip(&mut places);
            let ended = found.find_map(|(photo, places)| self.foresee(photo, &mut known, places));
            return Ok((places, ended));
        }

        // What the library has: by name and size, then by content.
        let mut ended = None;
        let mut wanted: Vec<Vec<&FileRef>> = vec![Vec::new(); photos.len()];
        'photos: for (at, photo) in photos.iter().enumerate() {
            for file in &photo.files {
                let named = known.next().expect("one answer per file");
                if named.is_empty() {
                    wanted[at].push(file);
                    continue;
                }
                let hash = match self.hash(file) {
                    Got::Some(hash) => hash,
                    Got::Unreadable(why) => {
                        self.unreadable(file, why);
                        continue;
                    }
                    Got::Ended(why) => {
                        // Half a photo waits for the next run.
                        wanted[at].clear();
                        ended = Some(why);
                        break 'photos;
                    }
                };
                match named.iter().find(|n| n.content_hash == hash) {
                    Some(there) => {
                        self.count_known(&there.content_hash, there.trashed);
                        if !there.trashed {
                            places[at].push(Place::Asset(there.asset_id.clone()));
                        }
                    }
                    None => wanted[at].push(file),
                }
            }
        }
        match self.bring_in(&wanted, &mut places, go_on)? {
            // Trouble with the library's disk outweighs a source that has stopped.
            here @ Some(Ended::Here(_)) => ended = here,
            more => ended = ended.or(more),
        }
        Ok((places, ended))
    }

    /// Where the files of one photo would go. `known`: what the library has of each one's name and
    /// size. An answer: the source has stopped.
    fn foresee(
        &mut self,
        photo: &Found,
        known: &mut impl Iterator<Item = Vec<NamedFile>>,
        places: &mut Vec<Place>,
    ) -> Option<Ended> {
        // The new photo these files would make, as far as one of them is new.
        let mut mine: Option<String> = None;
        for file in &photo.files {
            let named = known.next().expect("one answer per file");
            let there = if named.len() > 1 {
                // The library keeps a content once: these are different photos.
                match self.hash(file) {
                    Got::Some(hash) => named.iter().find(|n| n.content_hash == hash),
                    Got::Unreadable(why) => {
                        self.unreadable(file, why);
                        continue;
                    }
                    Got::Ended(why) => return Some(why),
                }
            } else {
                named.first()
            };
            if let Some(there) = there {
                self.count_known(&there.content_hash, there.trashed);
                if !there.trashed {
                    places.push(Place::Asset(there.asset_id.clone()));
                }
                continue;
            }
            let like = Likeness {
                name: file.name.clone(),
                size: file.size,
                taken: photo.given.taken.as_ref().map(|t| t.when),
            };
            // A picture and its video are one new photo. A copy is where its content first went,
            // and takes nothing beside it there: it is not imported.
            let place = match self.coming.get(&like) {
                Some(first) => {
                    self.files.another_copy += 1;
                    first.clone()
                }
                None => {
                    self.files.new += 1;
                    self.files.new_bytes += file.size;
                    let key = mine.get_or_insert_with(|| file.id.clone()).clone();
                    self.coming.insert(like, key.clone());
                    key
                }
            };
            let place = Place::New(place);
            if !places.contains(&place) {
                places.push(place);
            }
        }
        None
    }

    /// Stage these files and have them imported, one inner list as one unit.
    fn bring_in(
        &mut self,
        wanted: &[Vec<&FileRef>],
        places: &mut [Vec<Place>],
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Ended>> {
        let bytes = wanted.iter().flatten().fold(0u64, |sum, f| sum.saturating_add(f.size));
        if wanted.iter().all(Vec::is_empty) {
            return Ok(None);
        }
        if let Some(why) = self.setup.no_room_for(bytes)? {
            return Ok(Some(Ended::Here(why)));
        }
        let _promised = loop {
            if let Some(promised) = self.setup.stores.promise(&self.setup.lib, bytes)? {
                break promised;
            }
            if !self.hands.are_moved() {
                return Ok(Some(Ended::Here(format!(
                    "{}. `fotela serve` moves it",
                    Error::StorageBehind
                ))));
            }
            if !go_on() {
                return Ok(Some(Ended::Here(STOPPED.into())));
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        let mut ended = None;
        let mut units: Vec<Vec<StagedFile>> = Vec::new();
        // For every staged file its photo and its reference, in the order of the units.
        let mut of: Vec<(usize, &FileRef)> = Vec::new();
        'photos: for (at, files) in wanted.iter().enumerate() {
            let mut unit = Vec::new();
            for file in files {
                match self.stage(file) {
                    Got::Some(staged) => {
                        unit.push(staged);
                        of.push((at, file));
                    }
                    Got::Unreadable(why) => self.unreadable(file, why),
                    // The disk is in trouble: what was staged is let go, not written on.
                    Got::Ended(Ended::Here(why)) => return Ok(Some(Ended::Here(why))),
                    Got::Ended(why) => {
                        // Half a photo waits for the next run.
                        of.truncate(of.len() - unit.len());
                        ended = Some(why);
                        break 'photos;
                    }
                }
            }
            units.push(unit);
        }
        let lib = self.setup.lib.clone();
        let (told, trashed) = self.hands.run(move |inst| {
            let mut told = inst.import_staged(&lib, units)?;
            // A second copy of a content the library had is answered without its asset.
            let assets: HashMap<ContentHash, String> = told
                .iter()
                .filter_map(|t| Some((t.content_hash.clone()?, t.asset_id.clone()?)))
                .collect();
            for t in told.iter_mut().filter(|t| t.asset_id.is_none()) {
                t.asset_id = t.content_hash.as_ref().and_then(|h| assets.get(h).cloned());
            }
            let ids: Vec<String> = told.iter().filter_map(|t| t.asset_id.clone()).collect();
            let trashed = fotela_index::trashed_among(inst.index().conn(), &lib, &ids)?;
            Ok((told, trashed))
        })?;
        for ((at, file), told) in of.into_iter().zip(told) {
            let shown = |reason: String| Skipped {
                path: file.id.clone(),
                reason,
            };
            match told.outcome {
                FileOutcome::Imported => {
                    self.files.new += 1;
                    self.files.new_bytes += file.size;
                    self.fresh.extend(told.content_hash);
                }
                FileOutcome::Duplicate => {
                    let trashed = told.asset_id.as_ref().is_some_and(|a| trashed.contains(a));
                    let hash = told.content_hash.expect("known for a duplicate");
                    self.count_known(&hash, trashed);
                    if trashed {
                        continue;
                    }
                }
                FileOutcome::Skipped(why) if why == PURGED => self.files.purged += 1,
                FileOutcome::Skipped(why) => self.files.not_a_photo.push(shown(why)),
                FileOutcome::Failed(why) => self.files.unreadable.push(shown(why)),
            }
            places[at].extend(told.asset_id.map(Place::Asset));
        }
        Ok(ended)
    }

    fn count_known(&mut self, hash: &ContentHash, trashed: bool) {
        if trashed {
            self.files.in_trash += 1;
        } else if self.fresh.contains(hash) {
            self.files.another_copy += 1;
        } else {
            self.files.already_there += 1;
        }
    }

    fn unreadable(&mut self, file: &FileRef, reason: String) {
        self.files.unreadable.push(Skipped {
            path: file.id.clone(),
            reason,
        });
    }

    fn hash(&self, file: &FileRef) -> Got<ContentHash> {
        let mut reader = match self.source.open(file) {
            Ok(r) => bounded(r, file),
            Err(Trouble::This(why)) => return Got::Unreadable(why),
            Err(Trouble::Stop(why)) => return Got::Ended(Ended::Source(why)),
        };
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut len = 0u64;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    hasher.update(&buf[..n]);
                    len += n as u64;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return self.broken(file, format!("cannot be read: {e}")),
            }
        }
        match wrong_length(file, len) {
            Some(why) => Got::Unreadable(why),
            None => Got::Some(ContentHash::from_bytes(hasher.finalize().as_bytes())),
        }
    }

    /// Reading a file broke off. When that was because the whole source has gone, the file is not
    /// unreadable but not reached: the source is asked for it once more.
    fn broken<T>(&self, file: &FileRef, why: String) -> Got<T> {
        match self.source.open(file) {
            Err(Trouble::Stop(gone)) => Got::Ended(Ended::Source(gone)),
            _ => Got::Unreadable(why),
        }
    }

    fn stage(&self, file: &FileRef) -> Got<StagedFile> {
        let inner = match self.source.open(file) {
            Ok(r) => r,
            Err(Trouble::This(why)) => return Got::Unreadable(why),
            Err(Trouble::Stop(why)) => return Got::Ended(Ended::Source(why)),
        };
        let mut reader = Watched {
            inner: bounded(inner, file),
            failed: None,
        };
        match self.setup.area.stage(&self.setup.lib, &mut reader) {
            Ok(staged) => match wrong_length(file, staged.len()) {
                Some(why) => Got::Unreadable(why),
                None => Got::Some(StagedFile {
                    name: file.name.clone(),
                    staged,
                }),
            },
            Err(e) => match reader.failed {
                Some(why) => self.broken(file, why),
                None => Got::Ended(Ended::Here(format!("the library's disk cannot be written to: {e}"))),
            },
        }
    }
}
