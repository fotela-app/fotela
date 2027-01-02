// The shape of every answer is a value; the types come from the values.
// A key ending in "?" is optional.

export const str = "string", num = "number", bool = "boolean";

type Scalar = typeof str | typeof num | typeof bool;

/** What may be null: a string, number or boolean, or a list of them. No answer needs more. */
type Nullable = Scalar | { list: Scalar };

export type Shape = Scalar | { list: Shape } | { fields: { [key: string]: Shape } } | { orNull: Nullable };

export function list<S extends Shape>(item: S): { list: S } {
  return { list: item };
}

/** The value is there, and is either a `shape` or null. */
export function orNull<S extends Nullable>(shape: S): { orNull: S } {
  return { orNull: shape };
}

export function object<F extends Record<string, Shape>>(fields: F): { fields: F } {
  return { fields };
}

type Pretty<T> = { [K in keyof T]: T[K] } & {};

type Fields<F> = Pretty<
  { [K in keyof F as K extends `${string}?` ? never : K]: Infer<F[K]> } & {
    [K in keyof F as K extends `${infer N}?` ? N : never]?: Infer<F[K]>;
  }
>;

export type Infer<S> = S extends typeof str
  ? string
  : S extends typeof num
    ? number
    : S extends typeof bool
      ? boolean
      : S extends { list: infer I }
        ? Infer<I>[]
        : S extends { fields: infer F }
          ? Fields<F>
          : S extends { orNull: infer I }
            ? Infer<I> | null
            : never;

function kindOf(value: unknown): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "list";
  return typeof value;
}

/** Null when `value` is exactly of `shape`, else where and how it is not ("items[3].name: missing"). A field the shape does not know is a mismatch. */
export function mismatch(shape: Shape, value: unknown, at = ""): string | null {
  const where = at === "" ? "value" : at;
  if (typeof shape === "string") {
    return typeof value === shape ? null : `${where}: expected ${shape}, found ${kindOf(value)}`;
  }
  if ("orNull" in shape) return value === null ? null : mismatch(shape.orNull, value, at);
  if ("list" in shape) {
    if (!Array.isArray(value)) return `${where}: expected list, found ${kindOf(value)}`;
    for (let i = 0; i < value.length; i++) {
      const found = mismatch(shape.list, value[i], `${at}[${i}]`);
      if (found !== null) return found;
    }
    return null;
  }
  if (kindOf(value) !== "object") return `${where}: expected object, found ${kindOf(value)}`;
  const record = value as Record<string, unknown>;
  const known = new Set<string>();
  for (const [key, field] of Object.entries(shape.fields)) {
    const optional = key.endsWith("?");
    const name = optional ? key.slice(0, -1) : key;
    known.add(name);
    const path = at === "" ? name : `${at}.${name}`;
    if (!(name in record) || record[name] === undefined) {
      if (optional) continue;
      return `${path}: missing`;
    }
    const found = mismatch(field, record[name], path);
    if (found !== null) return found;
  }
  for (const name of Object.keys(record)) {
    if (!known.has(name)) return `${at === "" ? name : `${at}.${name}`}: unknown`;
  }
  return null;
}

/** `outside`: signs in with the sign-in service, and has no password here. */
export const account = object({ account_id: str, login: str, name: str, role: str, "outside?": bool });
export type Account = Infer<typeof account>;

/**
 * `sign_in`: the sign-in service this server names. `confirmed_s`: for so many seconds yet, having signed in there
 * again stands in for the password.
 */
export const session = object({
  setup: bool,
  no_login: bool,
  "look_only?": bool,
  /** The storage of the originals does not answer: what is only there cannot be opened. */
  "storage_away?": bool,
  "sign_in?": object({ name: str }),
  "account?": account,
  "confirmed_s?": num,
});
export type Session = Infer<typeof session>;

export const library = object({
  library_id: str,
  slug: str,
  name: str,
  level: str,
  uploads: bool,
  dated: num,
  undated: num,
  trashed: num,
});
export type Library = Infer<typeof library>;

export const libraries = object({ libraries: list(library) });
export type Libraries = Infer<typeof libraries>;

const itemFields = {
  id: str,
  mime: str,
  version: str,
  thumb: bool,
  "aspect?": num,
  "captured?": str,
  "duration_ms?": num,
  "name?": str,
  "live_video?": bool,
  "favorite?": bool,
} as const;

/** A face on a photo that is a person's: `named` by someone, or else matched by fotela. */
const personFace = object({ box: list(num), named: bool });
export type PersonFace = Infer<typeof personFace>;

export const item = object(itemFields);
/** `person_faces` only among a person's photos: theirs on the photo. */
export type Item = Infer<typeof item> & { person_faces?: PersonFace[] | undefined };

export const timelinePage = object({ items: list(item), more: bool, "next?": str });
export type TimelinePage = Omit<Infer<typeof timelinePage>, "items"> & { items: Item[] };
/** A page of a person's photos. */
export const personPage = object({ items: list(object({ ...itemFields, person_faces: list(personFace) })), more: bool, "next?": str });

export const months = object({ months: list(object({ month: str, count: num })) });
export type Months = Infer<typeof months>;

export const trashPage = object({
  items: list(object({ ...itemFields, trashed_at: str, kept_until: str })),
  more: bool,
  "next?": str,
});
export type TrashPage = Infer<typeof trashPage>;

export const submitted = object({ seq: num, op_id: str, duplicate: bool });
export type Submitted = Infer<typeof submitted>;

const { "favorite?": _optionalFavorite, ...assetItemFields } = itemFields;

export const person = object({ account_id: str, name: str });
export type Person = Infer<typeof person>;
export const people = object({ people: list(person) });
/** An album in its library's list: with its sharing, and who changed it last (absent only for an album no record changed). */
export const album = object({
  album_id: str,
  title: str,
  count: num,
  "cover?": item,
  shared: bool,
  people: list(person),
  /** The groups of accounts it is shown to. */
  groups: list(object({ group_id: str, name: str })),
  "changed?": object({ by: str, at: str }),
});
export type Album = Infer<typeof album>;
export const albums = object({ albums: list(album) });
/** An album shown to this account (`/api/v1/shared`): nothing of its sharing or of its library. */
export const shownAlbum = object({ album_id: str, title: str, count: num, "cover?": item });
export type ShownAlbum = Infer<typeof shownAlbum>;
/** `/api/v1/shared`: each album and library says whether it is `new` since the account last said it looked. */
export const shownAlbums = object({
  albums: list(object({ album_id: str, title: str, count: num, "cover?": item, new: bool })),
  libraries: list(object({ slug: str, name: str, level: str, new: bool })),
});
/** One album by id (`/api/v1/albums/{id}`): a member also gets the sharing fields, which the page does not use here. */
export const sharedAlbum = object({
  album_id: str,
  title: str,
  count: num,
  "cover?": item,
  "shared?": bool,
  "people?": list(person),
  "changed?": object({ by: str, at: str }),
});
export const tagCount = object({ name: str, count: num });
export type TagCount = Infer<typeof tagCount>;
export const tags = object({ tags: list(tagCount) });
export const ids = object({ ids: list(str) });
export const batched = object({ op_id: str, "seq?": num, duplicate: bool, left_out: list(str) });
export type Batched = Infer<typeof batched>;

// ---- faces (OpenSpec `face-clustering`) ----------------------------------------

/** A face: its photo, and its box [x, y, w, h] in 1/10000 of the photo as shown upright. */
export const face = object({ asset: str, box: list(num) });
export type Face = Infer<typeof face>;

/**
 * How many people are named, and how many questions each list holds, whole (the queue cuts its lists at `limit`): the
 * same in `GET …/faces` and in the queue, made from the latest proposal less what was decided since. `skipped` counts
 * the questions about skipped faces, suggestions and groups together.
 */
export const faceCounts = object({ people: num, suggestions: num, groups: num, few: num, skipped: num, unmatched: num });
export type FaceCounts = Infer<typeof faceCounts>;

/** Why photos wait while no photo worker can be used, and since when, where there is a time to say. */
const photosWaiting = object({ reason: str, "since?": str });

/**
 * `GET …/faces`: whether the library finds faces, with which model, how far it has got, and what waits for an answer.
 * `waiting` while photos are left that no photo worker can be sent; no `since` when none has the model.
 */
export const facesState = object({
  enabled: bool,
  model: str,
  models: list(object({ name: str, available: bool, "personal_use_only?": bool, "reason?": str })),
  progress: object({ done: num, total: num, running: bool }),
  "waiting?": photosWaiting,
  counts: faceCounts,
  // What another model has to fetch from the storage of the originals.
  "fetch_bytes?": num,
});
export type FacesState = Infer<typeof facesState>;

/** The family member a person in photos is linked to; `relation` is what the member is to the reader. */
export const linkedMember = object({ member_id: str, name: str, has_account: bool, "relation?": str, "gender?": str });
/** A named person of a library; `cover` is missing when no face is left, `member` when the person is linked to nobody. */
export const namedPerson = object({ person_id: str, name: str, faces: num, "cover?": face, "member?": linkedMember });
export type NamedPerson = Infer<typeof namedPerson>;
export const namedPeople = object({ people: list(namedPerson), more: bool });

const faceGroup = object({ group_id: str, faces: list(face), size: num });

/** A face suggested for a person, and the faces near-identical to it that the same answer answers. */
const suggestedFace = object({ asset: str, box: list(num), similarity: num, alike: list(face) });

/** One person's suggested faces, the most similar first. */
const personSuggested = object({ person_id: str, name: str, faces: list(suggestedFace) });

/**
 * `GET …/faces/queue`: what to ask next. A group lists at most 24 of its `size` faces; `few` are the groups of a few
 * photos; `suggestions` is always empty (a face that matches a person is theirs); `skipped` the questions about faces skipped (`face.skip`), asked apart. `counts` are of the whole lists,
 * `more` says one was cut. `current` is false while the server has not yet made its questions again from every answer
 * recorded.
 */
export const faceQueue = object({
  suggestions: list(personSuggested),
  groups: list(faceGroup),
  few: list(faceGroup),
  skipped: object({ suggestions: list(personSuggested), groups: list(faceGroup) }),
  unmatched: list(object({ person_id: str, verdict: str, asset: str, box: list(num) })),
  counts: faceCounts,
  more: bool,
  current: bool,
});
export type FaceQueue = Infer<typeof faceQueue>;

/**
 * A face on the asset detail: `state` is "assigned", "suggested" or "unknown"; an unknown face names nobody. One
 * fotela matched to a person, and which is theirs without a question, is "suggested" with `matched`.
 */
export const assetFace = object({ box: list(num), state: str, "person_id?": str, "name?": str, "matched?": bool });
export type AssetFace = Infer<typeof assetFace>;

/** A place's name: the local one, and English and Chinese where the border file has them. */
export const placeName = object({ name: str, "en?": str, "zh?": str });
export type PlaceName = Infer<typeof placeName>;
/** From the sight nearby out; a part called as one before it is left out by the server. */
export const place = object({ "near?": placeName, "landmark?": placeName, "town?": placeName, "region?": placeName, "country?": placeName });
export type Place = Infer<typeof place>;

export const asset = object({
  ...assetItemFields,
  "faces?": list(assetFace),
  sort_ts: num,
  imported_at: str,
  favorite: bool,
  tags: list(str),
  albums: list(str),
  files: list(object({ role: str, mime: str, content_hash: str, size: num, "name?": str })),
  "captured_offset_min?": num,
  "width?": num,
  "height?": num,
  "orientation?": num,
  "gps?": object({ lat: num, lon: num }),
  "place?": place,
  "camera_make?": str,
  "camera_model?": str,
  "lens_model?": str,
  /** The physical length; `focal_length_35mm` is the 35 mm equivalent, which many cameras do not write. */
  "focal_length_mm?": num,
  "focal_length_35mm?": num,
  "f_number?": num,
  /** Seconds as the file writes them: "1/500", "2", "747943/1000000000". */
  "exposure_time?": str,
  "iso?": num,
  "exposure_bias_ev?": num,
  "title?": str,
  "description?": str,
  /** 1 to 5; absent when not rated. */
  "rating?": num,
  "trashed_at?": str,
});
export type Asset = Infer<typeof asset>;

/** `by` says how a device was added when not with the password: "code" is a one-time code; more words may come. */
export const device = object({ device_id: str, name: str, created: str, "last_used?": str, "by?": str });
export type Device = Infer<typeof device>;

export const devices = object({ devices: list(device) });
export type Devices = Infer<typeof devices>;

/** `POST /api/v1/devices/code` (201): the code is in this answer and nowhere else; `origin` is the address the phone uses. */
export const deviceCode = object({ code: str, origin: str, ends: str });
export type DeviceCode = Infer<typeof deviceCode>;

export const managedAccount = object({
  account_id: str,
  login: str,
  name: str,
  role: str,
  created: str,
  disabled: bool,
  removed: bool,
  "no_password?": bool,
  "outside?": bool,
  "ends?": str,
  grants: list(object({ library: str, level: str })),
});
export type ManagedAccount = Infer<typeof managedAccount>;

export const managedAccounts = object({ accounts: list(managedAccount) });
export type ManagedAccounts = Infer<typeof managedAccounts>;

export const oneAccount = object({ account: managedAccount });
export type OneAccount = Infer<typeof oneAccount>;

export const invitation = object({
  link_id: str, name: str, role: str, created: str, "ends?": str,
  /** "live", "used", "ended" or "withdrawn". */
  state: str,
  grants: list(object({ library: str, level: str })),
  groups: list(object({ group_id: str, name: str })),
  own_library: bool,
  "account_ends?": str,
  "relation?": object({ kind: str, of: str }),
});
export type Invitation = Infer<typeof invitation>;
export const invitations = object({ invitations: list(invitation) });
/** `POST /api/v1/invitations` (201) answers the token with the invitation; `GET …/{link_id}` answers it again while the invitation is live, but never one for an administrator. */
export const madeInvitation = object({ invitation, token: str });
export type MadeInvitation = Infer<typeof madeInvitation>;
export const oneInvitation = object({ invitation, "token?": str });
export const withdrawnInvitation = object({ invitation });
/** A collect link of an album as the contract gives it; `ends` absent means never. */
export const collectLink = object({
  link_id: str, album_id: str, "ends?": str, on: bool, review: bool, guests_see: bool, changed: str, files: num,
});
export type CollectLink = Infer<typeof collectLink>;
/** `GET …/collect` and the 201 of `POST …/collect`: the token, with the share address's origin when there is one. */
export const collectAnswer = object({ link: collectLink, token: str, "share_origin?": str });
export type CollectAnswer = Infer<typeof collectAnswer>;
/** `POST …/collect/{link_id}`: the link as changed. */
export const oneCollectLink = object({ link: collectLink });
/** A file a guest added that waits for a writer's decision. */
export const waitingFile = object({ id: str, version: str, guest_name: str, added: str });
export type WaitingFile = Infer<typeof waitingFile>;
/** `GET …/waiting`: the waiting files, oldest first. */
export const waiting = object({ assets: list(waitingFile) });
export type Waiting = Infer<typeof waiting>;
/** `POST …/waiting/let-in` and `…/leave-out`: the ids that moved. */
export const movedAssets = object({ assets: list(str) });
export type MovedAssets = Infer<typeof movedAssets>;
/** `POST /api/v1/accounts/{id}/reset` (201): shown once; the server keeps only its hash. */
export const resetLink = object({ token: str, ends: str });
export type ResetLink = Infer<typeof resetLink>;
/** A member of the family as `GET /api/v1/family` answers it. `relation` is what the member is to the reader; `account_id` is there while the member's account exists and is not removed. */
export const familyMember = object({
  member_id: str, name: str, has_account: bool, "account_id?": str, "gender?": str, memorial: bool, "relation?": str, rename_self: bool, has_picture: bool,
});
export type FamilyMember = Infer<typeof familyMember>;
export const family = object({ "me?": str, members: list(familyMember), relations: list(object({ kind: str, a: str, b: str })) });
export type Family = Infer<typeof family>;
/** `POST /api/v1/family/members` and `…/members/{id}`. */
export const oneMember = object({ member: familyMember });
export const group = object({ group_id: str, name: str, members: list(object({ account_id: str, name: str })) });
export type Group = Infer<typeof group>;
export const groups = object({ groups: list(group) });
/** `GET`/`POST /api/v1/libraries/{slug}/access`: who has the library by a grant of their own. No logins. */
export const access = object({
  accounts: list(object({ account_id: str, name: str, level: str })),
  groups: list(object({ group_id: str, name: str, level: str })),
});
export type Access = Infer<typeof access>;
/** `POST /api/admin/groups` and `POST /api/admin/groups/{id}`. */
export const oneGroup = object({ group });
export type SharedWithMe = Infer<typeof shownAlbums>;
/** `POST /api/join/look`: the name the invitation carries. */
export const joinLook = object({ name: str });

export const zoneNames = object({ zones: list(str) });
export type ZoneNames = Infer<typeof zoneNames>;

export const flagged = object({ months: list(object({ month: str, count: num })), other: num });
export type Flagged = Infer<typeof flagged>;

export const conversion = object({
  applied: bool,
  zone: str,
  zone_data: str,
  converted: num,
  outside_range: num,
  changed_since: num,
});
export type Conversion = Infer<typeof conversion>;

export const backup = object({
  supported: bool,
  settable: bool,
  external_libraries: list(str),
  "dir?": str,
  "password?": bool,
  "external?": bool,
  "running?": object({
    started: str,
    step: str,
    files_done: num,
    files_total: num,
    bytes_done: num,
    bytes_total: num,
  }),
  "last?": object({
    backup_id: str,
    time: str,
    complete: bool,
    "problems?": list(object({ "library?": str, "asset_id?": str, file: str, wrong: str })),
    "problem_count?": num,
    "not_covered?": list(str),
  }),
  "failed?": object({ time: str, message: str }),
});
export type Backup = Infer<typeof backup>;

/** `GET /api/backup/backups`: the backups that can be restored, newest first, as last read; `looking`: they are being read. */
export const backups = object({
  looking: bool,
  /** This server can copy a backup into a storage. */
  "into_storage?": bool,
  "backups?": list(
    object({
      backup_id: str,
      time: str,
      complete: bool,
      /** `bytes` is what it holds, `added` the room it takes: most was stored before. */
      "figures?": object({ files: num, bytes: num, added: num, seconds: num }),
      "external?": object({ libraries: list(str), bytes: num }),
      /** The bytes of the originals in it, which `figures.bytes` includes. */
      "originals_bytes?": num,
    }),
  ),
  "bytes?": num,
  "disk?": object({ total: num, free: num }),
  "problem?": str,
});
export type Backups = Infer<typeof backups>;
export type OneBackup = NonNullable<Backups["backups"]>[number];

/** `GET /api/backup/look`: what the last look for missing files found; every field is absent when there is none. */
export const backupLook = object({
  "look_id?": str,
  "time?": str,
  "full?": bool,
  "count?": num,
  "damaged?": num,
  "held?": num,
  /** Metadata no backup has that can be made again from the photo; `bare`: without its albums, tags and names. */
  "remade?": num,
  "bare?": num,
  /** Lost photos that are in the library again, as new ones. */
  "again?": num,
  "files?": list(object({ library: str, file: str, wrong: str, "backup?": str, "remade?": str })),
});
export type BackupLook = Infer<typeof backupLook>;

// ---- the administrator's console (`/api/admin/…`, `/api/watch`) --------------

/** A listening value and where it came from: `from` is "flag", "saved" or "default"; `flag` names the flag. */
const setting = <S extends Shape>(value: S) => object({ value, from: str, "flag?": str });

export const libraryCounts = object({
  slug: str,
  library_id: str,
  name: str,
  assets: num,
  trashed: num,
  blobs: num,
  bytes: num,
  albums: num,
  journal_seq: num,
});
export type LibraryCounts = Infer<typeof libraryCounts>;

/**
 * A change of where the server listens that waits to be kept: the server listens there as well as where it did, until
 * a page at the new address keeps it (`here`: this page can) or `seconds_left` run out and it goes back.
 */
export const pendingListening = object({
  listen: str,
  origins: list(str),
  trust_proxy: list(str),
  seconds_left: num,
  here: bool,
  /** When the change moves the share address too: where guests come in after it (null: no share address). */
  "share_listen?": orNull(str),
  "share_origins?": list(str),
});
export type PendingListening = Infer<typeof pendingListening>;

/**
 * The machine and the server's use of it, the same in `GET /api/admin/server` and `GET /api/v1/server`. Bytes are whole
 * numbers; a figure not known yet is null: `process_cpu_percent` (the server's share of every core, 0 to 100) until it
 * has been sampled twice, the caches' sizes until they have been measured, `load_average` on Windows.
 */
export const resources = object({
  cpu_cores: num,
  load_average: orNull(list(num)),
  process_cpu_percent: orNull(num),
  memory_total: num,
  memory_available: num,
  process_memory: orNull(num),
  disk_total: num,
  disk_available: num,
  originals_bytes: orNull(num),
  thumbnails_bytes: orNull(num),
  index_bytes: orNull(num),
});
export type Resources = Infer<typeof resources>;

/**
 * `GET /api/admin/server`. A helper is the program found, or null when there is none. `listen`, `origins` and
 * `trust_proxy` are the setting in force at the next start; `pending` a change that waits to be kept. `folder_dialog`:
 * this page is open on the computer the server runs on, whose system has a folder dialog the server can open.
 */
export const serverState = object({
  version: str,
  uptime_seconds: num,
  /** Null where whoever runs the server hides the computer: `fixed` has `computer`, and its figures in `resources` are 0 or null. */
  data_dir: orNull(str),
  mode: str,
  lock: str,
  listen: setting(str),
  origins: setting(list(str)),
  trust_proxy: setting(list(str)),
  /** The share address, where guests come in when it is not this one; null when there is none. */
  share_listen: setting(orNull(str)),
  share_origins: setting(list(str)),
  login: str,
  helpers: object({ heif: orNull(str), raw: orNull(str), video: orNull(str), backup: orNull(str) }),
  empty_trash: bool,
  recovery: list(str),
  resources,
  libraries: list(libraryCounts),
  "pending?": pendingListening,
  folder_dialog: bool,
  /** What whoever runs the server has fixed, by name: a change to it is refused with the code `fixed`. */
  fixed: list(str),
  "originals?": object({ waiting: num, waiting_bytes: num, "oldest?": str, late: bool, to_delete: num, "trouble?": str, away: bool, "trouble_since?": str, damaged: num }),
});
export type ServerState = Infer<typeof serverState>;

/**
 * `GET /api/admin/folders`: the subfolders of a folder on the server (of the nearest one above it that is there), the
 * folder above it (null at a root), the roots (`/`, or each drive on Windows), whether there were too many to list, and
 * why it could not be read.
 */
export const folderListing = object({
  path: str,
  parent: orNull(str),
  folders: list(object({ name: str, path: str })),
  roots: list(str),
  truncated: bool,
  "free?": num,
  problem: orNull(str),
});
export type FolderListing = Infer<typeof folderListing>;

/** `POST /api/admin/folder-dialog`: the folder chosen, or null when the person cancelled. */
export const folderChosen = object({ dir: orNull(str) });

const verifyFinding = object({ library: str, kind: str, subject: str, detail: str, level: str });
export type VerifyFinding = Infer<typeof verifyFinding>;
const scanFinding = object({ path: str, reason: str });
export type ScanFinding = Infer<typeof scanFinding>;
const trashFinding = object({ library: str, locator: str, content_hash: str });
export type TrashFinding = Infer<typeof trashFinding>;

const ended = { "library?": str, started: str, finished: str, ok: bool, summary: str } as const;

const putBackFindings = object({ done: num, "bare?": num, left: list(object({ library: str, file: str, why: str })), left_count: num });
const copyStorage = object({ endpoint: str, region: str, bucket: str, folder: str });
/** `made`: the copy is a data directory; without it the job ended before that. */
const copyFindings = object({
  dir: str,
  time: str,
  "made?": bool,
  "complete?": bool,
  "external_dir?": orNull(str),
  "not_checked?": orNull(str),
  "errors?": num,
  "watched?": num,
  "listening_set_aside?": bool,
  "search_helper_set_aside?": bool,
  "workers_set_aside?": bool,
  "sign_in_set_aside?": bool,
  "originals_set_aside?": bool,
  "external_not_restored?": list(str),
  /** Where the photos of a copy go, when that is a storage. */
  "storage?": copyStorage,
  "not_sent?": list(object({ library: str, file: str, wrong: str })),
  "not_sent_count?": num,
  /** The rest are of a copy into a storage that was not made; `done` and `total` are bytes. */
  "backup_id?": str,
  "sent?": bool,
  "silent?": bool,
  "done?": num,
  "total?": num,
});

/** `storage`: of a copy into one. */
const job = object({ kind: str, "library?": str, started: str, "step?": str, progress: object({ done: num, total: num }), "storage?": object({ bucket: str, folder: str }) });

/** `GET /api/admin/jobs`: the job that runs, the putting back that goes on `beside` it, and how the last of each kind ended; each kind finds its own things. */
export const jobs = object({
  "running?": job,
  "beside?": job,
  last: object({
    "backup?": object(ended),
    "scan?": object({ ...ended, "findings?": list(scanFinding) }),
    "verify?": object({ ...ended, "findings?": list(verifyFinding) }),
    "trash?": object({ ...ended, "findings?": list(trashFinding) }),
    "download?": object(ended),
    "look?": object(ended),
    "put_back?": object({ ...ended, "findings?": putBackFindings }),
    "copy?": object({ ...ended, "findings?": copyFindings }),
  }),
});
export type Jobs = Infer<typeof jobs>;
export type JobKind = keyof Jobs["last"];
export type Ended = Infer<{ fields: typeof ended }>;

const skipped = object({ path: str, reason: str });
export type Skipped = Infer<typeof skipped>;

/** A long list as the move from another service gives it: how many, and the first hundred at most. */
const cut = <S extends Shape>(item: S) => object({ count: num, first: list(item) });
const decided = object({ recorded: num, already_had: num, before: num, refused: num });

/** What a move looked at (`applied` false) or brought in; `stopped` is why it did not get through. */
export const migrateReport = object({
  applied: bool,
  stopped: orNull(str),
  notes: cut(str),
  files: object({
    total: num,
    new: num,
    new_bytes: num,
    already_there: num,
    another_copy: num,
    in_trash: num,
    purged: num,
    not_reached: num,
    left_out: list(object({ reason: str, files: num })),
    not_a_photo: cut(skipped),
    unreadable: cut(skipped),
  }),
  decided: object({
    captured: decided,
    description: decided,
    place: decided,
    favorite: decided,
    rating: decided,
    tags: decided,
    names: decided,
    in_albums: decided,
  }),
  albums: object({ new: cut(str), stay_deleted: num }),
  months: list(object({ month: str, tagged: num, offset_min: orNull(num), based_on: num, from_month: orNull(str) })),
});
export type MigrateReport = Infer<typeof migrateReport>;

const asked = { run: num, source: str, folder: str, library: str, apply: bool, started: str } as const;

/** `GET /api/admin/migrate`: the services there are, the move that runs and how the last one ended. */
export const migrateState = object({
  sources: list(object({ id: str, service: str })),
  "running?": object({
    ...asked,
    stopping: bool,
    bytes_read: num,
    progress: object({ step: str, done: num, total: num }),
    // It began before the server last started, and went on by itself.
    "resumed?": bool,
  }),
  // Exactly one of `refused`, `failed` and `report`.
  "last?": object({
    ...asked,
    finished: str,
    stop_asked: bool,
    "resumed?": bool,
    "free?": num,
    "refused?": str,
    "failed?": str,
    "report?": migrateReport,
  }),
});
export type MigrateState = Infer<typeof migrateState>;

export const watchedFolder = object({
  dir: str,
  library: str,
  delete_after_import: bool,
  reachable: bool,
  problem: orNull(str),
  imported: num,
  duplicates: num,
  skipped: list(skipped),
  failed: list(skipped),
  waiting: num,
  notifications: orNull(bool),
  last_scan: orNull(str),
});
export type WatchedFolder = Infer<typeof watchedFolder>;

/** `GET /api/watch`; `problem` is what keeps the watcher from following `watch.json`. */
export const watchState = object({ folders: list(watchedFolder), "problem?": str });
export type WatchState = Infer<typeof watchState>;

/** What adding a watched folder or changing its switch answers. */
export const watchSetting = object({ dir: str, library: str, delete_after_import: bool });

/** A library as `POST /api/admin/libraries` recorded it. */
export const createdLibrary = object({ v: num, library_id: str, slug: str, name: str, created_at: str, "external_root?": str });

/** `GET /api/admin/trash`: what emptying would remove now; `refused` is why it would remove nothing. */
export const trashPlan = object({
  older_than_s: num,
  libraries: list(object({ slug: str, assets: num, bytes: num, leftovers: num })),
  "refused?": str,
});
export type TrashPlan = Infer<typeof trashPlan>;

/** `POST /api/admin/listen`: `origin` is where the page goes now, to keep the change within `keep_within_s`. */
export const moved = object({
  origin: str,
  listen: str,
  origins: list(str),
  trust_proxy: list(str),
  keep_within_s: num,
  "share_listen?": orNull(str),
  "share_origins?": list(str),
});
export type Moved = Infer<typeof moved>;

/** The answer of a job that has begun (202). */
export const begun = object({});

/** `POST /api/v1/sign-in` (201): the browser keeps the secret and the number; the code goes to the phone in a link. */
export const signInStart = object({ code: str, secret: str, number: num, ends: str });
export type SignInStart = Infer<typeof signInStart>;
/** `POST /api/v1/sign-in/wait`: 200 with `account` once the phone approved, 202 with `state` "waiting" while nothing happened. */
export const signInWaited = object({ "account?": account, "state?": str });
export type SignInWaited = Infer<typeof signInWaited>;

// ---- search ---------------------------------------------------------------------

/** A library's photos with a vector: `passed_over` those no picture could be made of. */
const searchProgress = object({ done: num, total: num, passed_over: num, "running?": bool, "seconds_left?": num });

/**
 * A switch to another model, or its upgrade (`why` "upgrade"): its progress, with `waiting` while photos are left
 * that no photo worker can be sent, or why it is held.
 */
const searchSwitch = object({ model: str, "identity?": str, why: str, "held?": str, "progress?": searchProgress, "waiting?": photosWaiting });

/**
 * `GET /api/v1/libraries/{slug}/search/state`: whether search can be used, and how far the library's photos are.
 * `max_characters` is the longest search text taken; an older server leaves it out and takes 1,000.
 */
export const searchState = object({
  ready: bool,
  "reason?": str,
  "checking?": bool,
  model: str,
  speed: str,
  "max_characters?": num,
  progress: searchProgress,
  "waiting?": photosWaiting,
  "switch?": searchSwitch,
});
export type SearchState = Infer<typeof searchState>;

/** `GET /api/v1/libraries/{slug}/search`: the nearest photos first; `searched` those ranked, `waiting` those with no vector yet. */
export const searchPage = object({ items: list(item), more: bool, "next?": str, searched: num, waiting: num, "likely?": num });
export type SearchPage = Infer<typeof searchPage>;

const searchPack = object({
  id: str,
  name: str,
  family: str,
  dim: num,
  licence: str,
  size: num,
  installed: bool,
  removable: bool,
  // The model that took its place.
  "replaced_by?": str,
  // `short`: the computer search runs on has less than the minimum.
  "memory?": object({ minimum: num, recommended: num, "short?": bool }),
});
export type SearchPack = Infer<typeof searchPack>;

/** `GET /api/admin/search/model`: the models, the one chosen and the one serving, a switch, the speeds, and where the helper runs. */
export const searchModel = object({
  ready: bool,
  "reason?": str,
  "checking?": bool,
  model: str,
  speed: str,
  "max_characters?": num,
  "identity?": str,
  "serving?": str,
  "switch?": searchSwitch,
  "download?": object({ model: str, done: num, total: num }),
  "download_failed?": object({ model: str, reason: str }),
  // What another model has to fetch from the storage of the originals.
  "fetch_bytes?": num,
  packs: list(searchPack),
  speeds: list(str),
  // Photo workers look at the photos: of the speeds, only whether it is paused matters.
  "workers?": bool,
  // `slow_cpu`: its processor, which it looked at itself, is one the model runs slowly on.
  // `shared`: by several households, for search texts only; `operator`: named in config.toml, not chosen on the page.
  helper: object({ where: str, "address?": str, "version?": str, "outdated?": bool, "memory?": num, "slow_cpu?": bool, "shared?": bool, "operator?": bool }),
});
export type SearchModel = Infer<typeof searchModel>;

const faceModel = object({
  name: str,
  available: bool,
  licence: str,
  "personal_use_only?": bool,
  "reason?": str,
  // Missing where photo workers look at the photos: the models are theirs.
  "ships?": bool,
  // Bytes on the disk of a downloaded one.
  "downloaded?": num,
  "removable?": bool,
  "offer?": object({ download: num, size: num }),
});
export type FaceModel = Infer<typeof faceModel>;
/** `GET /api/admin/faces`: the server's face model (missing while its libraries differ), the models, a download, and each library. */
export const faceModels = object({
  "model?": str,
  models: list(faceModel),
  libraries: list(object({ slug: str, name: str, enabled: bool, model: str, progress: object({ done: num, total: num, running: bool }) })),
  workers: bool,
  checking: bool,
  "download?": object({ model: str, done: num, total: num, checking: bool }),
  "failed?": object({ model: str, reason: str }),
  // What another model has to fetch from the storage of the originals.
  "fetch_bytes?": num,
});
export type FaceModels = Infer<typeof faceModels>;

/** Whether a file of place names is in use, which, and a download as it goes. Sizes in bytes. */
const placesPart = {
  on: bool,
  "file?": object({ id: str, release: str, size: num }),
  offered: object({ id: str, download: num, size: num }),
  update: bool,
  "download?": object({ done: num, total: num }),
  "failed?": str,
  "damaged?": str,
  "waiting?": num,
  removing: bool,
} as const;
const landmarksState = object(placesPart);
export type LandmarksState = Infer<typeof landmarksState>;
/** `GET /api/admin/places`: the file of borders, which place names are on with, and that of landmarks. */
export const placesState = object({ ...placesPart, landmarks: landmarksState });
export type PlacesState = Infer<typeof placesState>;

// ---- similar photos -----------------------------------------------------------

export const similarPhoto = object({
  asset_id: str, v: str, "width?": num, "height?": num, bytes: num, mime: str, "name?": str,
  /** The photo's own local time, "2022-05-06T07:08:09". */
  "captured?": str, "camera?": str, position: bool, video: bool, named_faces: num,
  /** Those it matches directly; not for similar shots. */
  "matches?": list(object({ asset_id: str, how: str })),       // fingerprint, lined_up, same_second, raw
  "kept_with?": list(str),                                      // those a decision holds it together with
});
export const similarGroup = object({
  id: str, kind: str, "label?": str, photos: list(similarPhoto),
  choices: object({ recommended: str, largest: str, smallest: str, best: str }),
  reason: str,                                                  // most_detail, raw, has_details, has_video, whole_picture, sharpest, only_difference_is_size, imported_first
  less_certain: list(str), decided: num,
});
export const similarPage = object({ groups: list(similarGroup), total: num,
  less_certain: object({ lined_up: num, same_second: num, kept_before: num, raw_pair: num, not_measured: num }), external: bool, "next?": str });
export const similarState = object({
  state: str,                                                   // off, paused, looking, waiting, done
  "speed?": str, "step?": str,                                  // step: fingerprints, comparing
  "progress?": object({ done: num, total: num, passed_over: num }), "without_vector?": num, "seconds_left?": num,
  "waiting?": object({ reason: str, "photos?": num }),          // search_indexing, faces, backup, look_only, disk_full
  "limited?": object({ reason: str, "photos?": num }),          // search_off, search_paused, search_waiting, search_passed_over, model_unmeasured
  "found?": object({ copies: num, shots: num, raw_pairs: num, bytes: num }),
  kept: num, "last_looked?": str, "external_left_out?": bool,
});
export const similarAnswer = object({ groups: list(object({ op_id: str, kept: bool, "distinct_id?": str, "why?": str })) });
export const similarKept = object({ kept: list(object({ distinct_ids: list(str), at: str, "by?": object({ account_id: str, name: str }),
  photos: list(object({ asset_id: str, v: str, "trashed?": bool })) })), total: num, "next?": str });
export const similarCleared = object({ cleared: num });
export const similarSettings = object({ asked: bool, on: bool, speed: str, external: bool, has_external: bool,
  libraries: list(object({ slug: str, name: str, external: bool, state: similarState })) });
export type SimilarPhoto = Infer<typeof similarPhoto>;
export type SimilarGroup = Infer<typeof similarGroup>;
export type SimilarPage = Infer<typeof similarPage>;
export type SimilarState = Infer<typeof similarState>;
export type SimilarAnswer = Infer<typeof similarAnswer>;
export type SimilarKept = Infer<typeof similarKept>;
export type SimilarSettings = Infer<typeof similarSettings>;
