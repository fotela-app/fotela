// The page's types held to the real server's answers: every shape of shapes.ts against a real answer.
import * as shapes from "../src/api/shapes.ts";
import { mismatch, type Shape } from "../src/api/shapes.ts";
import { opId } from "../src/api/opId.ts";
import type { Report } from "./report.ts";
import { copyFileSync, mkdtempSync } from "node:fs";
import { join } from "node:path";
import { freePort, madeUpTakeout, makeData, makeSimilar, savePort, start, type Running } from "./server.ts";

/** Optional fields no answer here has, or always has, and why. Key: `<shape>.<path>`; a list's items add no `[]`. */
export const NEVER_SEEN_HERE: Record<string, string> = {
  "session.look_only": "the contract's server is never look only; the console walk and the Rust tests have one that is",
  "session.storage_away": "the contract's originals are on the disk; the Rust tests have a storage that is away",
  "serverState.originals": "the contract's originals are on the disk; the Rust tests have them in a storage",
  "session.sign_in": "the contract's server names no sign-in service; the outside walk checks the session of one that does",
  "session.confirmed_s": "nobody in the contract signs in with a sign-in service; the outside walk checks it",
  "session.account.outside": "nobody in the contract signs in with a sign-in service; the outside walk checks it",
  "managedAccounts.accounts.outside": "nobody in the contract signs in with a sign-in service; the outside walk checks it",
  "oneAccount.account.outside": "nobody in the contract signs in with a sign-in service; the Rust tests do",
  "setup answer.account.outside": "an account made in setup has the password it was made with",
  "login answer.account.outside": "a login with a password is never by an account tied to a sign-in service",
  "signInWaited.account.outside": "nobody in the contract signs in with a sign-in service",
  "managedAccounts.accounts.no_password": "the contract's accounts all have a password; the Rust tests make one without",
  "oneAccount.account.no_password": "the contract's accounts all have a password; the Rust tests make one without",
  "managedAccounts.accounts.ends": "no account in the contract has an end",
  "serverState.pending.share_listen": "the contract never moves the share address; the Rust tests do",
  "serverState.pending.share_origins": "the contract never moves the share address; the Rust tests do",
  "moved.share_listen": "the contract never moves the share address; the Rust tests do",
  "moved.share_origins": "the contract never moves the share address; the Rust tests do",
  "serverState.share_listen.flag": "the contract starts no server with --share-listen; guest_door.rs does",
  "serverState.share_origins.flag": "the contract starts no server with --share-origin; guest_door.rs does",
  "oneAccount.account.ends": "no account in the contract has an end",
  "asset.trashed_at": "nothing is trashed in the samples, and the contract trashes nothing",
  "trashPage.next": "nothing is trashed in the samples, so the one page is the last",
  "asset.title": "no sample has a title",
  "asset.description": "the Takeout sidecars of the samples have an empty description, which is not stored",
  "asset.name": "every sample is imported from a file, which gives it a name",
  "asset.place": "place names are off in the contract, as nothing is downloaded there; the places walk checks them",
  "asset.faces": "faces are not turned on in the contract's libraries; the faces walk checks them",
  "asset.files.name": "every sample file was imported with a name",
  "migrateState.last.failed": "only a library that cannot be written ends so; the Rust tests do",
  "migrateState.last.free": "every system the walk runs on says how much is free",
  "migrateState.last.resumed": "only an import the server was killed during ends so; the Rust tests kill one",
  "migrateState.running.resumed": "only an import the server was killed during runs so; the Rust tests kill one",
  "backup.dir": "no backup folder is set in the samples, and the contract sets none",
  "backup.password": "no backup folder is set in the samples",
  "backup.external": "no backup folder is set in the samples",
  "backup.running": "no backup runs in the samples",
  "backup.last": "no backup was made in the samples",
  "backup.last.problems": "no backup was made in the samples",
  "backup.last.problem_count": "no backup was made in the samples",
  "backup.last.not_covered": "no backup was made in the samples",
  "backup.last.problems.library": "no backup was made in the samples",
  "backup.last.problems.asset_id": "no backup was made in the samples",
  "backup.failed": "no backup was tried in the samples",
  "folderListing.free": "the disk of every platform the contract runs on says what is free",
  "backups.into_storage": "the contract's libraries are not encrypted, so its server never offers it",
  "backups.backups": "no backup folder is set in the samples; the backup walk reads the list",
  "backups.bytes": "no backup folder is set in the samples; the backup walk reads the list",
  "backups.disk": "no backup folder is set in the samples; the backup walk reads the list",
  "backups.problem": "no backup folder is set in the samples; the backup walk reads the list",
  "backupLook.look_id": "nothing was looked for in the samples; the backup walk does",
  "backupLook.time": "nothing was looked for in the samples; the backup walk does",
  "backupLook.full": "nothing was looked for in the samples; the backup walk does",
  "backupLook.count": "nothing was looked for in the samples; the backup walk does",
  "backupLook.damaged": "nothing was looked for in the samples; the backup walk does",
  "backupLook.held": "nothing was looked for in the samples; the backup walk does",
  "backupLook.remade": "nothing was looked for in the samples; the backup walk does",
  "backupLook.bare": "nothing was looked for in the samples; the backup walk does",
  "backupLook.again": "nothing was looked for in the samples; the backup walk does",
  "backupLook.files": "nothing was looked for in the samples; the backup walk does",
  "albums.albums.changed": "every album in the samples is changed by a signed-in account; only a server without accounts leaves it out",
  "albums.albums.cover.name": "every sample is imported from a file, which gives it a name",
  "timelinePage.items.name": "every sample is imported from a file, which gives it a name",
  "jobs.running": "the contract's jobs are short, and the answer is read once each has ended",
  "jobs.beside": "nothing is put back while the contract reads the jobs; the backup walk puts a file back",
  "jobs.last.backup": "no backup is made in the contract",
  "jobs.last.look": "no backup folder is set in the contract; the backup walk looks for a missing file",
  "jobs.last.put_back": "no backup folder is set in the contract; the backup walk puts a file back",
  "jobs.last.copy": "no backup folder is set in the contract; the backup walk copies a backup",
  "jobs.last.download": "the contract's server has no search helper, so no search model is downloaded; the Rust tests do",
  "jobs.last.scan.library": "a scan is always of one library",
  "jobs.last.scan.findings": "every file of the contract's external folder can be read (an unreadable file cannot be made alike on every platform)",
  "jobs.last.verify.library": "a verify is of every library",
  "jobs.last.verify.findings": "the samples verify clean",
  "jobs.last.trash.library": "emptying the trash is of every library",
  "jobs.last.trash.findings": "nothing has been in the trash long enough to be removed, so no file is left over",
  "watchState.problem": "the watcher of the contract follows watch.json",
  "similarKept.kept.by": "every decision of the contract is made by a signed-in account",
  "similarPage.groups.photos.width": "every made-up photo has a size",
  "similarPage.groups.photos.height": "every made-up photo has a size",
  "similarPage.groups.photos.name": "every made-up photo was imported from a file, which gives it a name",
  "similarPage.groups.photos.matches": "similar shots name no matches, and they need search, which the contract has not",
  "similarState.step": "said only while the looking is at work, which an answer may or may not catch",
  "similarState.seconds_left": "said only while the looking is at work, which an answer may or may not catch",
  "similarState.waiting": "the contract's server has nothing else to do that the looking would wait for; the Rust tests do",
  "similarState.limited.photos": "the contract has no search, so the limit is always one that counts photos; only an unmeasured model has no count",
  "similarSettings.libraries.state.step": "said only while the looking is at work, which an answer may or may not catch",
  "similarSettings.libraries.state.seconds_left": "said only while the looking is at work, which an answer may or may not catch",
  "similarSettings.libraries.state.waiting": "the contract's server has nothing else to do that the looking would wait for; the Rust tests do",
  "similarSettings.libraries.state.limited.photos": "the contract has no search, so the limit is always one that counts photos; only an unmeasured model has no count",
  "trashPlan.refused": "no backup folder is set up in the contract",
  "serverState.origins.flag": "the contract starts servers with --port alone, or with nothing, never with --origin",
  "serverState.trust_proxy.flag": "the contract starts servers with --port alone, or with nothing, never with --trust-proxy",
};

// ---- which optional fields were met, present and absent ---------------------

type Seen = { present: number; absent: number };
const met = new Map<string, Seen>();

function walk(name: string, shape: Shape, value: unknown, at: string): void {
  if (typeof shape === "string" || "orNull" in shape) return;
  if ("list" in shape) {
    if (Array.isArray(value)) for (const one of value) walk(name, shape.list, one, at);
    return;
  }
  if (typeof value !== "object" || value === null) return;
  const record = value as Record<string, unknown>;
  for (const [key, field] of Object.entries(shape.fields)) {
    const optional = key.endsWith("?");
    const field_name = optional ? key.slice(0, -1) : key;
    const path = `${name}.${at === "" ? "" : `${at}.`}${field_name}`;
    if (optional) {
      const count = met.get(path) ?? { present: 0, absent: 0 };
      if (field_name in record) count.present++;
      else count.absent++;
      met.set(path, count);
    }
    if (field_name in record) walk(name, field, record[field_name], at === "" ? field_name : `${at}.${field_name}`);
  }
}

/** Throws, naming the field, when `value` is not exactly of `shape`; else remembers which optional fields it had. */
function expectShape(name: string, shape: Shape, value: unknown): void {
  const found = mismatch(shape, value);
  if (found !== null) throw new Error(`${name}: ${found}`);
  const known = Object.entries(shapes).find(([, one]) => one === shape);
  walk(known === undefined ? name : known[0], shape, value, "");
}

/** What the setup and login routes answer: the account only (the page's `session` type has more, and asks again). */
const accountOnly = shapes.object({ account: shapes.account });

// ---- talking to the server --------------------------------------------------

type Answer = { status: number; body: unknown };

function client(url: string) {
  let cookie = "";
  let bearer = "";
  async function call(method: string, path: string, body?: unknown, withBearer = false): Promise<Answer> {
    const headers: Record<string, string> = { accept: "application/json", Origin: url, "X-Fotela-Request": "1" };
    if (body !== undefined) headers["content-type"] = "application/json";
    if (withBearer) headers.authorization = `Bearer ${bearer}`;
    else if (cookie !== "") headers.cookie = cookie;
    const response = await fetch(url + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
    const set = response.headers.getSetCookie()[0];
    if (set !== undefined) cookie = set.split(";")[0] ?? "";
    const text = await response.text();
    let parsed: unknown = null;
    if (text !== "") {
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = text;
      }
    }
    return { status: response.status, body: parsed };
  }
  return {
    get: (path: string) => call("GET", path),
    post: (path: string, body: unknown) => call("POST", path, body),
    bearerGet: (path: string) => call("GET", path, undefined, true),
    useToken(token: string) {
      bearer = token;
    },
    forgetSession() {
      cookie = "";
    },
  };
}

type Api = ReturnType<typeof client>;

async function ok(api: Promise<Answer>, what: string): Promise<unknown> {
  const answer = await api;
  if (answer.status < 200 || answer.status > 299) {
    // An answer's own sentence never holds a secret; the request's body is not repeated.
    throw new Error(`${what}: status ${answer.status}: ${JSON.stringify(answer.body)}`);
  }
  return answer.body;
}

type Item = { id: string; name?: string; mime: string; live_video?: boolean; aspect?: number; captured?: string; duration_ms?: number };
type Page = { items: Item[]; more: boolean; next?: string };

// ---- the checks -------------------------------------------------------------

async function timelineChecks(report: Report, api: Api): Promise<void> {
  const pages: Page[] = [];
  await report.check("a first page and a last page of the dated timeline fit their shape", async () => {
    let after = "";
    for (let i = 0; i < 50; i++) {
      const page = (await ok(api.get(`/api/v1/libraries/family/timeline?undated=0&limit=240${after}`), "timeline")) as Page;
      expectShape(i === 0 ? "timeline first page" : "timeline page", shapes.timelinePage, page);
      pages.push(page);
      if (!page.more || page.next === undefined) break;
      after = `&after=${encodeURIComponent(page.next)}`;
    }
    if (pages.length < 3) throw new Error(`expected at least 3 pages of 240, found ${pages.length}`);
    const last = pages[pages.length - 1]!;
    if (last.more) throw new Error("the last page says there is more");
    if (pages[0]!.more !== true) throw new Error("the first page says there is no more");
  });
  const dated = pages.flatMap((p) => p.items);
  let undated: Item[] = [];
  await report.check("an undated page fits its shape", async () => {
    const page = (await ok(api.get("/api/v1/libraries/family/timeline?undated=1&limit=240"), "undated timeline")) as Page;
    expectShape("undated page", shapes.timelinePage, page);
    undated = page.items;
    if (undated.length === 0) throw new Error("the undated timeline is empty");
  });
  await report.check("the months and the first month's page fit their shapes", async () => {
    const listed = (await ok(api.get("/api/v1/libraries/family/months"), "months")) as shapes.Months;
    expectShape("months", shapes.months, listed);
    const first = listed.months[0];
    if (first === undefined) throw new Error("the months are empty");
    const page = (await ok(api.get(`/api/v1/libraries/family/months/${first.month}`), "month")) as Page;
    expectShape("month page", shapes.timelinePage, page);
    if (page.items.length === 0) throw new Error(`the newest month ${first.month} has no items`);
  });
  const all = [...dated, ...undated];
  const find = (what: string, test: (item: Item) => boolean): Item => {
    const found = all.find(test);
    if (found === undefined) throw new Error(`no sample is ${what}`);
    return found;
  };
  const assetOf = (what: string, test: (item: Item) => boolean) =>
    report.check(`the asset of ${what} fits its shape`, async () => {
      const item = find(what, test);
      expectShape(`asset of ${what}`, shapes.asset, await ok(api.get(`/api/v1/assets/${encodeURIComponent(item.id)}`), `asset of ${what}`));
    });
  await assetOf("turned.jpg", (i) => i.name === "turned.jpg");
  await assetOf("the Live Photo", (i) => i.live_video === true);
  await assetOf("a video", (i) => i.mime.startsWith("video/"));
  await assetOf("a plain picture", (i) => i.name === "wide.jpg");
  await assetOf("an undated picture", (i) => undated.includes(i));
  await report.check("every asset outside the bulk folder fits its shape", async () => {
    for (const item of all.filter((i) => !/^p\d{3}\.jpg$/.test(i.name ?? ""))) {
      expectShape(`asset ${item.name ?? "(no name)"}`, shapes.asset, await ok(api.get(`/api/v1/assets/${encodeURIComponent(item.id)}`), "asset"));
    }
  });
}

async function organiseChecks(report: Report, api: Api): Promise<void> {
  const op = (name: string, args: Record<string, unknown>) => ok(api.post("/api/v1/libraries/family/ops", { op_id: opId(), op: name, args }), name);
  let photo = "";
  let album = "";
  await report.check("albums with covers of every kind, an empty album and a tag are made through the operations", async () => {
    const all: Item[] = [];
    for (const undated of [0, 1]) {
      let after = "";
      for (let i = 0; i < 50; i++) {
        const page = (await ok(api.get(`/api/v1/libraries/family/timeline?undated=${undated}&limit=240${after}`), "timeline")) as Page;
        all.push(...page.items);
        if (!page.more || page.next === undefined) break;
        after = `&after=${encodeURIComponent(page.next)}`;
      }
    }
    const pick = (what: string, test: (item: Item) => boolean): string => {
      const found = all.find(test);
      if (found === undefined) throw new Error(`no sample is ${what}`);
      return found.id;
    };
    photo = pick("a dated picture with an aspect", (i) => i.mime.startsWith("image/") && i.captured !== undefined && i.aspect !== undefined && i.live_video !== true);
    // One album per cover, so that each optional field of a cover is met present and absent (the photo becomes a favourite below).
    const others = [
      pick("undated", (i) => i.captured === undefined),
      pick("a clip", (i) => i.duration_ms !== undefined),
      pick("the Live Photo", (i) => i.live_video === true),
      pick("without an aspect", (i) => i.aspect === undefined),
    ];
    album = opId();
    await op("album.create", { album_id: album, title: "Contract album" });
    await op("album.add", { album_id: album, assets: [photo] });
    for (const [n, cover] of others.entries()) {
      const id = opId();
      await op("album.create", { album_id: id, title: `Contract cover ${n + 1}` });
      await op("album.add", { album_id: id, assets: [cover] });
    }
    await op("album.create", { album_id: opId(), title: "Empty contract album" });
    await op("tag.add", { assets: [photo], tag: "contract" });
  });
  if (photo === "" || album === "") return;
  await report.check("the albums and the tags fit their shapes", async () => {
    const albums = (await ok(api.get("/api/v1/libraries/family/albums"), "albums")) as shapes.Infer<typeof shapes.albums>;
    expectShape("albums", shapes.albums, albums);
    if (albums.albums.length !== 6) throw new Error(`${albums.albums.length} albums are listed, not the six made`);
    const tags = (await ok(api.get("/api/v1/libraries/family/tags"), "tags")) as shapes.Infer<typeof shapes.tags>;
    expectShape("tags", shapes.tags, tags);
    if (!tags.tags.some((one) => one.name === "contract" && one.count === 1)) throw new Error("the tag is not listed with its one photo");
  });
  // No sample is rated (the files' own ratings are not read): the one rating is set here, so the field is met present.
  await report.check("a rating set with field.set is on the asset, which fits its shape", async () => {
    await op("field.set", { asset: photo, name: "rating", value: 4 });
    const rated = (await ok(api.get(`/api/v1/assets/${encodeURIComponent(photo)}`), "rated asset")) as shapes.Asset;
    expectShape("rated asset", shapes.asset, rated);
    if (rated.rating !== 4) throw new Error(`the asset's rating is ${String(rated.rating)}, not 4`);
  });
  await report.check("the assets and the ids of an album fit their shapes", async () => {
    const page = (await ok(api.get(`/api/v1/libraries/family/assets?album=${album}`), "assets of an album")) as Page;
    expectShape("assets of an album", shapes.timelinePage, page);
    if (page.items.length !== 1 || page.items[0]!.id !== photo) throw new Error("the album does not hold exactly the one photo");
    const ids = (await ok(api.get(`/api/v1/libraries/family/assets/ids?album=${album}`), "ids of an album")) as { ids: string[] };
    expectShape("ids of an album", shapes.ids, ids);
    if (ids.ids.join() !== photo) throw new Error("the ids of the album are not the one photo");
  });
  await report.check("a batch answer fits its shape, and the same op_id again is a duplicate", async () => {
    const body = { op_id: opId(), op: "favorite.set", args: { value: true, assets: [photo] } };
    const answer = (await ok(api.post("/api/v1/libraries/family/batch", body), "batch")) as { duplicate: boolean };
    expectShape("batch", shapes.batched, answer);
    if (answer.duplicate) throw new Error("the first sending is a duplicate");
    const again = await ok(api.post("/api/v1/libraries/family/batch", body), "batch again");
    expectShape("batch again", shapes.batched, again);
    if (!(again as { duplicate: boolean }).duplicate) throw new Error("the same op_id again is not a duplicate");
    // Nothing left to record: no seq, and the asset is named as left out.
    const missing = opId();
    const nothing = (await ok(
      api.post("/api/v1/libraries/family/batch", { op_id: opId(), op: "favorite.set", args: { value: true, assets: [missing] } }),
      "batch of a missing asset",
    )) as { left_out: string[]; seq?: number };
    expectShape("batch (nothing recorded)", shapes.batched, nothing);
    if (nothing.seq !== undefined || nothing.left_out.join() !== missing) throw new Error("a batch of a missing asset is not answered with no seq and the asset left out");
    expectShape("timeline with a favourite", shapes.timelinePage, await ok(api.get("/api/v1/libraries/family/timeline?undated=0&limit=240"), "timeline"));
    const albums = (await ok(api.get("/api/v1/libraries/family/albums"), "albums")) as shapes.Infer<typeof shapes.albums>;
    expectShape("albums with a favourite cover", shapes.albums, albums);
    if (albums.albums.find((one) => one.album_id === album)?.cover?.favorite !== true) throw new Error("the cover made a favourite is not marked so in the albums");
  });
}

async function libraryChecks(report: Report, api: Api): Promise<void> {
  await report.check("the libraries fit their shape", async () => {
    const answer = await ok(api.get("/api/v1/libraries"), "libraries");
    expectShape("libraries", shapes.libraries, answer);
  });
  await report.check("the trash fits its shape", async () => {
    expectShape("trash", shapes.trashPage, await ok(api.get("/api/v1/libraries/family/trash?limit=240"), "trash"));
  });
  await report.check("the zone names, the flagged months and a preview fit their shapes", async () => {
    expectShape("zone names", shapes.zoneNames, await ok(api.get("/api/time-zones"), "zone names"));
    const flagged = await ok(api.get("/api/libraries/family/time-zone"), "flagged");
    expectShape("flagged", shapes.flagged, flagged);
    const preview = await ok(
      api.post("/api/libraries/family/time-zone", { zone: "America/New_York", from: null, to: null, apply: false }),
      "conversion preview",
    );
    expectShape("conversion", shapes.conversion, preview);
    if ((preview as { applied: boolean }).applied) throw new Error("a preview says it was applied");
  });
}

/** Reads the jobs until the last of `kind` is a new one; that answer. */
async function untilEnded(api: Api, kind: string, before: unknown): Promise<unknown> {
  for (let i = 0; i < 300; i++) {
    const answer = (await ok(api.get("/api/admin/jobs"), "jobs")) as { running?: unknown; last: Record<string, { finished: string } | undefined> };
    const last = answer.last[kind];
    if (answer.running === undefined && last !== undefined && JSON.stringify(last) !== JSON.stringify(before)) return answer;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`no ${kind} ended within 30 s`);
}

/** The administrator's console: the server, the jobs, the watched folders, a new library of each kind, the trash. */
async function consoleChecks(report: Report, api: Api, dir: string, password: string): Promise<void> {
  await report.check("the server's state and the idle jobs fit their shapes", async () => {
    expectShape("server state", shapes.serverState, await ok(api.get("/api/admin/server"), "server"));
    expectShape("jobs (idle)", shapes.jobs, await ok(api.get("/api/admin/jobs"), "jobs"));
  });
  await report.check("the server's folders, where it starts and in a folder it made, fit their shape", async () => {
    expectShape("folders (start)", shapes.folderListing, await ok(api.get("/api/admin/folders"), "folders"));
    const listed = await ok(api.get(`/api/admin/folders?path=${encodeURIComponent(dir)}`), "folders of the walk");
    expectShape("folders", shapes.folderListing, listed);
    if (!(listed as shapes.FolderListing).folders.some((folder) => folder.name === "samples")) throw new Error(`the walk's folder lists no samples: ${JSON.stringify(listed)}`);
  });
  await report.check("a library of each kind is made, and a scan, a verify and emptying the trash end as jobs that fit their shape", async () => {
    expectShape("new library", shapes.createdLibrary, await ok(api.post("/api/admin/libraries", { slug: "contract-plain" }), "new library"));
    const folder = mkdtempSync(join(dir, "contract-external-"));
    copyFileSync(join(dir, "samples", "family", "big", "wide.jpg"), join(folder, "wide.jpg"));
    const external = await ok(api.post("/api/admin/libraries", { slug: "contract-external", external_root: folder }), "new external library");
    expectShape("new external library", shapes.createdLibrary, external);
    for (const [kind, path, body] of [
      ["scan", "/api/admin/libraries/contract-external/scan", { full: true, accept_empty: false }],
      ["verify", "/api/admin/verify", { full: true }],
      ["trash", "/api/admin/trash/empty", { password }],
    ] as const) {
      const before = ((await ok(api.get("/api/admin/jobs"), "jobs")) as { last: Record<string, unknown> }).last[kind];
      expectShape(`${kind} begun`, shapes.begun, await ok(api.post(path, body), `${kind} begun`));
      expectShape(`jobs after a ${kind}`, shapes.jobs, await untilEnded(api, kind, before));
    }
    expectShape("server state with four libraries", shapes.serverState, await ok(api.get("/api/admin/server"), "server"));
    expectShape("trash plan", shapes.trashPlan, await ok(api.get("/api/admin/trash"), "trash plan"));
  });
  await report.check("moving in from another service fits its shape before, while and after a check and an import run", async () => {
    const state = async () => {
      const now = await ok(api.get("/api/admin/migrate"), "migrate");
      expectShape("moving in", shapes.migrateState, now);
      return now as shapes.MigrateState;
    };
    const run = async (body: Record<string, unknown>) => {
      const before = (await state()).last?.run;
      await ok(api.post("/api/admin/migrate", body), "migrate begun");
      for (let i = 0; i < 4000; i++) {
        const now = await state();
        if (now.running === undefined && now.last?.run !== before) return now.last;
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
      throw new Error("the import has not ended after 20 s");
    };
    const what = { source: "takeout", folder: madeUpTakeout(dir, 500), library: "contract-plain" };
    const looked = await run({ ...what, apply: false });
    if (looked?.report?.files.new !== 503 || looked.free === undefined) throw new Error(`the check says ${JSON.stringify(looked?.report?.files)}`);
    const brought = await run({ ...what, apply: true });
    if (brought?.report?.files.new !== 2 || brought.report.files.not_a_photo.count !== 501 || brought.report.files.not_a_photo.first.length !== 100) throw new Error(`the import says ${JSON.stringify(brought?.report?.files).slice(0, 400)}`);
    const refused = await run({ ...what, folder: mkdtempSync(join(dir, "contract-plain-")), apply: false });
    if (refused?.refused === undefined) throw new Error(`a folder that is no export ends as ${JSON.stringify(refused)}`);
  });
  await report.check("a watched folder is added, changed and removed, and the watched folders fit their shape", async () => {
    expectShape("no watched folder", shapes.watchState, await ok(api.get("/api/watch"), "watch"));
    const folder = mkdtempSync(join(dir, "contract-watched-"));
    const added = await ok(api.post("/api/admin/watch", { dir: folder, library: "family", delete_after_import: false }), "watch add");
    expectShape("watched folder added", shapes.watchSetting, added);
    expectShape("watched folder changed", shapes.watchSetting, await ok(api.post("/api/admin/watch/change", { dir: folder, delete_after_import: false }), "watch change"));
    const recorded = (added as { dir: string }).dir;
    // The watcher reads watch.json again after the answer, once the pass under way has ended (measured: about 0.1 s here).
    let watched: unknown;
    for (let i = 0; i < 100; i++) {
      watched = await ok(api.get("/api/watch"), "watch");
      if ((watched as shapes.WatchState).folders.some((one) => one.dir === recorded)) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    expectShape("one watched folder", shapes.watchState, watched);
    if (!(watched as shapes.WatchState).folders.some((one) => one.dir === recorded)) throw new Error(`the folder added, ${recorded}, is not listed after 10 s: ${JSON.stringify(watched)}`);
    await ok(api.post("/api/admin/watch/remove", { dir: recorded }), "watch remove");
  });
}

async function stoppedFrom(server: Running, fn: () => Promise<void>): Promise<void> {
  try {
    await fn();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`${message}\n--- server stderr ---\n${server.stderr()}`);
  }
}

/** The routes of similar photos, off, paused and done, on the photos that have copies among them. */
async function similarChecks(report: Report, dir: string, bin: string, password: string): Promise<void> {
  const server = await start(makeSimilar(dir, bin), bin);
  const api = client(server.url);
  const library = "/api/v1/libraries/family";
  type Settings = shapes.Infer<typeof shapes.similarSettings>;
  type State = shapes.Infer<typeof shapes.similarState>;
  type Groups = shapes.Infer<typeof shapes.similarPage>;
  type Group = Groups["groups"][number];
  const settings = async (what: string): Promise<Settings> => {
    const answer = await ok(api.get("/api/admin/similar"), what);
    expectShape(what, shapes.similarSettings, answer);
    return answer as Settings;
  };
  const state = async (what: string): Promise<State> => {
    const answer = await ok(api.get(`${library}/similar/state`), what);
    expectShape(what, shapes.similarState, answer);
    return answer as State;
  };
  const listed = async (what: string, query = ""): Promise<Groups> => {
    const answer = await ok(api.get(`${library}/similar${query}`), what);
    expectShape(what, shapes.similarPage, answer);
    return answer as Groups;
  };
  const kept = async (what: string, query = ""): Promise<shapes.Infer<typeof shapes.similarKept>> => {
    const answer = await ok(api.get(`${library}/similar/kept${query}`), what);
    expectShape(what, shapes.similarKept, answer);
    return answer as shapes.Infer<typeof shapes.similarKept>;
  };
  // The answer to a change says how far the looking is at that moment, so it does not count for which fields were seen.
  const turn = async (change: Record<string, unknown>) => {
    const wrong = mismatch(shapes.similarSettings, await ok(api.post("/api/admin/similar", change), "similar settings"));
    if (wrong !== null) throw new Error(`similar settings (changed): ${wrong}`);
  };
  /** Waits without holding the answers on the way to the shapes: what they carry depends on the moment. */
  const until = async (want: string) => {
    let last = "";
    for (let n = 0; n < 1200; n++) {
      const answer = await ok(api.get(`${library}/similar/state`), "similar state");
      const wrong = mismatch(shapes.similarState, answer);
      if (wrong !== null) throw new Error(`similar state: ${wrong}`);
      last = (answer as State).state;
      if (last === want && (want !== "paused" || (answer as State).progress !== undefined)) return;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    throw new Error(`the state stayed ${last} and did not come to ${want}`);
  };
  const holding = (page: Groups, name: string): Group => {
    const found = page.groups.find((group) => group.photos.some((photo) => photo.name === name));
    if (found === undefined) throw new Error(`no group holds ${name}`);
    return found;
  };
  const idOf = (group: Group, name: string): string => group.photos.find((photo) => photo.name === name)?.asset_id ?? "";
  const op = (name: string, assets: string[]) => ok(api.post(`${library}/ops`, { op_id: opId(), op: name, args: { assets } }), name);
  try {
    await report.check("similar photos: off, every route fits its shape", () =>
      stoppedFrom(server, async () => {
        await ok(api.post("/api/setup", { login: "anna", name: "Anna", password }), "setup");
        const external = mkdtempSync(join(dir, "similar-external-"));
        await ok(api.post("/api/admin/libraries", { slug: "outside", external_root: external }), "an external library");
        if ((await settings("similar settings (never asked)")).asked) throw new Error("the question counts as answered");
        await state("similar state (never asked)");
        await listed("similar groups (off)");
        await listed("similar shots (off)", "?kind=shots");
        await kept("kept groups (none)");
      }),
    );
    await report.check("similar photos: paused before anything was looked at, every answer fits its shape", () =>
      stoppedFrom(server, async () => {
        await turn({ on: true, speed: "paused" });
        await until("paused");
        await state("similar state (paused)");
        expectShape("similar state (external, left out)", shapes.similarState, await ok(api.get("/api/v1/libraries/outside/similar/state"), "external state"));
        const now = await settings("similar settings (paused)");
        if (now.libraries.find((one) => one.slug === "outside")?.state.external_left_out !== true) throw new Error("the external library is not said to be left out");
      }),
    );
    await report.check("similar photos: looked at, the groups and the state fit their shapes", () =>
      stoppedFrom(server, async () => {
        await turn({ speed: "full" });
        await until("done");
        await state("similar state (done)");
        await settings("similar settings (done)");
        const all = await listed("similar groups");
        if (all.total !== 6) throw new Error(`${all.total} groups, not 6`);
        const first = await listed("similar groups (a first page)", "?limit=1");
        if (first.next === undefined) throw new Error("a first page of one group names no next one");
        await listed("similar groups (a second page)", `?limit=1&after=${encodeURIComponent(first.next)}`);
        await listed("similar groups (RAW and JPEG)", "?only=raw_pair");
        await listed("similar shots", "?kind=shots");
      }),
    );
    await report.check("similar photos: keeping, refusing, the kept groups and clearing them fit their shapes", () =>
      stoppedFrom(server, async () => {
        const all = await listed("similar groups (before keeping)");
        const chain = holding(all, "chain-first.jpg");
        const harbour = holding(all, "harbour.jpg");
        const third = idOf(chain, "chain-third.jpg");
        const group = (of: Group, keep: string[], trash: string[]) => ({ op_id: opId(), keep, trash, merge: false, decided: of.decided });
        const two = [idOf(chain, "chain-first.jpg"), idOf(chain, "chain-middle.jpg")];
        const whole = harbour.photos.map((photo) => photo.asset_id);
        const answer = await ok(api.post(`${library}/similar/keep`, { groups: [group(chain, two, [third]), group(harbour, whole, [])] }), "keep");
        expectShape("keep", shapes.similarAnswer, answer);
        // The third photo is in the trash by now, so the group is not as it says.
        const refused = await ok(api.post(`${library}/similar/keep`, { groups: [group(chain, two, [third])] }), "keep again");
        expectShape("keep (refused)", shapes.similarAnswer, refused);
        if ((refused as shapes.Infer<typeof shapes.similarAnswer>).groups[0]?.kept !== false) throw new Error("a group that had changed was settled");

        // Back from the trash, it is asked about with the two that were kept together.
        await op("asset.restore", [third]);
        let again: Groups | undefined;
        for (let n = 0; n < 100 && again === undefined; n++) {
          const now = await listed("similar groups (after a restore)");
          if (now.groups.some((one) => one.photos.some((photo) => photo.asset_id === third))) again = now;
          else await new Promise((resolve) => setTimeout(resolve, 250));
        }
        const back = again === undefined ? undefined : holding(again, "chain-third.jpg");
        if (back === undefined || !back.photos.some((photo) => (photo.kept_with?.length ?? 0) > 0)) throw new Error("the group does not say what was kept together");

        await op("asset.trash", [whole[0] ?? ""]);
        const both = await kept("kept groups");
        if (both.total !== 2) throw new Error(`${both.total} kept groups, not 2`);
        const page = await kept("kept groups (a first page)", "?limit=1");
        const one = page.kept[0];
        if (page.next === undefined || one === undefined) throw new Error("a first page of one kept group names no next one");
        await state("similar state (with kept groups)");
        expectShape("clear one", shapes.similarCleared, await ok(api.post(`${library}/similar/kept/clear`, { ids: one.distinct_ids }), "clear one"));
        expectShape("clear all", shapes.similarCleared, await ok(api.post(`${library}/similar/kept/clear`, { all: true }), "clear all"));
        // Off, the answer holds nothing that depends on the moment.
        expectShape("similar settings (turned off)", shapes.similarSettings, await ok(api.post("/api/admin/similar", { on: false }), "turn off"));
        await state("similar state (turned off again)");
        await listed("similar groups (turned off again)");
      }),
    );
  } finally {
    await server.stop();
  }
}

/** The whole contract: without accounts, with accounts, with an address for phones, and with `--no-login`. */
export async function contract(report: Report, dir: string, bin: string): Promise<void> {
  const password = "correct horse battery";
  let data = "";
  await report.check("a data directory is made from the samples", async () => {
    data = makeData(dir, bin);
  });
  if (data === "") return;

  // 1. no accounts
  {
    const server = await start(data, bin);
    const api = client(server.url);
    try {
      await report.check("the session without accounts fits its shape", () =>
        stoppedFrom(server, async () => {
          const session = (await ok(api.get("/api/v1/session"), "session")) as { setup: boolean };
          expectShape("session (no account)", shapes.session, session);
          if (!session.setup) throw new Error("a server without accounts does not say setup");
        }),
      );
      await libraryChecks(report, api);
      await timelineChecks(report, api);
      await organiseChecks(report, api);
    } finally {
      await server.stop();
    }
  }

  // 2. accounts
  {
    const server = await start(data, bin);
    const api = client(server.url);
    const ben = client(server.url);
    try {
      await report.check("an administrator is set up, a member added, a device logged in", () =>
        stoppedFrom(server, async () => {
          const set = await ok(api.post("/api/setup", { login: "anna", name: "Anna", password }), "setup");
          expectShape("setup answer", accountOnly, set);
          const added = await ok(
            api.post("/api/v1/accounts", { login: "ben", name: "Ben", role: "member", password }),
            "add account",
          );
          expectShape("one account", shapes.oneAccount, added);
          const id = (added as { account: { account_id: string } }).account.account_id;
          const granted = await ok(
            api.post(`/api/v1/accounts/${id}`, { grants: [{ library: "family", level: "reader" }] }),
            "grant",
          );
          expectShape("one account (changed)", shapes.oneAccount, granted);
          const session = await ok(ben.post("/api/v1/session", { login: "ben", password }), "member login");
          expectShape("login answer", accountOnly, session);
          for (const [who, one] of [["administrator", api], ["member", ben]] as const) {
            const now = (await ok(one.get("/api/v1/session"), `session of the ${who}`)) as { account?: unknown };
            expectShape(`session (${who})`, shapes.session, now);
            if (now.account === undefined) throw new Error(`the session of the ${who} has no account`);
          }
        }),
      );
      await report.check("the session of someone not logged in fits its shape", () =>
        stoppedFrom(server, async () => {
          const nobody = client(server.url);
          const answer = await nobody.get("/api/v1/session");
          if (answer.status !== 200) throw new Error(`session: status ${answer.status}`);
          expectShape("session (nobody)", shapes.session, answer.body);
        }),
      );
      await report.check("the libraries a member sees fit their shape", () =>
        stoppedFrom(server, async () => {
          const mine = (await ok(ben.get("/api/v1/libraries"), "member libraries")) as { libraries: { slug: string }[] };
          expectShape("libraries (member)", shapes.libraries, mine);
          if (mine.libraries.map((l) => l.slug).join() !== "family") throw new Error("a member sees more than the granted library");
        }),
      );
      await report.check("the devices, before and after one is used, fit their shape", () =>
        stoppedFrom(server, async () => {
          const login = (await ok(
            api.post("/api/v1/devices", { login: "anna", password, name: "Test phone" }),
            "device login",
          )) as { token?: unknown };
          if (typeof login.token !== "string") throw new Error("the device login answered without a token");
          expectShape("devices (unused)", shapes.devices, await ok(api.get("/api/v1/devices"), "devices"));
          api.useToken(login.token);
          await ok(api.bearerGet("/api/v1/libraries"), "a request with the token");
          expectShape("devices (used)", shapes.devices, await ok(api.get("/api/v1/devices"), "devices"));
        }),
      );
      await report.check("signing in with a phone: the start and the waits, answered 202 and 200, fit their shapes", () =>
        stoppedFrom(server, async () => {
          const login = (await ok(api.post("/api/v1/devices", { login: "anna", password, name: "Sign-in phone" }), "device login")) as { token: string };
          const phone = async (path: string, body: unknown): Promise<Answer> => {
            const response = await fetch(server.url + path, {
              method: "POST",
              headers: { accept: "application/json", "content-type": "application/json", authorization: `Bearer ${login.token}` },
              body: JSON.stringify(body),
            });
            const text = await response.text();
            return { status: response.status, body: text === "" ? null : JSON.parse(text) };
          };
          const browser = () => client(server.url);
          const begin = async (who: Api) => {
            const started = await ok(who.post("/api/v1/sign-in", {}), "sign-in start");
            expectShape("sign-in start", shapes.signInStart, started);
            return started as shapes.SignInStart;
          };
          const idle = browser();
          const first = await begin(idle);
          const second = await begin(browser());
          // The first is left alone: its wait ends after `sign_in_wait_ms` (3 s in the walks) with 202 (while the second is approved and answered 200).
          const waiting = idle.post("/api/v1/sign-in/wait", { secret: first.secret });
          const seen = await ok(phone("/api/v1/sign-in/look", { code: second.code }), "sign-in look");
          if ((seen as { choices: number[] }).choices.length !== 3) throw new Error(`look offers ${JSON.stringify(seen)}, not three choices`);
          const approved = await phone("/api/v1/sign-in/approve", { code: second.code, answer: "yes", number: second.number });
          if (approved.status !== 204) throw new Error(`approve answered ${approved.status}: ${JSON.stringify(approved.body)}`);
          const done = await ok(client(server.url).post("/api/v1/sign-in/wait", { secret: second.secret }), "sign-in wait (approved)");
          expectShape("sign-in wait (approved)", shapes.signInWaited, done);
          if ((done as { account?: unknown }).account === undefined) throw new Error("an approved wait has no account");
          const held = await waiting;
          if (held.status !== 202) throw new Error(`a wait nobody answered ended with ${held.status}: ${JSON.stringify(held.body)}`);
          expectShape("sign-in wait (waiting)", shapes.signInWaited, held.body);
        }),
      );
      await report.check("the accounts fit their shape", () =>
        stoppedFrom(server, async () => {
          expectShape("accounts", shapes.managedAccounts, await ok(api.get("/api/v1/accounts"), "accounts"));
        }),
      );
      await report.check("the backup state of an administrator fits its shape", () =>
        stoppedFrom(server, async () => {
          expectShape("backup", shapes.backup, await ok(api.get("/api/backup"), "backup"));
          expectShape("backups", shapes.backups, await ok(api.get("/api/backup/backups"), "backups"));
          expectShape("backup look", shapes.backupLook, await ok(api.get("/api/backup/look"), "backup look"));
        }),
      );
      await stoppedFrom(server, () => consoleChecks(report, api, dir, password));
    } finally {
      await server.stop();
    }
  }

  // 2b. accounts, listening where config.toml says: the setting can be changed from the page
  {
    await savePort(data, bin);
    const server = await start(data, bin, [], null);
    try {
      await report.check("the server's state of a saved setting, and moving it to another port, fit their shapes", () =>
        stoppedFrom(server, async () => {
          const api = client(server.url);
          await ok(api.post("/api/v1/session", { login: "anna", password }), "login");
          expectShape("server state (saved)", shapes.serverState, await ok(api.get("/api/admin/server"), "server"));
          const listen = `127.0.0.1:${await freePort()}`;
          const answer = await ok(api.post("/api/admin/listen", { listen, origins: [], trust_proxy: [], password }), "listen");
          expectShape("moved", shapes.moved, answer);
          if ((answer as shapes.Moved).listen !== listen) throw new Error(`the server says it listens on ${(answer as shapes.Moved).listen}, not ${listen}`);
          // The change waits to be kept from the new address, where the session cookie has another name.
          const there = client(`http://${listen}`);
          await ok(there.post("/api/v1/session", { login: "anna", password }), "login at the new address");
          const waiting = (await ok(there.get("/api/admin/server"), "server")) as shapes.ServerState;
          expectShape("server state (a change waits)", shapes.serverState, waiting);
          if (waiting.pending?.here !== true) throw new Error(`the new address cannot keep the change: ${JSON.stringify(waiting.pending)}`);
          const kept = await there.post("/api/admin/listen/confirm", {});
          if (kept.status !== 204) throw new Error(`keeping the change answered ${kept.status}: ${JSON.stringify(kept.body)}`);
          expectShape("server state (kept)", shapes.serverState, await ok(there.get("/api/admin/server"), "server"));
        }),
      );
    } finally {
      await server.stop();
    }
  }

  // 3. accounts, and an address that a phone can reach
  {
    const server = await start(data, bin, ["--origin", "https://photos.example"]);
    try {
      await report.check("a code for a phone, and the device it adds, fit their shapes", () =>
        stoppedFrom(server, async () => {
          const api = client(server.url);
          await ok(api.post("/api/v1/session", { login: "anna", password }), "login");
          const made = await ok(api.post("/api/v1/devices/code", {}), "a code");
          expectShape("device code", shapes.deviceCode, made);
          await ok(client(server.url).post("/api/v1/devices", { code: (made as shapes.DeviceCode).code, name: "Phone with a code" }), "a login with the code");
          const listed = (await ok(api.get("/api/v1/devices"), "devices")) as shapes.Devices;
          expectShape("devices (added by a code)", shapes.devices, listed);
          if (listed.devices.find((one) => one.name === "Phone with a code")?.by !== "code") throw new Error(`the phone's entry does not say that a code added it: ${JSON.stringify(listed)}`);
        }),
      );
    } finally {
      await server.stop();
    }
  }

  // 4. accounts, and --no-login
  {
    const server = await start(data, bin, ["--no-login"]);
    try {
      await report.check("the session of --no-login fits its shape, and the interface still says versions: [1]", () =>
        stoppedFrom(server, async () => {
          const api = client(server.url);
          const session = (await ok(api.get("/api/v1/session"), "session")) as { no_login: boolean };
          expectShape("session (no login)", shapes.session, session);
          if (!session.no_login) throw new Error("--no-login is not said");
          expectShape("libraries (no login)", shapes.libraries, await ok(api.get("/api/v1/libraries"), "libraries"));
          const interfaceAnswer = (await ok(api.get("/api/v1"), "interface")) as { versions?: unknown };
          if (JSON.stringify(interfaceAnswer.versions) !== JSON.stringify([1])) {
            throw new Error(`GET /api/v1 says versions: ${JSON.stringify(interfaceAnswer.versions)}`);
          }
        }),
      );
    } finally {
      await server.stop();
    }
  }

  await similarChecks(report, dir, bin, password);

  await report.check("every optional field was seen present and absent, or is listed as never seen here", () => {
    const lost: string[] = [];
    for (const [path, count] of [...met].sort()) {
      if (path in NEVER_SEEN_HERE) continue;
      if (count.present === 0) lost.push(`${path} was never present`);
      else if (count.absent === 0) lost.push(`${path} was never absent`);
    }
    for (const path of Object.keys(NEVER_SEEN_HERE)) {
      const count = met.get(path);
      if (count !== undefined && count.present > 0 && count.absent > 0) lost.push(`${path} is listed as never seen, but both happened`);
    }
    if (lost.length > 0) throw new Error(lost.join("; "));
  });
}
