// What this browser remembers of "later": the photos are not asked for again at the start page.

const PHOTOS = "fotela.photos.later";

/** Holds for this page where storage is refused (a private window). */
let later = false;

export function photosLater(): boolean {
  if (later) return true;
  try {
    return window.localStorage.getItem(PHOTOS) !== null;
  } catch {
    return false;
  }
}

export function setPhotosLater(): void {
  later = true;
  try {
    window.localStorage.setItem(PHOTOS, "1");
  } catch {
    // Not kept: it holds for this page.
  }
}
