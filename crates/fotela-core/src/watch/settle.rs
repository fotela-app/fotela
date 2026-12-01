//! Listing a watched folder and deciding which files are ready. No access to
//! the library; the time comes in as an argument, never from a clock.

use super::Entry;
use crate::Skipped;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// What a look at a folder found.
pub struct Listing {
    /// Regular files that are not ignored, sorted by `path`.
    pub entries: Vec<Entry>,
    /// What could not be listed, with why (shown to the user, never stored).
    pub unlisted: Vec<Skipped>,
}

/// True for a file name the watcher never imports and never mentions.
pub fn ignored(name: &str) -> bool {
    if name.starts_with('.') || name.starts_with('~') {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    [".tmp", ".part", ".partial", ".crdownload"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

/// List `dir`. `Err` when `dir` itself is missing, not a directory or cannot be read: the folder is offline.
pub fn list_folder(dir: &Path) -> std::io::Result<Listing> {
    if !std::fs::metadata(dir)?.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotADirectory, "not a directory"));
    }
    std::fs::read_dir(dir)?;

    let mut entries = Vec::new();
    let mut unlisted = Vec::new();
    // A name that is not valid UTF-8 is not skipped here: it is reported below.
    let skip = |e: &walkdir::DirEntry| e.depth() > 0 && e.file_name().to_str().is_some_and(ignored);
    for entry in walkdir::WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !skip(e))
    {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let path = e.path().map(|p| p.display().to_string()).unwrap_or_default();
                unlisted.push(Skipped {
                    path,
                    reason: format!("cannot be read: {e}"),
                });
                continue;
            }
        };
        // Symbolic links are not followed, so they are not regular files here.
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry.path().strip_prefix(dir).unwrap_or(entry.path());
        let mut parts = Vec::new();
        let mut valid = true;
        for component in relative.components() {
            match component.as_os_str().to_str() {
                Some(s) => parts.push(s),
                None => valid = false,
            }
        }
        if !valid {
            unlisted.push(Skipped {
                path: relative.to_string_lossy().replace('\\', "/"),
                reason: "the name is not valid UTF-8".into(),
            });
            continue;
        }
        let path = parts.join("/");
        let stat = entry
            .metadata()
            .map_err(std::io::Error::from)
            .and_then(|meta| Ok((meta.len(), super::modified_ns(&meta)?)));
        match stat {
            Ok((size, modified_ns)) => entries.push(Entry { path, size, modified_ns }),
            Err(e) => unlisted.push(Skipped {
                path,
                reason: format!("cannot be read: {e}"),
            }),
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Listing { entries, unlisted })
}

/// Files seen but not yet stable: path -> (size, modified_ns, the `now_ms` at which this size and time were first seen).
#[derive(Debug, Default)]
pub struct Pending(HashMap<String, (u64, i64, u64)>);

impl Pending {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub struct Look {
    /// Units ready to import. Each unit sorted by path; units sorted by their first path.
    pub ready: Vec<Vec<Entry>>,
    /// Files neither dealt with nor in `ready`.
    pub waiting: usize,
    /// Keys of `seen` whose file is not in the listing any more, sorted.
    pub gone: Vec<String>,
}

/// The (directory, lower-cased stem) a file is grouped under.
fn unit_key(path: &str) -> (String, String) {
    let (dir, name) = match path.rfind('/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    };
    let stem = match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    };
    (dir.to_owned(), stem.to_lowercase())
}

/// `seen`: path -> (size, modified_ns) of files already dealt with.
pub fn look(entries: &[Entry], seen: &HashMap<String, (u64, i64)>, pending: &mut Pending, now_ms: u64, settle_ms: u64) -> Look {
    let listed: std::collections::HashSet<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    pending.0.retain(|path, _| listed.contains(path.as_str()));

    // Candidates by unit, each with whether it is stable.
    let mut units: BTreeMap<(String, String), Vec<(&Entry, bool)>> = BTreeMap::new();
    for entry in entries {
        if seen.get(&entry.path) == Some(&(entry.size, entry.modified_ns)) {
            pending.0.remove(&entry.path);
            continue;
        }
        let stable = match pending.0.get(&entry.path) {
            Some(&(size, modified_ns, first)) if size == entry.size && modified_ns == entry.modified_ns => {
                now_ms.saturating_sub(first) >= settle_ms
            }
            _ => {
                pending.0.insert(entry.path.clone(), (entry.size, entry.modified_ns, now_ms));
                false
            }
        };
        units.entry(unit_key(&entry.path)).or_default().push((entry, stable));
    }

    let mut ready = Vec::new();
    let mut waiting = 0;
    for files in units.into_values() {
        if files.iter().all(|(_, stable)| *stable) {
            let mut unit: Vec<Entry> = files.into_iter().map(|(e, _)| e.clone()).collect();
            unit.sort_by(|a, b| a.path.cmp(&b.path));
            ready.push(unit);
        } else {
            waiting += files.len();
        }
    }
    ready.sort_by(|a, b| a[0].path.cmp(&b[0].path));

    let mut gone: Vec<String> = seen.keys().filter(|path| !listed.contains(path.as_str())).cloned().collect();
    gone.sort();
    Look { ready, waiting, gone }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64, modified_ns: i64) -> Entry {
        Entry {
            path: path.into(),
            size,
            modified_ns,
        }
    }

    fn paths(look: &Look) -> Vec<Vec<&str>> {
        look.ready
            .iter()
            .map(|u| u.iter().map(|e| e.path.as_str()).collect())
            .collect()
    }

    fn no_seen() -> HashMap<String, (u64, i64)> {
        HashMap::new()
    }

    #[test]
    fn a_file_is_ready_only_on_a_second_look_a_settle_period_later() {
        let files = [entry("a.jpg", 10, 5)];
        let mut pending = Pending::default();
        let first = look(&files, &no_seen(), &mut pending, 1_000, 500);
        assert!(first.ready.is_empty());
        assert_eq!(first.waiting, 1);
        assert_eq!(pending.len(), 1);
        let second = look(&files, &no_seen(), &mut pending, 1_500, 500);
        assert_eq!(paths(&second), vec![vec!["a.jpg"]]);
        assert_eq!(second.waiting, 0);
    }

    #[test]
    fn a_file_seen_twice_too_close_together_is_not_ready() {
        let files = [entry("a.jpg", 10, 5)];
        let mut pending = Pending::default();
        look(&files, &no_seen(), &mut pending, 1_000, 500);
        let second = look(&files, &no_seen(), &mut pending, 1_499, 500);
        assert!(second.ready.is_empty());
        assert_eq!(second.waiting, 1);
    }

    #[test]
    fn a_file_that_grew_between_looks_starts_waiting_again() {
        let mut pending = Pending::default();
        look(&[entry("a.jpg", 10, 5)], &no_seen(), &mut pending, 1_000, 500);
        let grown = [entry("a.jpg", 20, 6)];
        let second = look(&grown, &no_seen(), &mut pending, 2_000, 500);
        assert!(second.ready.is_empty());
        let third = look(&grown, &no_seen(), &mut pending, 2_400, 500);
        assert!(third.ready.is_empty());
        let fourth = look(&grown, &no_seen(), &mut pending, 2_500, 500);
        assert_eq!(paths(&fourth), vec![vec!["a.jpg"]]);
    }

    #[test]
    fn a_file_with_last_years_modification_time_still_needs_two_looks() {
        let old = 1_700_000_000_000_000_000;
        let files = [entry("a.jpg", 10, old)];
        let mut pending = Pending::default();
        let first = look(&files, &no_seen(), &mut pending, 10_000_000, 500);
        assert!(first.ready.is_empty());
        let second = look(&files, &no_seen(), &mut pending, 10_000_500, 500);
        assert_eq!(paths(&second), vec![vec!["a.jpg"]]);
    }

    #[test]
    fn a_zero_settle_period_still_needs_two_looks() {
        let files = [entry("a.jpg", 10, 5)];
        let mut pending = Pending::default();
        let first = look(&files, &no_seen(), &mut pending, 1_000, 0);
        assert!(first.ready.is_empty());
        let second = look(&files, &no_seen(), &mut pending, 1_000, 0);
        assert_eq!(paths(&second), vec![vec!["a.jpg"]]);
    }

    #[test]
    fn a_file_already_dealt_with_is_not_looked_at_again() {
        let files = [entry("a.jpg", 10, 5)];
        let seen = HashMap::from([("a.jpg".to_string(), (10, 5))]);
        let mut pending = Pending::default();
        let result = look(&files, &seen, &mut pending, 1_000, 500);
        assert!(result.ready.is_empty());
        assert_eq!(result.waiting, 0);
        assert!(result.gone.is_empty());
        assert!(pending.is_empty());
    }

    #[test]
    fn a_file_dealt_with_and_then_changed_waits_again() {
        let files = [entry("a.jpg", 11, 5)];
        let seen = HashMap::from([("a.jpg".to_string(), (10, 5))]);
        let mut pending = Pending::default();
        let first = look(&files, &seen, &mut pending, 1_000, 500);
        assert!(first.ready.is_empty());
        assert_eq!(first.waiting, 1);
        let second = look(&files, &seen, &mut pending, 1_500, 500);
        assert_eq!(paths(&second), vec![vec!["a.jpg"]]);
    }

    #[test]
    fn a_picture_and_its_video_are_ready_together_or_not_at_all() {
        let picture = entry("IMG_1.HEIC", 10, 5);
        let mut pending = Pending::default();
        look(std::slice::from_ref(&picture), &no_seen(), &mut pending, 1_000, 500);
        // The video shows up at the second look of the picture.
        let both = [picture, entry("IMG_1.MOV", 99, 6)];
        let second = look(&both, &no_seen(), &mut pending, 1_500, 500);
        assert!(second.ready.is_empty());
        assert_eq!(second.waiting, 2);
        let third = look(&both, &no_seen(), &mut pending, 2_000, 500);
        assert_eq!(paths(&third), vec![vec!["IMG_1.HEIC", "IMG_1.MOV"]]);
        assert_eq!(third.waiting, 0);
    }

    #[test]
    fn stems_are_compared_without_case_and_only_within_one_directory() {
        let files = [
            entry("a/IMG_1.HEIC", 10, 5),
            entry("a/img_1.mov", 10, 5),
            entry("b/IMG_1.MOV", 10, 5),
        ];
        let mut pending = Pending::default();
        look(&files, &no_seen(), &mut pending, 1_000, 0);
        let second = look(&files, &no_seen(), &mut pending, 1_000, 0);
        assert_eq!(paths(&second), vec![vec!["a/IMG_1.HEIC", "a/img_1.mov"], vec!["b/IMG_1.MOV"]]);
    }

    #[test]
    fn a_video_arriving_after_its_picture_was_dealt_with_is_a_unit_of_its_own() {
        let files = [entry("IMG_1.HEIC", 10, 5), entry("IMG_1.MOV", 99, 6)];
        let seen = HashMap::from([("IMG_1.HEIC".to_string(), (10, 5))]);
        let mut pending = Pending::default();
        look(&files, &seen, &mut pending, 1_000, 500);
        let second = look(&files, &seen, &mut pending, 1_500, 500);
        assert_eq!(paths(&second), vec![vec!["IMG_1.MOV"]]);
    }

    #[test]
    fn a_file_that_vanished_is_forgotten_from_pending_and_reported_gone_if_it_was_dealt_with() {
        let mut pending = Pending::default();
        look(&[entry("waiting.jpg", 1, 1)], &no_seen(), &mut pending, 1_000, 500);
        assert_eq!(pending.len(), 1);
        let seen = HashMap::from([("done.jpg".to_string(), (2, 2)), ("also.jpg".to_string(), (3, 3))]);
        let result = look(&[], &seen, &mut pending, 1_100, 500);
        assert!(pending.is_empty());
        assert_eq!(result.gone, vec!["also.jpg".to_string(), "done.jpg".to_string()]);
        assert_eq!(result.waiting, 0);
    }

    #[test]
    fn a_file_renamed_between_looks_starts_waiting_under_its_new_name() {
        let mut pending = Pending::default();
        look(&[entry("old.jpg", 10, 5)], &no_seen(), &mut pending, 1_000, 500);
        let renamed = [entry("new.jpg", 10, 5)];
        let second = look(&renamed, &no_seen(), &mut pending, 1_500, 500);
        assert!(second.ready.is_empty());
        assert_eq!(second.waiting, 1);
        assert_eq!(pending.len(), 1);
        let third = look(&renamed, &no_seen(), &mut pending, 2_000, 500);
        assert_eq!(paths(&third), vec![vec!["new.jpg"]]);
    }

    #[test]
    fn ready_files_are_offered_again_until_the_caller_records_them() {
        let files = [entry("a.jpg", 10, 5)];
        let mut pending = Pending::default();
        look(&files, &no_seen(), &mut pending, 1_000, 500);
        let second = look(&files, &no_seen(), &mut pending, 1_500, 500);
        let third = look(&files, &no_seen(), &mut pending, 1_600, 500);
        assert_eq!(paths(&second), paths(&third));
        assert_eq!(pending.len(), 1);
        let seen = HashMap::from([("a.jpg".to_string(), (10, 5))]);
        let fourth = look(&files, &seen, &mut pending, 1_700, 500);
        assert!(fourth.ready.is_empty());
        assert!(pending.is_empty());
    }

    #[test]
    fn temporary_and_hidden_names_are_ignored() {
        for name in [
            ".syncthing.IMG_1.jpg.tmp",
            ".DS_Store",
            "IMG_1.jpg.part",
            "IMG_1.JPG.PARTIAL",
            "x.crdownload",
            "~lock",
            "a.TMP",
        ] {
            assert!(ignored(name), "{name} should be ignored");
        }
        for name in ["IMG_1.jpg", "tmp.jpg", "part"] {
            assert!(!ignored(name), "{name} should not be ignored");
        }
    }

    #[test]
    fn listing_gives_relative_paths_with_slashes_sorted_and_skips_ignored_names_and_hidden_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("b/deep")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("z.jpg"), b"zz").unwrap();
        std::fs::write(root.join("a/one.jpg"), b"1").unwrap();
        std::fs::write(root.join("b/deep/two.mov"), b"222").unwrap();
        std::fs::write(root.join("b/skip.part"), b"x").unwrap();
        std::fs::write(root.join(".DS_Store"), b"x").unwrap();
        std::fs::write(root.join(".hidden/inside.jpg"), b"x").unwrap();
        let listing = list_folder(root).unwrap();
        let got: Vec<(&str, u64)> = listing.entries.iter().map(|e| (e.path.as_str(), e.size)).collect();
        assert_eq!(got, vec![("a/one.jpg", 1), ("b/deep/two.mov", 3), ("z.jpg", 2)]);
        assert!(listing.unlisted.is_empty());
        assert!(listing.entries.iter().all(|e| e.modified_ns > 0));
    }

    #[test]
    fn listing_a_folder_that_is_not_there_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(list_folder(&tmp.path().join("missing")).is_err());
        let file = tmp.path().join("file.jpg");
        std::fs::write(&file, b"x").unwrap();
        assert!(list_folder(&file).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn listing_does_not_follow_symbolic_links() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("elsewhere.jpg"), b"x").unwrap();
        let root = tmp.path().join("watched");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("real.jpg"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("dir-link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("elsewhere.jpg"), root.join("file-link.jpg")).unwrap();
        let listing = list_folder(&root).unwrap();
        let got: Vec<&str> = listing.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(got, vec!["real.jpg"]);
    }

    /// macOS and Windows do not let such a name be created.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_not_valid_utf8_is_reported_and_not_listed() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.jpg"), b"a").unwrap();
        std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(b"b\xff.jpg")), b"b").unwrap();
        let listing = list_folder(dir.path()).unwrap();
        let paths: Vec<&str> = listing.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["a.jpg"]);
        assert_eq!(listing.unlisted.len(), 1);
        assert_eq!(listing.unlisted[0].reason, "the name is not valid UTF-8");
    }
}
