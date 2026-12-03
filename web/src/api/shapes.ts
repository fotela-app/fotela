// The shape of every answer is a value; the types come from the values.
// A key ending in "?" is optional.

export const str = "string", num = "number", bool = "boolean";

export type Shape =
  | typeof str
  | typeof num
  | typeof bool
  | { list: Shape }
  | { fields: { [key: string]: Shape } };

export function list<S extends Shape>(item: S): { list: S } {
  return { list: item };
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

export const account = object({ account_id: str, login: str, name: str, role: str });
export type Account = Infer<typeof account>;

export const session = object({ setup: bool, no_login: bool, "account?": account });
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

export const item = object(itemFields);
export type Item = Infer<typeof item>;

export const timelinePage = object({ items: list(item), more: bool, "next?": str });
export type TimelinePage = Infer<typeof timelinePage>;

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
  "changed?": object({ by: str, at: str }),
});
export type Album = Infer<typeof album>;
export const albums = object({ albums: list(album) });
/** An album shown to this account (`/api/v1/shared`): nothing of its sharing or of its library. */
export const shownAlbum = object({ album_id: str, title: str, count: num, "cover?": item });
export type ShownAlbum = Infer<typeof shownAlbum>;
export const shownAlbums = object({ albums: list(shownAlbum) });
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

export const asset = object({
  ...assetItemFields,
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
  "camera_make?": str,
  "camera_model?": str,
  "title?": str,
  "description?": str,
  "trashed_at?": str,
});
export type Asset = Infer<typeof asset>;

export const device = object({ device_id: str, name: str, created: str, "last_used?": str });
export type Device = Infer<typeof device>;

export const devices = object({ devices: list(device) });
export type Devices = Infer<typeof devices>;

export const managedAccount = object({
  account_id: str,
  login: str,
  name: str,
  role: str,
  created: str,
  disabled: bool,
  grants: list(object({ library: str, level: str })),
});
export type ManagedAccount = Infer<typeof managedAccount>;

export const managedAccounts = object({ accounts: list(managedAccount) });
export type ManagedAccounts = Infer<typeof managedAccounts>;

export const oneAccount = object({ account: managedAccount });
export type OneAccount = Infer<typeof oneAccount>;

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
