// Which of the chosen or dropped files are sent, and which two are the halves of one Live Photo.

const PICTURES = ["jpg", "jpeg", "jpe", "png", "gif", "webp", "heic", "heif", "hif", "avif", "dng"];
const VIDEOS = ["mp4", "mov", "m4v", "mkv", "webm", "avi", "3gp", "3g2", "mts"];

/** The extensions the server's importer knows: the same list as `GUEST_EXTENSIONS` in `crates/fotela/src/upload.rs`, held to it by a test. */
export const EXTENSIONS: readonly string[] = [...PICTURES, ...VIDEOS];

/** What the file picker offers: photos and videos, and by name those a browser has no type for. */
export const ACCEPT = ["image/*", "video/*", ...EXTENSIONS.map((one) => `.${one}`)].join(",");

/** A file and the folder it was dropped in ("" when it was chosen by itself). */
export type Found = { file: File; folder: string };

/** One photo or video to add: a file, or the picture and the video of a Live Photo, the picture first. */
export type Unit = File[];

function split(name: string): { stem: string; extension: string } {
  const dot = name.lastIndexOf(".");
  return dot <= 0 ? { stem: name, extension: "" } : { stem: name.slice(0, dot), extension: name.slice(dot + 1).toLowerCase() };
}

/**
 * The files as what they will be in the library: one picture and one video with the same name in the same folder are
 * one Live Photo, as `fotela import` takes them; everything else is by itself. `refused` are those whose name is not a
 * photo's or a video's. Hidden files (`.DS_Store`, `._IMG_1.JPG`) are no one's photos and are left out of both.
 */
export function sort(found: readonly Found[]): { units: Unit[]; refused: File[] } {
  const groups = new Map<string, File[]>();
  const refused: File[] = [];
  for (const { file, folder } of found) {
    if (file.name.startsWith(".")) continue;
    const { stem, extension } = split(file.name);
    if (!EXTENSIONS.includes(extension)) {
      refused.push(file);
      continue;
    }
    const key = `${folder}/${stem.toLowerCase()}`;
    const group = groups.get(key);
    if (group === undefined) groups.set(key, [file]);
    else group.push(file);
  }
  const isPicture = (file: File) => PICTURES.includes(split(file.name).extension);
  const units: Unit[] = [];
  for (const group of groups.values()) {
    const pictures = group.filter(isPicture);
    if (group.length === 2 && pictures.length === 1) units.push([pictures[0]!, group.find((file) => !isPicture(file))!]);
    else for (const file of group) units.push([file]);
  }
  return { units, refused };
}

async function everythingIn(entry: FileSystemEntry, folder: string, into: Found[]): Promise<void> {
  if (entry.isFile) {
    const file = await new Promise<File | null>((resolve) => (entry as FileSystemFileEntry).file(resolve, () => resolve(null)));
    if (file !== null) into.push({ file, folder });
    return;
  }
  if (entry.name.startsWith(".")) return;
  const reader = (entry as FileSystemDirectoryEntry).createReader();
  // A folder is given in pieces (a hundred names in Chromium), until an empty one.
  for (;;) {
    const piece = await new Promise<FileSystemEntry[]>((resolve) => reader.readEntries(resolve, () => resolve([])));
    if (piece.length === 0) return;
    for (const one of piece) await everythingIn(one, entry.fullPath, into);
  }
}

/** The files dropped, those in dropped folders included. What was dropped can be read only before the first `await`. */
export async function dropped(data: DataTransfer): Promise<Found[]> {
  const entries: FileSystemEntry[] = [];
  const plain: Found[] = [];
  for (const item of Array.from(data.items)) {
    if (item.kind !== "file") continue;
    const entry = typeof item.webkitGetAsEntry === "function" ? item.webkitGetAsEntry() : null;
    if (entry !== null) entries.push(entry);
    else {
      const file = item.getAsFile();
      if (file !== null) plain.push({ file, folder: "" });
    }
  }
  for (const entry of entries) await everythingIn(entry, "", plain);
  return plain;
}

/** The files of a file picker. */
export function chosen(files: FileList | readonly File[]): Found[] {
  return Array.from(files).map((file) => ({ file, folder: "" }));
}
