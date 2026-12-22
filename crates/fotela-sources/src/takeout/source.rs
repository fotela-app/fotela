//! The Google Takeout source: an unpacked export, its photos with what Google knew of them, and
//! its albums.
//!
//! An export may be in several parts, each unpacked into a folder of its own. In each, the *root*
//! is the folder that holds Google Photos' folders: one for each year, day and album, with a JSON
//! file beside each photo and, for an album, one more that names it. Folders at the same path
//! below their roots are one folder of the export.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use fotela_protocol::Gps;

use super::album::{self, Album, Kind, is_year};
use super::pair::pair;
use super::sidecar::{self, Sidecar};
use super::{DATE_NEAR_UPLOAD, NEAR_UPLOAD_SECONDS};
use crate::{About, AlbumRef, FileRef, Found, Given, Item, Overview, Source, Stop, Taken, Trouble, When};

/// The id is kept with what was imported, so it never changes.
pub const ABOUT: About = About {
    id: "takeout",
    service: "Google Photos",
};

/// How an edited copy's name ends, in the languages of Google's exports.
const EDITED: [&str; 12] = [
    "-edited",
    "-edytowane",
    "-bearbeitet",
    "-bewerkt",
    "-編集済み",
    "-编辑",
    "-modificato",
    "-modifié",
    "-ha editado",
    "-editada",
    "-editado",
    "-editat",
];
const PICTURES: [&str; 6] = ["heic", "heif", "jpg", "jpeg", "png", "webp"];
const IN_BIN: &str = "in Google's bin";
const AN_EDITED_COPY: &str = "an edited copy; the original comes along";

/// A Takeout being read.
pub struct Takeout {
    folder: PathBuf,
    /// The roots of the export's parts, below the chosen folder. Found by `look`.
    roots: Vec<PathBuf>,
    /// The folders of the export that `next` has yet to hand over, in order.
    queue: VecDeque<Folder>,
    /// What is said at the end.
    tally: Tally,
}

/// One folder of the export: the folders at one path below their roots.
struct Folder {
    /// Its own name, which tells a year's folder from an album.
    name: String,
    parts: Vec<Part>,
}

/// One folder on disk.
struct Part {
    /// Below the chosen folder.
    dir: PathBuf,
    /// The names of its files, hidden ones and symbolic links not among them.
    names: Vec<OsString>,
}

/// What one JSON file says, read either way. One that cannot be read says nothing.
#[derive(Default)]
struct Json {
    sidecar: Option<Sidecar>,
    album: Option<Album>,
}

/// The JSON files of one folder of the export, each read at most once.
struct Jsons<'a> {
    folder: &'a Path,
    read: RefCell<HashMap<PathBuf, Rc<Json>>>,
}

impl Jsons<'_> {
    /// `path` is below the chosen folder.
    fn get(&self, path: PathBuf) -> Rc<Json> {
        let folder = self.folder;
        let mut read = self.read.borrow_mut();
        let json = read.entry(path).or_insert_with_key(|path| {
            let bytes = std::fs::read(folder.join(path)).ok();
            Rc::new(bytes.map_or_else(Json::default, |b| Json {
                sidecar: sidecar::parse(&b),
                album: album::parse(&b),
            }))
        });
        Rc::clone(json)
    }
}

/// One file that is no JSON.
struct Media {
    /// Which of the folder's parts it is in.
    part: usize,
    name: String,
    /// Its path below the chosen folder, with `/`.
    id: String,
    /// The JSON file that describes it: its part and name.
    json: Option<(usize, String)>,
    left_out: Option<&'static str>,
}

/// The numbers of the sentences at the end.
#[derive(Debug, Default)]
struct Tally {
    no_albums: u64,
    untitled: u64,
    several: u64,
    described: u64,
    texts: u64,
    archived: u64,
    no_json: u64,
    orphans: u64,
    unreadable: u64,
}

impl Tally {
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        let mut say = |n: u64, one: &str, many: &str| {
            if n > 0 {
                notes.push(counted(n, one, many));
            }
        };
        say(
            self.no_albums,
            "folder is no album: Google made it for a day or a year",
            "folders are no albums: Google made them for a day or a year",
        );
        say(
            self.untitled,
            "album has no title and is not made",
            "albums have no title and are not made",
        );
        say(
            self.several,
            "folder holds more than one album file; the first gave the album its name",
            "folders hold more than one album file; the first gave the album its name",
        );
        if self.described > 0 || self.texts > 0 {
            let albums = counted(self.described, "album has a description", "albums have a description");
            let texts = counted(self.texts, "text or comment is", "texts and comments are");
            notes.push(format!("{albums}, and {texts} in albums; fotela has no place for them"));
        }
        let mut say = |n: u64, one: &str, many: &str| {
            if n > 0 {
                notes.push(counted(n, one, many));
            }
        };
        say(
            self.archived,
            "photo was in Google's archive; fotela has none, so it is among the others",
            "photos were in Google's archive; fotela has none, so they are among the others",
        );
        say(
            self.no_json,
            "photo has no JSON file: it comes with what is in the photo itself",
            "photos have no JSON file: they come with what is in the photo itself",
        );
        say(
            self.orphans,
            "JSON file belongs to no photo here: is a part of the export missing?",
            "JSON files belong to no photo here: is a part of the export missing?",
        );
        say(
            self.unreadable,
            "file has a name that cannot be read",
            "files have a name that cannot be read",
        );
        notes
    }
}

/// `1 photo`, `2 photos`: the number with the words that go with it.
fn counted(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn is_json(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".json")
}

/// A name as its stem and its extension in small letters.
fn split(name: &str) -> (&str, String) {
    name.rsplit_once('.')
        .map_or((name, String::new()), |(stem, ext)| (stem, ext.to_ascii_lowercase()))
}

fn is_video(extension: &str) -> bool {
    matches!(extension, "mp4" | "mov" | "m4v" | "mp")
        || extension
            .strip_prefix("mp~")
            .is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
}

/// For the stem of an edited copy, the stem its original has.
fn original_of(stem: &str) -> Option<String> {
    // `(<k>)` stands behind the ending, and the original has it too.
    let counter = stem
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once('('))
        .filter(|(_, k)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
        .map_or(0, |(_, k)| k.len() + 2);
    let (base, counter) = stem.split_at(stem.len() - counter);
    let rest = EDITED.iter().find_map(|ending| base.strip_suffix(ending))?;
    Some(format!("{rest}{counter}"))
}

/// A path below the chosen folder with `/`; `None` when a name in it is not UTF-8.
fn slashed(path: &Path) -> Option<String> {
    let names: Option<Vec<&str>> = path.components().map(|c| c.as_os_str().to_str()).collect();
    Some(names?.join("/"))
}

/// Whether this folder is Google's: the JSON of a photo is proof. An album file is none: other
/// programs write JSON files with a title and a description too.
fn is_google(dir: &Path, names: &[OsString]) -> bool {
    let names: Vec<String> = names.iter().filter_map(|n| n.to_str().map(str::to_owned)).collect();
    let of_a_photo = |name: &String| {
        let bytes = std::fs::read(dir.join(name)).ok();
        bytes.and_then(|b| sidecar::parse(&b)).is_some_and(|s| s.is_photo)
    };
    // One that lies beside its photo is nearly always the proof, so the others are seldom read.
    let paired = pair(&names, |_| None);
    paired.values().any(of_a_photo) || names.iter().filter(|n| is_json(n)).any(of_a_photo)
}

/// Only the outermost of folders inside one another.
fn outermost(roots: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let inside = |root: &&PathBuf| root.ancestors().skip(1).any(|a| roots.contains(a));
    roots.iter().filter(|r| !inside(r)).cloned().collect()
}

impl Takeout {
    /// Only remembers the folder: nothing is read before `look`.
    pub fn new(folder: &Path) -> Takeout {
        Takeout {
            folder: folder.to_owned(),
            roots: Vec::new(),
            queue: VecDeque::new(),
            tally: Tally::default(),
        }
    }

    /// Every folder below the chosen one, with the names of its files.
    fn walk(&self) -> Result<BTreeMap<PathBuf, Vec<OsString>>, Stop> {
        let mut dirs: BTreeMap<PathBuf, Vec<OsString>> = BTreeMap::new();
        let walker = walkdir::WalkDir::new(&self.folder)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
        for entry in walker {
            let entry = entry.map_err(|e| {
                let path = e.path().unwrap_or(&self.folder).display().to_string();
                Stop(format!("{path} cannot be read: {e}"))
            })?;
            let relative = entry.path().strip_prefix(&self.folder).unwrap_or(entry.path());
            if entry.file_type().is_dir() {
                dirs.entry(relative.to_owned()).or_default();
            } else if entry.file_type().is_file() && entry.depth() > 0 {
                let parent = relative.parent().unwrap_or(Path::new("")).to_owned();
                dirs.entry(parent).or_default().push(entry.file_name().to_owned());
            }
        }
        Ok(dirs)
    }

    /// The roots of the export's parts.
    fn find_roots(&self, dirs: &BTreeMap<PathBuf, Vec<OsString>>) -> BTreeSet<PathBuf> {
        let found: BTreeSet<PathBuf> = dirs
            .iter()
            .filter(|(dir, names)| is_google(&self.folder.join(dir), names))
            .map(|(dir, _)| dir.parent().unwrap_or(Path::new("")).to_owned())
            .collect();
        let found = outermost(&found);
        // A part may hold photos only: its root is known by its name and depth.
        let like: BTreeSet<(usize, Option<&std::ffi::OsStr>)> =
            found.iter().map(|r| (r.components().count(), r.file_name())).collect();
        let all = dirs
            .keys()
            .filter(|d| like.contains(&(d.components().count(), d.file_name())))
            .cloned()
            .collect();
        outermost(&all)
    }

    /// The photos of one folder of the export.
    fn photos(&self, folder: &Folder, tally: &mut Tally) -> Vec<Item> {
        let jsons = Jsons {
            folder: &self.folder,
            read: RefCell::default(),
        };
        // The names that can be told by an id, in order, part by part.
        let mut names: Vec<Vec<String>> = Vec::new();
        let mut ids: Vec<String> = Vec::new();
        for part in &folder.parts {
            let dir = slashed(&part.dir);
            let mut readable: Vec<String> = part.names.iter().filter_map(|n| n.to_str().map(str::to_owned)).collect();
            if dir.is_none() {
                readable.clear();
            }
            tally.unreadable += (part.names.len() - readable.len()) as u64;
            readable.sort();
            names.push(readable);
            ids.push(dir.unwrap_or_default());
        }

        // Each file's JSON: in its own part, else in the folder's parts taken together.
        let mut whole: BTreeMap<&str, Option<usize>> = BTreeMap::new();
        for (i, part) in names.iter().enumerate() {
            for name in part {
                whole.entry(name).and_modify(|at| *at = None).or_insert(Some(i));
            }
        }
        let title = |i: usize, name: &str| jsons.get(folder.parts[i].dir.join(name)).sidecar.as_ref()?.title.clone();
        let together: Vec<String> = whole
            .iter()
            .filter(|(_, at)| at.is_some())
            .map(|(name, _)| (*name).to_owned())
            .collect();
        let across = if names.len() > 1 {
            pair(&together, |n| title(whole.get(n).copied().flatten()?, n))
        } else {
            BTreeMap::new()
        };
        let mut media: Vec<Media> = Vec::new();
        for (i, part) in names.iter().enumerate() {
            let own = pair(part, |n| title(i, n));
            let stems: BTreeSet<&str> = part.iter().filter(|n| !is_json(n)).map(|n| split(n).0).collect();
            for name in part.iter().filter(|n| !is_json(n)) {
                let json = own.get(name).map(|json| (i, json.clone())).or_else(|| {
                    // Only a name that is in one part was paired there.
                    let json = across.get(name).filter(|_| whole.get(name.as_str()) == Some(&Some(i)))?;
                    Some((whole.get(json.as_str()).copied().flatten()?, json.clone()))
                });
                let binned = json.as_ref().is_some_and(|(at, json)| {
                    let read = jsons.get(folder.parts[*at].dir.join(json));
                    read.sidecar.as_ref().is_some_and(|s| s.trashed)
                });
                let edited = original_of(split(name).0).is_some_and(|stem| stems.contains(stem.as_str()));
                media.push(Media {
                    part: i,
                    name: name.clone(),
                    id: if ids[i].is_empty() {
                        name.clone()
                    } else {
                        format!("{}/{name}", ids[i])
                    },
                    json,
                    left_out: binned.then_some(IN_BIN).or(edited.then_some(AN_EDITED_COPY)),
                });
            }
        }
        media.sort_by(|a, b| (&a.name, a.part).cmp(&(&b.name, b.part)));
        let videos = live_videos(&mut media);
        let with_a_picture: BTreeSet<usize> = videos.values().copied().collect();

        let used: BTreeSet<(usize, &str)> = media
            .iter()
            .filter_map(|m| m.json.as_ref().map(|(at, json)| (*at, json.as_str())))
            .collect();
        // What no photo has is an album file, or the JSON of a photo that is not here.
        let mut albums: Vec<Vec<(String, Album)>> = names.iter().map(|_| Vec::new()).collect();
        for (i, part) in names.iter().enumerate() {
            for name in part.iter().filter(|n| is_json(n) && !used.contains(&(i, n.as_str()))) {
                let json = jsons.get(folder.parts[i].dir.join(name));
                match &json.album {
                    Some(album) => albums[i].push((name.clone(), album.clone())),
                    None => tally.orphans += u64::from(json.sidecar.as_ref().is_some_and(|s| s.is_photo)),
                }
            }
        }
        let several = albums.iter().any(|part| part.iter().any(|(_, a)| a.key() != part[0].1.key()));
        let album = albums.iter().find_map(|part| {
            let named = part.iter().find(|(name, _)| name == "metadata.json");
            named.or(part.first()).map(|(_, album)| album)
        });

        let coming = media.iter().any(|m| m.left_out.is_none());
        let mut in_album = None;
        if coming {
            tally.several += u64::from(several);
            match album.map(|a| (a, a.kind())) {
                _ if is_year(&folder.name) => tally.no_albums += 1,
                Some((_, Kind::Day | Kind::Year)) => tally.no_albums += 1,
                Some((_, Kind::Untitled)) => tally.untitled += 1,
                Some((album, Kind::Album)) => {
                    tally.described += u64::from(album.described);
                    tally.texts += album.texts;
                    in_album = Some(AlbumRef {
                        key: album.key(),
                        title: album.title.clone(),
                    });
                }
                None => {}
            }
        }

        let mut items = Vec::new();
        for (at, photo) in media.iter().enumerate() {
            // It goes with its picture.
            if with_a_picture.contains(&at) {
                continue;
            }
            let json = photo
                .json
                .as_ref()
                .map(|(i, json)| jsons.get(folder.parts[*i].dir.join(json)));
            let said = json.as_ref().and_then(|j| j.sidecar.as_ref());
            let mut given = said.map_or_else(Given::default, given);
            given.albums.extend(in_album.clone());
            // What is left out is not counted: an edited copy, and what is in the bin.
            if photo.left_out.is_none() {
                tally.archived += u64::from(said.is_some_and(|s| s.archived));
                tally.no_json += u64::from(photo.json.is_none());
            }
            let video = videos.get(&at).map(|&v| &media[v]).filter(|_| photo.left_out.is_none());
            items.push(Item::Photo(Found {
                key: photo.id.clone(),
                files: std::iter::once(photo)
                    .chain(video)
                    .map(|m| self.file_ref(&folder.parts[m.part].dir, m))
                    .collect(),
                given,
                left_out: photo.left_out.map(str::to_owned),
            }));
        }
        items
    }

    /// One file of a photo. Its size is 0 when it cannot be asked.
    fn file_ref(&self, dir: &Path, media: &Media) -> FileRef {
        let path = self.folder.join(dir).join(&media.name);
        FileRef {
            id: media.id.clone(),
            name: media.name.clone(),
            size: path.metadata().map_or(0, |m| m.len()),
        }
    }

    /// Where a path of the export is on disk. The export was written by somebody else, so a path
    /// that would lead out of the folder is refused.
    fn resolve(&self, id: &str) -> Result<PathBuf, Trouble> {
        let leaves = || Trouble::This("its path leaves the export".into());
        let relative = Path::new(id);
        if !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(leaves());
        }
        let cannot = |e: std::io::Error| Trouble::This(format!("cannot be opened: {e}"));
        // Both sides are resolved, so that a symbolic link is judged by where it leads.
        let root = self.folder.canonicalize().map_err(cannot)?;
        let path = root.join(relative).canonicalize().map_err(cannot)?;
        if path.starts_with(&root) { Ok(path) } else { Err(leaves()) }
    }
}

/// Put Live Photos together: the answer is, for a picture's place in `media`, its video's. The
/// video of a picture in the bin is left out with it and is in the answer too.
fn live_videos(media: &mut [Media]) -> BTreeMap<usize, usize> {
    let mut pictures: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    for (at, m) in media.iter().enumerate() {
        let (stem, extension) = split(&m.name);
        if PICTURES.contains(&extension.as_str()) {
            pictures.entry((m.part, stem)).or_default().push(at);
        }
    }
    let mut videos: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (at, m) in media.iter().enumerate() {
        let (stem, extension) = split(&m.name);
        if !is_video(&extension) || m.left_out.is_some() {
            continue;
        }
        // `PXL_1.MP` belongs to `PXL_1.MP.jpg`: the whole name may be the picture's stem.
        let found: Vec<usize> = [stem, m.name.as_str()]
            .iter()
            .filter_map(|s| pictures.get(&(m.part, *s)))
            .flatten()
            .copied()
            .collect();
        if let [picture] = found[..]
            && (m.json.is_none() || m.json == media[picture].json)
        {
            videos.entry(picture).or_default().push(at);
        }
    }
    let mut together = BTreeMap::new();
    for (picture, videos) in videos {
        let [video] = videos[..] else { continue };
        match media[picture].left_out {
            None => {
                together.insert(picture, video);
            }
            // Left out for the same reason, and on its own: a `Found` has one reason for all.
            Some(IN_BIN) => media[video].left_out = Some(IN_BIN),
            Some(_) => {}
        }
    }
    together
}

/// What a photo's JSON says of it.
fn given(said: &Sidecar) -> Given {
    // Google's upload time where nothing better is known is no time the photo was taken.
    let taken = said.taken.filter(|t| *t > 0 && said.created != Some(*t));
    Given {
        taken: taken.map(|t| Taken {
            when: When::Moment(t),
            doubt: said
                .created
                .is_some_and(|c| c.abs_diff(t) < NEAR_UPLOAD_SECONDS.unsigned_abs())
                .then(|| DATE_NEAR_UPLOAD.to_owned()),
        }),
        description: said.description.clone(),
        place: said.place.and_then(|(lat, lon)| Gps::rounded(lat, lon, None)),
        favorite: said.favorited,
        names: said.people.clone(),
        ..Given::default()
    }
}

impl Source for Takeout {
    fn about(&self) -> About {
        ABOUT
    }

    fn look(&mut self) -> Result<Overview, Stop> {
        let dirs = self.walk()?;
        let roots = self.find_roots(&dirs);
        if roots.is_empty() {
            let packed = dirs.get(Path::new("")).into_iter().flatten().any(|name| {
                let name = name.to_string_lossy().to_ascii_lowercase();
                [".zip", ".tgz", ".tar.gz"].iter().any(|end| name.ends_with(end))
            });
            return Err(Stop(if packed {
                "this folder holds a Takeout that is still packed: unpack its parts first, then choose the folder they are in"
                    .into()
            } else {
                "this folder is not a Google Takeout: no photo in it has Google's JSON file beside it. A folder of photos \
                 belongs in a watched folder or an external library"
                    .into()
            }));
        }

        let mut outside = 0;
        // By the path below the root, whose byte order is the order of the folders.
        let mut folders: BTreeMap<String, Folder> = BTreeMap::new();
        for (dir, names) in dirs {
            let Some((root, below)) = roots.iter().find_map(|r| Some((r, dir.strip_prefix(r).ok()?))) else {
                outside += names.len() as u64;
                continue;
            };
            let name = below.file_name().or(root.file_name()).or(self.folder.file_name());
            let name = name.unwrap_or_default().to_string_lossy().into_owned();
            let path = below.components().map(|c| c.as_os_str().to_string_lossy());
            folders
                .entry(path.collect::<Vec<_>>().join("/"))
                .or_insert_with(|| Folder { name, parts: Vec::new() })
                .parts
                .push(Part { dir, names });
        }
        for folder in folders.values_mut() {
            folder
                .parts
                .sort_by_cached_key(|p| p.dir.to_string_lossy().replace('\\', "/"));
        }
        self.queue = folders.into_values().collect();
        self.roots = roots.into_iter().collect();
        self.tally = Tally::default();

        let mut notes = Vec::new();
        if outside > 0 {
            notes.push(counted(
                outside,
                "file outside Google Photos was not looked at",
                "files outside Google Photos were not looked at",
            ));
        }
        Ok(Overview { notes })
    }

    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        while let Some(folder) = self.queue.pop_front() {
            let mut tally = std::mem::take(&mut self.tally);
            let items = self.photos(&folder, &mut tally);
            self.tally = tally;
            if !items.is_empty() {
                return Ok(items);
            }
        }
        // After the last folder, once.
        let notes = std::mem::take(&mut self.tally).notes();
        Ok(notes.into_iter().map(Item::Note).collect())
    }

    fn open(&self, file: &FileRef) -> Result<Box<dyn std::io::Read + Send + '_>, Trouble> {
        // Without its roots the export is gone (a disk unplugged, say): no file after this one
        // would fare better.
        if !self.roots.iter().any(|root| self.folder.join(root).is_dir()) {
            return Err(Trouble::Stop(Stop("the Takeout is gone".into())));
        }
        let path = self.resolve(&file.id)?;
        let opened = File::open(path).map_err(|e| Trouble::This(format!("cannot be opened: {e}")))?;
        Ok(Box::new(opened))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    const G: &str = "Takeout/Google Photos";

    /// A folder with these files, each with its content.
    fn export(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (file, content) in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        dir
    }

    /// A photo's JSON as Google writes it, taken and uploaded years apart, with more fields.
    fn json(title: &str, more: &str) -> String {
        format!(
            r#"{{"title":"{title}","photoTakenTime":{{"timestamp":"1500000000"}},"creationTime":{{"timestamp":"1600000000"}}{more}}}"#
        )
    }

    fn album_json(title: &str, more: &str) -> String {
        format!(r#"{{"title":"{title}","date":{{"timestamp":"1500000000"}}{more}}}"#)
    }

    /// A folder with a photo `<name>` and its JSON, under `dir`.
    fn with_json(dir: &str, name: &str, more: &str) -> [(String, String); 2] {
        [
            (format!("{dir}/{name}"), name.to_owned()),
            (format!("{dir}/{name}.json"), json(name, more)),
        ]
    }

    fn exported(files: &[(String, String)]) -> tempfile::TempDir {
        let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        export(&files)
    }

    fn file(path: impl Into<String>, content: impl Into<String>) -> (String, String) {
        (path.into(), content.into())
    }

    /// The overview's notes, the photos and the notes at the end of a whole reading.
    fn read(folder: &Path) -> (Vec<String>, Vec<Found>, Vec<String>) {
        let mut source = Takeout::new(folder);
        let overview = source.look().unwrap();
        let (photos, notes) = rest(&mut source);
        (overview.notes, photos, notes)
    }

    fn rest(source: &mut Takeout) -> (Vec<Found>, Vec<String>) {
        let (mut photos, mut notes) = (Vec::new(), Vec::new());
        loop {
            let items = source.next().unwrap();
            if items.is_empty() {
                break;
            }
            for item in items {
                match item {
                    Item::Photo(found) => {
                        assert!(notes.is_empty(), "a photo after a note");
                        photos.push(found);
                    }
                    Item::Note(note) => notes.push(note),
                    Item::More { .. } => panic!("Takeout says all of a photo at once"),
                }
            }
        }
        assert_eq!(source.next(), Ok(Vec::new()));
        (photos, notes)
    }

    /// Each photo's files by name, and why it is left out.
    fn shape(photos: &[Found]) -> Vec<(Vec<&str>, Option<&str>)> {
        photos
            .iter()
            .map(|p| (p.files.iter().map(|f| f.name.as_str()).collect(), p.left_out.as_deref()))
            .collect()
    }

    fn albums(photo: &Found) -> Vec<&str> {
        photo.given.albums.iter().map(|a| a.title.as_str()).collect()
    }

    #[test]
    fn the_chosen_folder_may_be_any_of_the_folders_above_the_photos() {
        let dir = exported(&[
            file(format!("{G}/Lake/metadata.json"), album_json("Lake", r#","access":"""#)),
            file(format!("{G}/Lake/a.jpg"), "a"),
            file(format!("{G}/Lake/a.jpg.json"), json("a.jpg", "")),
            file(format!("{G}/Photos from 2019/b.jpg"), "b"),
            file(format!("{G}/Photos from 2019/b.jpg.json"), json("b.jpg", "")),
        ]);
        let cases = [
            ("", "Takeout/Google Photos/Lake/a.jpg"),
            ("Takeout", "Google Photos/Lake/a.jpg"),
            (G, "Lake/a.jpg"),
            ("Takeout/Google Photos/Lake", "a.jpg"),
        ];
        for (chosen, key) in cases {
            let (outside, photos, _) = read(&dir.path().join(chosen));
            assert_eq!(outside, Vec::<String>::new(), "{chosen}");
            let expected: &[&str] = if key == "a.jpg" { &["a.jpg"] } else { &["a.jpg", "b.jpg"] };
            let names: Vec<&str> = photos.iter().map(|p| p.files[0].name.as_str()).collect();
            assert_eq!(names, expected, "{chosen}");
            assert_eq!(photos[0].key, key, "{chosen}");
            assert_eq!(photos[0].files[0].id, key, "{chosen}");
            assert_eq!(albums(&photos[0]), ["Lake"], "{chosen}");
        }
    }

    #[test]
    fn a_folder_that_is_no_takeout_is_refused_with_a_sentence() {
        let not_one = "this folder is not a Google Takeout: no photo in it has Google's JSON file beside it. A folder of \
                       photos belongs in a watched folder or an external library";
        let packed = "this folder holds a Takeout that is still packed: unpack its parts first, then choose the folder they \
                      are in";
        let other = r#"{"title":"x"}"#;
        for (files, sentence) in [
            (vec![("a.jpg", "a"), ("b/c.jpg", "c")], not_one),
            (vec![("a.jpg", "a"), ("a.jpg.json", other)], not_one),
            (vec![("a.jpg", "a"), ("a.jpg.json", "not json")], not_one),
            (vec![], not_one),
            (vec![("takeout-001.zip", "x")], packed),
            (vec![("takeout-001.TGZ", "x")], packed),
            (vec![("takeout-001.tar.gz", "x")], packed),
        ] {
            let dir = export(&files);
            assert_eq!(Takeout::new(dir.path()).look(), Err(Stop(sentence.into())), "{files:?}");
        }
        let dir = export(&[]);
        let missing = dir.path().join("missing");
        let Err(Stop(why)) = Takeout::new(&missing).look() else {
            panic!("a folder that is not there was looked at")
        };
        assert!(why.contains("missing"), "{why}");
    }

    #[test]
    fn parts_of_an_export_are_read_as_one() {
        let second = "Takeout 2/Google Photos";
        let dir = exported(&[
            file(format!("{G}/Lake/a.jpg"), "a"),
            file(format!("{G}/Lake/a.jpg.json"), json("a.jpg", r#","description":"first""#)),
            file(format!("{second}/Lake/metadata.json"), album_json("Lake", r#","access":"""#)),
            file(format!("{G}/Lake/IMG_0001.jpg"), "one"),
            file(
                format!("{G}/Lake/IMG_0001.jpg.json"),
                json("IMG_0001.jpg", r#","description":"one""#),
            ),
            file(format!("{second}/Lake/IMG_0001.jpg"), "two!"),
            file(
                format!("{second}/Lake/IMG_0001.jpg.json"),
                json("IMG_0001.jpg", r#","description":"two""#),
            ),
            // The JSON in one part, the photo in another that holds photos only.
            file(format!("{G}/Hills/c.jpg.json"), json("c.jpg", r#","description":"hills""#)),
            file("Takeout 3/Google Photos/Hills/c.jpg", "c"),
            file(format!("{G}/Hills/metadata.json"), album_json("Hills", r#","access":"""#)),
        ]);
        let (_, photos, notes) = read(dir.path());
        assert_eq!(notes, Vec::<String>::new());
        let told: Vec<(&str, Option<&str>, Vec<&str>)> = photos
            .iter()
            .map(|p| (p.key.as_str(), p.given.description.as_deref(), albums(p)))
            .collect();
        assert_eq!(
            told,
            [
                ("Takeout 3/Google Photos/Hills/c.jpg", Some("hills"), vec!["Hills"]),
                ("Takeout 2/Google Photos/Lake/IMG_0001.jpg", Some("two"), vec!["Lake"]),
                ("Takeout/Google Photos/Lake/IMG_0001.jpg", Some("one"), vec!["Lake"]),
                ("Takeout/Google Photos/Lake/a.jpg", Some("first"), vec!["Lake"]),
            ]
        );
    }

    #[test]
    fn a_part_with_the_photos_and_a_part_with_all_their_json_files_are_one_takeout() {
        let dir = exported(&[
            file(format!("{G}/Lake/a.jpg"), "a"),
            file(
                "Takeout 2/Google Photos/Lake/a.jpg.json",
                json("a.jpg", r#","description":"words""#),
            ),
        ]);
        let (outside, photos, notes) = read(dir.path());
        assert_eq!((outside, notes), (vec![], vec![]));
        assert_eq!(photos[0].given.description.as_deref(), Some("words"));
    }

    #[test]
    fn folders_come_one_at_a_time_in_the_byte_order_of_their_paths() {
        let files: Vec<(String, String)> = ["a/b", "a-b", "a", "B"]
            .iter()
            .flat_map(|f| with_json(&format!("{G}/{f}"), "x.jpg", ""))
            .chain([file(format!("{G}/0/notes.txt.json"), "{}")])
            .collect();
        let dir = exported(&files);
        let mut source = Takeout::new(&dir.path().join(G));
        source.look().unwrap();
        for key in ["B/x.jpg", "a/x.jpg", "a-b/x.jpg", "a/b/x.jpg"] {
            let items = source.next().unwrap();
            assert!(matches!(&items[..], [Item::Photo(f)] if f.key == key), "{key}: {items:?}");
        }
        assert_eq!(source.next(), Ok(Vec::new()));
    }

    #[test]
    fn what_another_google_service_left_is_not_looked_at_and_is_counted() {
        let mut files = vec![
            file("Takeout/Drive/report.pdf", "x"),
            file("Takeout/Drive/holiday.jpg", "x"),
            // It looks like an album file.
            file("Takeout/Drive/schema.json", r#"{"title":"x","description":"y"}"#),
            file("Takeout/archive_browser.html", "x"),
            file("Takeout/.hidden", "x"),
        ];
        files.extend(with_json(&format!("{G}/Lake"), "a.jpg", ""));
        let dir = exported(&files);
        let (outside, photos, notes) = read(dir.path());
        assert_eq!(outside, ["4 files outside Google Photos were not looked at"]);
        assert_eq!(shape(&photos), [(vec!["a.jpg"], None)]);
        assert_eq!(notes, Vec::<String>::new());

        std::fs::remove_dir_all(dir.path().join("Takeout/Drive")).unwrap();
        assert_eq!(read(dir.path()).0, ["1 file outside Google Photos was not looked at"]);
    }

    #[test]
    fn what_google_knew_of_a_photo_is_given() {
        let said = r#"{"photoTakenTime":{"timestamp":"1500000000"},"creationTime":{"timestamp":"1600000000"},
            "description":" the lake ","geoData":{"latitude":40.5,"longitude":-74.5},"favorited":true,
            "people":[{"name":"Anna"}]}"#;
        let times = |taken: i64, created: i64| {
            format!(r#"{{"photoTakenTime":{{"timestamp":"{taken}"}},"creationTime":{{"timestamp":"{created}"}}}}"#)
        };
        let dir = export(&[
            ("a.jpg", "a"),
            ("a.jpg.json", said),
            ("b.jpg", "bb"),
            ("b.jpg.json", &times(1_600_000_000, 1_600_000_000)),
            ("c.jpg", "c"),
            ("c.jpg.json", &times(1_600_000_000, 1_600_086_399)),
            ("d.jpg", "d"),
            ("d.jpg.json", &times(1_600_000_000, 1_600_086_400)),
            ("e.jpg", "e"),
            ("e.jpg.json", &times(0, 1_600_000_000)),
            ("f.jpg", "f"),
            ("f.jpg.json", &times(i64::MAX, i64::MIN)),
        ]);
        let (_, photos, _) = read(dir.path());
        assert_eq!(
            photos[0].given,
            Given {
                taken: Some(Taken {
                    when: When::Moment(1_500_000_000),
                    doubt: None
                }),
                description: Some("the lake".into()),
                place: Gps::rounded(40.5, -74.5, None),
                favorite: true,
                names: vec!["Anna".into()],
                ..Given::default()
            }
        );
        assert_eq!(photos[1].files[0].size, 2);
        assert_eq!(photos[1].given.taken, None);
        let doubt = |i: usize| photos[i].given.taken.as_ref().map(|t| t.doubt.as_deref());
        assert_eq!(doubt(2), Some(Some(DATE_NEAR_UPLOAD)));
        assert_eq!(doubt(3), Some(None));
        assert_eq!(doubt(4), None);
        assert_eq!(doubt(5), Some(None));
    }

    #[test]
    fn an_edited_copy_is_left_out_when_its_original_is_there() {
        let dir = exported(&[
            file("a.jpg", "a"),
            file("a.jpg.json", json("a.jpg", "")),
            file("a-edited.jpg", "a2"),
            file("b.heic", "b"),
            file("b-bearbeitet.jpg", "b2"),
            file("c(1).jpg", "c"),
            file("c-編集済み(1).jpg", "c2"),
            file("d-edited.jpg", "d"),
            // The counter is another one, so this is no copy of it.
            file("e.jpg", "e"),
            file("e-modifié(2).jpg", "e2"),
        ]);
        let (_, photos, notes) = read(dir.path());
        let copy = Some(AN_EDITED_COPY);
        assert_eq!(
            shape(&photos),
            [
                (vec!["a-edited.jpg"], copy),
                (vec!["a.jpg"], None),
                (vec!["b-bearbeitet.jpg"], copy),
                (vec!["b.heic"], None),
                (vec!["c(1).jpg"], None),
                (vec!["c-編集済み(1).jpg"], copy),
                (vec!["d-edited.jpg"], None),
                (vec!["e-modifié(2).jpg"], None),
                (vec!["e.jpg"], None),
            ]
        );
        assert_eq!(
            notes,
            ["5 photos have no JSON file: they come with what is in the photo itself"]
        );
    }

    #[test]
    fn a_picture_and_its_video_are_one_photo() {
        let mut files = vec![
            file("IMG_1.MP4", "video"),
            file("PXL_1.MP", "video"),
            file("PXL_2.MP~2", "video"),
            file("PXL_2.jpg", "picture"),
            // Two pictures with one stem.
            file("two.MOV", "video"),
            // Two videos of one picture.
            file("many.mov", "video"),
            file("many.mp4", "video"),
            file("gone.MOV", "video"),
        ];
        for (picture, more) in [
            ("IMG_1.HEIC", ""),
            ("PXL_1.MP.jpg", ""),
            ("own.jpg", ""),
            // A video with a JSON of its own stays alone.
            ("own.mp4", ""),
            ("two.heic", ""),
            ("two.jpg", ""),
            ("many.jpg", ""),
            ("gone.jpg", r#","trashed":true"#),
        ] {
            files.extend(with_json(".", picture, more));
        }
        let dir = exported(&files);
        let (_, photos, notes) = read(dir.path());
        let bin = Some(IN_BIN);
        assert_eq!(
            shape(&photos),
            [
                (vec!["IMG_1.HEIC", "IMG_1.MP4"], None),
                (vec!["PXL_1.MP.jpg", "PXL_1.MP"], None),
                (vec!["PXL_2.jpg", "PXL_2.MP~2"], None),
                (vec!["gone.MOV"], bin),
                (vec!["gone.jpg"], bin),
                (vec!["many.jpg"], None),
                (vec!["many.mov"], None),
                (vec!["many.mp4"], None),
                (vec!["own.jpg"], None),
                (vec!["own.mp4"], None),
                (vec!["two.MOV"], None),
                (vec!["two.heic"], None),
                (vec!["two.jpg"], None),
            ]
        );
        // PXL_2.jpg, the two `many` videos and `two.MOV`.
        assert_eq!(
            notes,
            ["4 photos have no JSON file: they come with what is in the photo itself"]
        );
    }

    #[test]
    fn days_years_and_untitled_ones_are_no_albums_and_two_parts_are_one() {
        let access = r#","access":"""#;
        let mut files = vec![
            file(format!("{G}/2019-06-12/metadata.json"), album_json("2019-06-12", access)),
            file(format!("{G}/Photos from 2019/metadata.json"), album_json("Kept", access)),
            file(format!("{G}/Trip/metadata.json"), album_json("Photos from 2018", access)),
            file(format!("{G}/Nameless/metadata.json"), album_json("", access)),
            file(format!("{G}/Paris 2019/metadata.json"), album_json("Paris 2019", access)),
            file(
                "Takeout 2/Google Photos/Paris 2019/metadata.json",
                album_json("Paris 2019", access),
            ),
            // No photos: not counted.
            file(format!("{G}/2019-06-13/metadata.json"), album_json("2019-06-13", access)),
        ];
        for folder in ["2019-06-12", "Photos from 2019", "Trip", "Nameless", "Paris 2019"] {
            files.extend(with_json(&format!("{G}/{folder}"), "a.jpg", ""));
        }
        files.extend(with_json("Takeout 2/Google Photos/Paris 2019", "b.jpg", ""));
        let dir = exported(&files);
        let (_, photos, notes) = read(dir.path());
        let told: Vec<Vec<&str>> = photos.iter().map(albums).collect();
        assert_eq!(told, [vec![], vec![], vec!["Paris 2019"], vec!["Paris 2019"], vec![], vec![]]);
        assert_eq!(photos[2].given.albums, photos[3].given.albums);
        assert_eq!(photos[2].given.albums[0].key, "Paris 2019\n1500000000");
        assert_eq!(
            notes,
            [
                "3 folders are no albums: Google made them for a day or a year",
                "1 album has no title and is not made",
            ]
        );
    }

    #[test]
    fn a_folder_chosen_by_itself_that_has_a_year_s_name_is_no_album() {
        let folder = format!("{G}/Photos from 2019");
        let mut files = vec![file(format!("{folder}/metadata.json"), album_json("Kept", r#","access":"""#))];
        files.extend(with_json(&folder, "a.jpg", ""));
        let dir = exported(&files);
        let (_, photos, notes) = read(&dir.path().join(folder));
        assert_eq!(albums(&photos[0]), Vec::<&str>::new());
        assert_eq!(notes, ["1 folder is no album: Google made it for a day or a year"]);
    }

    #[test]
    fn what_fotela_cannot_take_from_albums_is_said_with_its_number() {
        let more = r#","description":"words","enrichments":[{}],"sharedAlbumComments":[{}]"#;
        let mut files = vec![
            // `metadata.json` goes before a file that sorts earlier.
            file(format!("{G}/One/a-title.json"), album_json("Other", r#","access":"""#)),
            file(format!("{G}/One/metadata.json"), album_json("One", more)),
        ];
        files.extend(with_json(&format!("{G}/One"), "a.jpg", ""));
        let dir = exported(&files);
        let (_, photos, notes) = read(dir.path());
        assert_eq!(albums(&photos[0]), ["One"]);
        assert_eq!(
            notes,
            [
                "1 folder holds more than one album file; the first gave the album its name",
                "1 album has a description, and 2 texts and comments are in albums; fotela has no place for them",
            ]
        );

        files.push(file(format!("{G}/Two/x.json"), album_json("Two", r#","enrichments":[{}]"#)));
        files.push(file(format!("{G}/Two/y.json"), album_json("Too", r#","access":"""#)));
        files.push(file(
            format!("{G}/Three/metadata.json"),
            album_json("Three", r#","description":"w""#),
        ));
        files.extend(with_json(&format!("{G}/Two"), "b.jpg", ""));
        files.extend(with_json(&format!("{G}/Three"), "c.jpg", ""));
        let dir = exported(&files);
        assert_eq!(
            read(dir.path()).2,
            [
                "2 folders hold more than one album file; the first gave the album its name",
                "2 albums have a description, and 3 texts and comments are in albums; fotela has no place for them",
            ]
        );
    }

    #[test]
    fn archived_photos_and_json_files_without_a_photo_are_said_with_their_numbers() {
        let mut files = vec![
            file(format!("{G}/Lake/lost.jpg.json"), json("lost.jpg", "")),
            file(format!("{G}/Empty/lost.jpg.json"), json("lost.jpg", "")),
            file(format!("{G}/Lake/print.json"), "{}"),
            file(format!("{G}/Lake/broken.json"), "{"),
        ];
        files.extend(with_json(&format!("{G}/Lake"), "a.jpg", r#","archived":true"#));
        files.extend(with_json(&format!("{G}/Lake"), "b.jpg", r#","archived":true"#));
        let dir = exported(&files);
        assert_eq!(
            read(dir.path()).2,
            [
                "2 photos were in Google's archive; fotela has none, so they are among the others",
                "2 JSON files belong to no photo here: is a part of the export missing?",
            ]
        );
    }

    #[test]
    fn one_of_anything_is_said_of_one() {
        let tally = Tally {
            no_albums: 1,
            untitled: 2,
            several: 1,
            described: 0,
            texts: 1,
            archived: 1,
            no_json: 1,
            orphans: 1,
            unreadable: 2,
        };
        assert_eq!(
            tally.notes(),
            [
                "1 folder is no album: Google made it for a day or a year",
                "2 albums have no title and are not made",
                "1 folder holds more than one album file; the first gave the album its name",
                "0 albums have a description, and 1 text or comment is in albums; fotela has no place for them",
                "1 photo was in Google's archive; fotela has none, so it is among the others",
                "1 photo has no JSON file: it comes with what is in the photo itself",
                "1 JSON file belongs to no photo here: is a part of the export missing?",
                "2 files have a name that cannot be read",
            ]
        );
        assert_eq!(Tally::default().notes(), Vec::<String>::new());
    }

    /// Not every system lets such a name be written, so it is put into the listing.
    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf_8_is_passed_over_and_counted() {
        use std::os::unix::ffi::OsStringExt;

        let dir = exported(&with_json(".", "a.jpg", ""));
        let mut source = Takeout::new(dir.path());
        source.look().unwrap();
        source.queue[0].parts[0].names.push(OsString::from_vec(b"b\xff.jpg".to_vec()));
        let (photos, notes) = rest(&mut source);
        assert_eq!(shape(&photos), [(vec!["a.jpg"], None)]);
        assert_eq!(notes, ["1 file has a name that cannot be read"]);
    }

    #[test]
    fn a_file_is_opened_until_the_takeout_is_gone() {
        let dir = exported(&with_json(&format!("{G}/Lake"), "a.jpg", ""));
        let (_, photos, _) = read(dir.path());
        let mut source = Takeout::new(dir.path());
        source.look().unwrap();
        let mut bytes = String::new();
        source.open(&photos[0].files[0]).unwrap().read_to_string(&mut bytes).unwrap();
        assert_eq!(bytes, "a.jpg");
        let named = |id: &str| FileRef {
            id: id.into(),
            ..FileRef::default()
        };
        assert!(matches!(
            source.open(&named("../x")),
            Err(Trouble::This(why)) if why == "its path leaves the export"
        ));
        assert!(matches!(source.open(&named("x.jpg")), Err(Trouble::This(_))));
        std::fs::remove_dir_all(dir.path().join("Takeout")).unwrap();
        assert!(matches!(
            source.open(&photos[0].files[0]),
            Err(Trouble::Stop(Stop(why))) if why == "the Takeout is gone"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_is_neither_followed_nor_opened_out_of_the_export() {
        let outside = exported(&with_json("far", "b.jpg", ""));
        let dir = exported(&with_json(&format!("{G}/Lake"), "a.jpg", ""));
        std::os::unix::fs::symlink(outside.path().join("far"), dir.path().join(G).join("Far")).unwrap();
        let (_, photos, _) = read(dir.path());
        assert_eq!(shape(&photos), [(vec!["a.jpg"], None)]);
        let mut source = Takeout::new(dir.path());
        source.look().unwrap();
        let far = FileRef {
            id: format!("{G}/Far/b.jpg"),
            ..FileRef::default()
        };
        assert!(matches!(
            source.open(&far),
            Err(Trouble::This(why)) if why == "its path leaves the export"
        ));
    }
}
