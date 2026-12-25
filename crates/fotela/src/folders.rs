//! `GET /api/admin/folders`: the folders of the computer the server runs on, for the page's
//! folder browser (a watched folder, the backup folder, an external library's folder). A browser
//! gives a page no path of the computer the server runs on, and is often on another computer,
//! so the page asks the server what it sees: in a container, the container's folders.
//!
//! It reads names only: the subfolders of one folder, never a file, never a file's content. It
//! writes nothing. The path chosen only fills a field: the route the page then sends checks it
//! as it checks a path typed.

use crate::serve::{App, Failure, Query};
use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// At most this many subfolders are listed; `truncated` says there were more.
const MOST: usize = 2_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Asked {
    path: Option<String>,
}

/// One folder's subfolders, as the page shows them.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Listing {
    /// The folder listed: the one asked for, or the nearest folder above it that is there.
    path: String,
    /// The folder above it; `None` at a root.
    parent: Option<String>,
    /// Its subfolders, by name without regard to case; names starting with `.` are left out.
    folders: Vec<Entry>,
    /// The roots to start from: `/` on Unix, each drive on Windows.
    roots: Vec<String>,
    truncated: bool,
    /// What is free on the folder's disk, when that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    free: Option<u64>,
    /// Why the folder could not be listed, when it could not.
    problem: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Entry {
    name: String,
    path: String,
}

/// `GET /api/admin/folders?path=`: the subfolders of `path`, or of the nearest folder above it
/// that is there; without `path`, of the home folder of the account the server runs as (else
/// the first root). A path that is not absolute is 400.
pub(crate) async fn list(State(app): State<Arc<App>>, Query(asked): Query<Asked>) -> Result<Response, Failure> {
    let start = match asked.path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(path) if !Path::new(path).is_absolute() => {
            return Err(Failure(StatusCode::BAD_REQUEST, "\"path\" is not an absolute path".into()));
        }
        Some(path) => Some(PathBuf::from(path)),
        None => None,
    };
    let mut listing = tokio::task::spawn_blocking(move || listing(start))
        .await
        .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()))?;
    if app.fixed.holds(fotela_core::Fixable::Computer) {
        listing.free = None;
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(listing)).into_response())
}

fn listing(start: Option<PathBuf>) -> Listing {
    let roots = roots();
    let fallback = || {
        std::env::home_dir()
            .filter(|home| home.is_dir())
            .unwrap_or_else(|| PathBuf::from(&roots[0]))
    };
    let mut path = start.unwrap_or_else(fallback);
    while !path.is_dir() {
        match path.parent() {
            Some(parent) => path = parent.to_path_buf(),
            None => {
                path = fallback();
                break;
            }
        }
    }
    let (folders, truncated, problem) = match subfolders(&path) {
        Ok((folders, truncated)) => (folders, truncated, None),
        Err(e) => (Vec::new(), false, Some(e.to_string())),
    };
    Listing {
        parent: path.parent().map(text),
        free: crate::resources::disk(&path).map(|(_, free)| free),
        path: text(&path),
        folders,
        roots,
        truncated,
        problem,
    }
}

fn subfolders(path: &Path) -> std::io::Result<(Vec<Entry>, bool)> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let Ok(entry) = entry else { continue };
        // A name that is not UTF-8 could not be sent back as it is.
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.starts_with('.') {
            continue;
        }
        // A link to a folder is a folder here, as it is to the routes that take the path.
        let full = entry.path();
        if full.is_dir() {
            folders.push(Entry { path: text(&full), name });
        }
    }
    folders.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    let truncated = folders.len() > MOST;
    folders.truncate(MOST);
    Ok((folders, truncated))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(windows)]
fn roots() -> Vec<String> {
    let found: Vec<String> = (b'A'..=b'Z')
        .map(|letter| format!("{}:\\", letter as char))
        .filter(|drive| Path::new(drive).is_dir())
        .collect();
    if found.is_empty() { vec!["C:\\".into()] } else { found }
}

#[cfg(not(windows))]
fn roots() -> Vec<String> {
    vec!["/".into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(listing: &Listing) -> Vec<&str> {
        listing.folders.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn a_folder_lists_its_subfolders_by_name_without_files_or_hidden_ones() {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["Zebra", "apple", "Mango", ".hidden"] {
            std::fs::create_dir(dir.path().join(sub)).unwrap();
        }
        std::fs::write(dir.path().join("photo.jpg"), b"x").unwrap();
        let listed = listing(Some(dir.path().to_path_buf()));
        assert_eq!(names(&listed), ["apple", "Mango", "Zebra"]);
        assert_eq!(listed.path, text(dir.path()));
        assert_eq!(listed.parent, dir.path().parent().map(text));
        assert_eq!(listed.folders[0].path, text(&dir.path().join("apple")));
        assert_eq!((listed.truncated, listed.problem), (false, None));
    }

    #[test]
    fn a_path_that_is_not_there_lists_the_nearest_folder_above_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("kept")).unwrap();
        std::fs::write(dir.path().join("a-file"), b"x").unwrap();
        for asked in [dir.path().join("gone/deeper"), dir.path().join("a-file")] {
            let listed = listing(Some(asked));
            assert_eq!(listed.path, text(dir.path()));
            assert_eq!(names(&listed), ["kept"]);
        }
    }

    #[test]
    fn a_root_has_no_parent_and_is_among_the_roots() {
        let root = PathBuf::from(&roots()[0]);
        let listed = listing(Some(root.clone()));
        assert_eq!(listed.parent, None);
        assert!(listed.roots.contains(&listed.path), "{listed:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_listed_and_one_to_a_file_is_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("real")).unwrap();
        std::fs::write(dir.path().join("file"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("linked")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("file"), dir.path().join("to-file")).unwrap();
        assert_eq!(names(&listing(Some(dir.path().to_path_buf()))), ["linked", "real"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_says_why() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let shut = dir.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = listing(Some(shut.clone()));
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Root reads anything: then there is nothing to say.
        if listed.problem.is_none() {
            eprintln!("running as root: an unreadable folder NOT TESTED");
            return;
        }
        assert_eq!(listed.path, text(&shut));
        assert!(listed.folders.is_empty());
    }
}
