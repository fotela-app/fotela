//! What is made from every photo now, as the threads that make it last said: which version of faces
//! and which vectors. The mover asks before it removes an original that is in the storage as well,
//! so that a photo is not fetched back to look at it for the first time (OpenSpec `s3-originals`).

use crate::serve::App;
use fotela_core::search::VectorSpace;
use fotela_protocol::{ContentHash, LibraryId};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub(crate) struct Wanted {
    /// The version in use; none where faces are off.
    faces: Mutex<HashMap<LibraryId, Option<String>>>,
    /// Empty while search is off or paused. Nobody has said yet: none.
    spaces: Mutex<Option<Vec<VectorSpace>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn faces(app: &App, library: &LibraryId, version: Option<&str>) {
    let version = version.map(str::to_owned);
    let before = lock(&app.wanted.faces).insert(library.clone(), version.clone());
    if before != Some(version) {
        stir(app);
    }
}

pub(crate) fn vectors(app: &App, spaces: Vec<VectorSpace>) {
    let before = lock(&app.wanted.spaces).replace(spaces.clone());
    if before != Some(spaces) {
        stir(app);
    }
}

/// Some originals may be used up now.
fn stir(app: &App) {
    if let Some(mover) = &app.mover {
        mover.stir();
    }
}

/// Whether nothing more is to be made from this original. Its thumbnails are made here where no
/// photo worker makes them.
pub(crate) fn is_used_up(app: &App, library: &LibraryId, of: &ContentHash) -> bool {
    let faces = lock(&app.wanted.faces).get(library).cloned();
    let spaces = lock(&app.wanted.spaces).clone();
    // The server has just started.
    let (Some(faces), Some(spaces)) = (faces, spaces) else {
        return false;
    };
    let make = !app.workers.are_set_up();
    match app.viewer.is_used_up(library, of, faces.as_deref(), &spaces, make) {
        Ok(is) => is,
        Err(e) => {
            eprintln!("an original stays in the data directory for now: {e}");
            false
        }
    }
}
