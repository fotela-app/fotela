//! The example source: "Shoebox", a photo service that does not exist. Read this to write your
//! first source. It is not offered to people; the importer is tested with it.
//!
//! An export is a folder with a file `shoebox.json` at its top and the photos beside it or in
//! sub-folders:
//!
//! ```json
//! {
//!   "photos": [
//!     { "file": "2019/a.jpg", "video": "2019/a.mov", "local_time": "2019-07-04T12:00:00",
//!       "note": "the beach", "liked": true, "stars": 4, "labels": ["sea"], "who": ["Anna"],
//!       "lat": 40.5, "lon": -74.5, "hidden": false }
//!   ],
//!   "albums": [ { "id": "s1", "name": "Summer", "files": ["2019/a.jpg"] } ],
//!   "comments": 3
//! }
//! ```
//!
//! Only `file` is required in a photo. `unix_time` may stand in place of `local_time`, and
//! `"guessed": true` says the time is a guess.

use std::collections::VecDeque;
use std::fs::File;
use std::path::{Component, Path, PathBuf};

use fotela_protocol::{Gps, LocalDateTime};
use serde_json::Value;

use crate::{About, AlbumRef, FileRef, Found, Given, Item, Overview, PLAIN_FOLDER, Source, Stop, Taken, Trouble, When};

/// The id is kept with what was imported, so it never changes.
pub const ABOUT: About = About {
    id: "example",
    service: "Shoebox",
};

/// The file that makes a folder an export of Shoebox.
const INDEX: &str = "shoebox.json";
/// How many items one call of `next` hands over.
const BATCH: usize = 200;

/// A Shoebox export being read.
pub struct Shoebox {
    folder: PathBuf,
    /// What `next` has yet to hand over, filled by `look`.
    queue: VecDeque<Item>,
}

impl Shoebox {
    /// Only remembers the folder: nothing is read before `look`.
    pub fn new(folder: &Path) -> Shoebox {
        Shoebox {
            folder: folder.to_owned(),
            queue: VecDeque::new(),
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

    /// One file of a photo. Its size is 0 when it is not there to be asked.
    fn file_ref(&self, id: &str) -> FileRef {
        let size = self.resolve(id).ok().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
        FileRef {
            id: id.to_owned(),
            name: id.rsplit('/').next().unwrap_or(id).to_owned(),
            size,
        }
    }

    /// One entry of `photos`; `None` when it names no file.
    fn photo(&self, entry: &Value) -> Option<Found> {
        let file = text(entry, "file")?;
        let mut files = vec![self.file_ref(&file)];
        files.extend(text(entry, "video").map(|video| self.file_ref(&video)));

        // A value that is not what it should be counts as absent: the photo still comes along.
        let local = text(entry, "local_time").and_then(|s| LocalDateTime::parse(&s));
        let when = local
            .map(When::Local)
            .or_else(|| entry.get("unix_time").and_then(Value::as_i64).map(When::Moment));
        let guessed = entry.get("guessed").and_then(Value::as_bool) == Some(true);
        let number = |key: &str| entry.get(key).and_then(Value::as_f64);

        let given = Given {
            taken: when.map(|when| Taken {
                when,
                doubt: guessed.then(|| "date guessed by Shoebox".into()),
            }),
            description: text(entry, "note"),
            place: number("lat")
                .zip(number("lon"))
                .and_then(|(lat, lon)| Gps::rounded(lat, lon, None)),
            favorite: entry.get("liked").and_then(Value::as_bool) == Some(true),
            rating: entry
                .get("stars")
                .and_then(Value::as_u64)
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=5).contains(n)),
            tags: texts(entry, "labels"),
            albums: Vec::new(), // Shoebox lists albums apart from the photos, see `albums`.
            names: texts(entry, "who"),
        };
        let hidden = entry.get("hidden").and_then(Value::as_bool) == Some(true);
        Some(Found {
            key: file,
            files,
            given,
            left_out: hidden.then(|| "hidden in Shoebox".into()),
        })
    }
}

/// A text that is there and not empty.
fn text(entry: &Value, key: &str) -> Option<String> {
    entry.get(key)?.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// A list; empty when there is none.
fn list<'a>(entry: &'a Value, key: &str) -> &'a [Value] {
    entry.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// The texts of a list; what is not a text is passed over.
fn texts(entry: &Value, key: &str) -> Vec<String> {
    list(entry, key).iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// An album says which photos are in it, so it is told as more about each of them.
fn albums(index: &Value) -> impl Iterator<Item = Item> + '_ {
    list(index, "albums").iter().flat_map(|album| {
        let named = text(album, "id").zip(text(album, "name"));
        named.into_iter().flat_map(move |(key, title)| {
            texts(album, "files").into_iter().map(move |file| Item::More {
                key: file,
                given: Given {
                    albums: vec![AlbumRef {
                        key: key.clone(),
                        title: title.clone(),
                    }],
                    ..Given::default()
                },
            })
        })
    })
}

impl Source for Shoebox {
    fn about(&self) -> About {
        ABOUT
    }

    fn look(&mut self) -> Result<Overview, Stop> {
        let refused = || {
            Stop(format!(
                "this folder is not a Shoebox export: there is no shoebox.json in it that can be read. {PLAIN_FOLDER}"
            ))
        };
        let bytes = std::fs::read(self.folder.join(INDEX)).map_err(|_| refused())?;
        let index: Value = serde_json::from_slice(&bytes).map_err(|_| refused())?;
        let entries = index.get("photos").and_then(Value::as_array).ok_or_else(refused)?;

        // The photos first, in the byte order of their paths, then what the albums say of them.
        let mut photos: Vec<Found> = entries.iter().filter_map(|e| self.photo(e)).collect();
        photos.sort_by(|a, b| a.key.cmp(&b.key));
        // A key is unique in a source: of two entries for one file the first counts.
        photos.dedup_by(|later, first| later.key == first.key);
        self.queue = photos.into_iter().map(Item::Photo).chain(albums(&index)).collect();

        // What fotela has no place for is said before anything is imported.
        let comments = index.get("comments").and_then(Value::as_u64).unwrap_or(0);
        let notes = (comments > 0).then(|| format!("comments that have no place in fotela: {comments}"));
        Ok(Overview {
            notes: notes.into_iter().collect(),
        })
    }

    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        let count = self.queue.len().min(BATCH);
        Ok(self.queue.drain(..count).collect())
    }

    fn open(&self, file: &FileRef) -> Result<Box<dyn std::io::Read + Send + '_>, Trouble> {
        // Without its index the export is gone (a disk unplugged, say): no file after this one
        // would fare better.
        if !self.folder.join(INDEX).is_file() {
            return Err(Trouble::Stop(Stop("the Shoebox export is gone".into())));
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

    const FULL: &str = r#"{
        "photos": [
            { "file": "2019/a.jpg", "video": "2019/a.mov", "local_time": "2019-07-04T12:00:00",
              "note": "the beach", "liked": true, "stars": 4, "labels": ["sea"], "who": ["Anna"],
              "lat": 40.5, "lon": -74.5, "hidden": false }
        ],
        "albums": [ { "id": "s1", "name": "Summer", "files": ["2019/a.jpg"] } ],
        "comments": 3
    }"#;

    /// An export folder with this index and these files, each holding its own path.
    fn export(index: &str, files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(INDEX), index).unwrap();
        for file in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
        dir
    }

    fn looked(dir: &tempfile::TempDir) -> Shoebox {
        let mut source = Shoebox::new(dir.path());
        source.look().unwrap();
        source
    }

    fn photos(items: Vec<Item>) -> Vec<Found> {
        items
            .into_iter()
            .filter_map(|item| match item {
                Item::Photo(found) => Some(found),
                Item::More { .. } | Item::Note(_) => None,
            })
            .collect()
    }

    fn named(id: &str) -> FileRef {
        FileRef {
            id: id.into(),
            ..FileRef::default()
        }
    }

    fn trouble(source: &Shoebox, id: &str) -> Trouble {
        match source.open(&named(id)) {
            Ok(_) => panic!("{id} was opened"),
            Err(trouble) => trouble,
        }
    }

    #[test]
    fn a_folder_that_is_no_export_is_refused_with_a_sentence() {
        let sentence = "this folder is not a Shoebox export: there is no shoebox.json in it that can be read. A folder of \
                        photos belongs in a watched folder or an external library";
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(Shoebox::new(empty.path()).look(), Err(Stop(sentence.into())));
        for index in ["not json", "[1]", "{}", r#"{"photos":{}}"#] {
            let dir = export(index, &[]);
            assert_eq!(Shoebox::new(dir.path()).look(), Err(Stop(sentence.into())), "{index}");
        }
    }

    #[test]
    fn every_value_of_an_export_arrives() {
        let dir = export(FULL, &["2019/a.jpg", "2019/a.mov"]);
        let mut source = Shoebox::new(dir.path());
        assert_eq!(source.about(), ABOUT);
        assert_eq!(
            source.look().unwrap().notes,
            vec!["comments that have no place in fotela: 3".to_owned()]
        );
        let file = |id: &str, name: &str| FileRef {
            id: id.into(),
            name: name.into(),
            size: id.len() as u64,
        };
        let photo = Found {
            key: "2019/a.jpg".into(),
            files: vec![file("2019/a.jpg", "a.jpg"), file("2019/a.mov", "a.mov")],
            given: Given {
                taken: Some(Taken {
                    when: When::Local(LocalDateTime::parse("2019-07-04T12:00:00").unwrap()),
                    doubt: None,
                }),
                description: Some("the beach".into()),
                place: Some(Gps {
                    lat: 40.5,
                    lon: -74.5,
                    alt: None,
                }),
                favorite: true,
                rating: Some(4),
                tags: vec!["sea".into()],
                albums: Vec::new(),
                names: vec!["Anna".into()],
            },
            left_out: None,
        };
        let album = Item::More {
            key: "2019/a.jpg".into(),
            given: Given {
                albums: vec![AlbumRef {
                    key: "s1".into(),
                    title: "Summer".into(),
                }],
                ..Given::default()
            },
        };
        assert_eq!(source.next().unwrap(), vec![Item::Photo(photo), album]);
        let mut bytes = String::new();
        source.open(&named("2019/a.mov")).unwrap().read_to_string(&mut bytes).unwrap();
        assert_eq!(bytes, "2019/a.mov");
    }

    #[test]
    fn a_moment_stands_in_place_of_a_local_time_and_a_guess_is_said() {
        let dir = export(r#"{"photos":[{"file":"a.jpg","unix_time":1562241600,"guessed":true}]}"#, &[]);
        let found = photos(looked(&dir).next().unwrap()).remove(0);
        assert_eq!(
            found.given.taken,
            Some(Taken {
                when: When::Moment(1562241600),
                doubt: Some("date guessed by Shoebox".into()),
            })
        );
    }

    #[test]
    fn photos_come_in_byte_order_a_few_hundred_at_a_time_and_before_the_albums() {
        let mut entries: Vec<String> = (0..BATCH).map(|i| format!(r#"{{"file":"p{i:03}.jpg"}}"#)).collect();
        entries.push(r#"{"file":"b.jpg"},{"file":"B.jpg"},{"file":"b.jpg","hidden":true}"#.into());
        let index = format!(
            r#"{{"albums":[{{"id":"s1","name":"Summer","files":["b.jpg"]}}],"photos":[{}]}}"#,
            entries.join(",")
        );
        let dir = export(&index, &[]);
        let mut source = looked(&dir);

        let first = photos(source.next().unwrap());
        assert_eq!(first.len(), BATCH);
        assert_eq!(first[0].key, "B.jpg");
        assert_eq!(first[1].key, "b.jpg");
        assert_eq!(first[1].left_out, None, "of two entries for one file the first counts");
        assert_eq!(first[2].key, "p000.jpg");

        let second = source.next().unwrap();
        assert_eq!(second.len(), 3);
        assert!(matches!(&second[0], Item::Photo(f) if f.key == "p198.jpg"));
        assert!(matches!(&second[1], Item::Photo(f) if f.key == "p199.jpg"));
        assert!(matches!(&second[2], Item::More { key, .. } if key == "b.jpg"));
    }

    #[test]
    fn a_call_after_the_end_is_still_an_empty_list() {
        let dir = export(FULL, &[]);
        let mut source = looked(&dir);
        assert!(!source.next().unwrap().is_empty());
        assert_eq!(source.next(), Ok(Vec::new()));
        assert_eq!(source.next(), Ok(Vec::new()));
    }

    #[test]
    fn a_malformed_value_is_absent_and_the_photo_is_still_there() {
        let index = r#"{"photos":[
            {"file":"a.jpg","local_time":"yesterday","stars":9,"lat":40.5,"note":7,"liked":"yes",
             "labels":"sea","who":[3],"video":5},
            {"file":"b.jpg","stars":0,"lon":1.0,"lat":"40","unix_time":"soon","guessed":true},
            {"note":"no file"},
            {"file":12}
        ]}"#;
        let dir = export(index, &[]);
        let found = photos(looked(&dir).next().unwrap());
        assert_eq!(found.len(), 2);
        for photo in found {
            assert_eq!(photo.given, Given::default(), "{}", photo.key);
            assert_eq!(photo.files.len(), 1);
            assert_eq!(photo.files[0].size, 0);
        }
    }

    #[test]
    fn a_hidden_photo_is_left_out_with_the_reason() {
        let dir = export(r#"{"photos":[{"file":"a.jpg","hidden":true}]}"#, &[]);
        let found = photos(looked(&dir).next().unwrap()).remove(0);
        assert_eq!(found.left_out, Some("hidden in Shoebox".into()));
    }

    #[test]
    fn a_file_outside_the_export_is_not_opened() {
        let dir = export(r#"{"photos":[{"file":"../x.jpg"}]}"#, &[]);
        // The export is one level down, so that the file outside it is really there.
        let inner = dir.path().join("export");
        std::fs::create_dir(&inner).unwrap();
        std::fs::rename(dir.path().join(INDEX), inner.join(INDEX)).unwrap();
        let outside = dir.path().join("x.jpg");
        std::fs::write(&outside, "outside").unwrap();
        let mut source = Shoebox::new(&inner);
        source.look().unwrap();
        assert_eq!(photos(source.next().unwrap())[0].files[0].size, 0);

        let leaves = Trouble::This("its path leaves the export".into());
        assert_eq!(trouble(&source, "../x.jpg"), leaves);
        assert_eq!(trouble(&source, outside.to_str().unwrap()), leaves);
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_that_leads_out_of_the_export_is_not_opened() {
        let outside = export("{}", &["x.jpg"]);
        let dir = export(r#"{"photos":[]}"#, &[]);
        std::os::unix::fs::symlink(outside.path().join("x.jpg"), dir.path().join("x.jpg")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("sub")).unwrap();
        let source = looked(&dir);
        let leaves = Trouble::This("its path leaves the export".into());
        assert_eq!(trouble(&source, "x.jpg"), leaves);
        assert_eq!(trouble(&source, "sub/x.jpg"), leaves);
    }

    #[test]
    fn a_missing_file_is_trouble_for_itself_and_a_missing_index_stops_everything() {
        let dir = export(r#"{"photos":[{"file":"a.jpg"}]}"#, &[]);
        let source = looked(&dir);
        assert!(matches!(trouble(&source, "a.jpg"), Trouble::This(why) if why.starts_with("cannot be opened: ")));
        std::fs::remove_file(dir.path().join(INDEX)).unwrap();
        assert_eq!(
            trouble(&source, "a.jpg"),
            Trouble::Stop(Stop("the Shoebox export is gone".into()))
        );
    }
}
