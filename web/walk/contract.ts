// The page's types held to the real server's answers: every shape of shapes.ts against a real answer.
import * as shapes from "../src/api/shapes.ts";
import { mismatch, type Shape } from "../src/api/shapes.ts";
import { opId } from "../src/api/opId.ts";
import type { Report } from "./report.ts";
import { makeData, start, type Running } from "./server.ts";

/** Optional fields no answer here has, or always has, and why. Key: `<shape>.<path>`; a list's items add no `[]`. */
export const NEVER_SEEN_HERE: Record<string, string> = {
  "asset.trashed_at": "nothing is trashed in the samples, and the contract trashes nothing",
  "trashPage.next": "nothing is trashed in the samples, so the one page is the last",
  "asset.title": "no sample has a title",
  "asset.description": "the Takeout sidecars of the samples have an empty description, which is not stored",
  "asset.name": "every sample is imported from a file, which gives it a name",
  "asset.files.name": "every sample file was imported with a name",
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
  "albums.albums.changed": "every album in the samples is changed by a signed-in account; only a server without accounts leaves it out",
  "albums.albums.cover.name": "every sample is imported from a file, which gives it a name",
  "timelinePage.items.name": "every sample is imported from a file, which gives it a name",
};

// ---- which optional fields were met, present and absent ---------------------

type Seen = { present: number; absent: number };
const met = new Map<string, Seen>();

function walk(name: string, shape: Shape, value: unknown, at: string): void {
  if (typeof shape === "string") return;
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

async function stoppedFrom(server: Running, fn: () => Promise<void>): Promise<void> {
  try {
    await fn();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`${message}\n--- server stderr ---\n${server.stderr()}`);
  }
}

/** The whole contract: without accounts, with accounts, and with `--no-login`. */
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
            api.post("/api/accounts", { login: "ben", name: "Ben", role: "member", password }),
            "add account",
          );
          expectShape("one account", shapes.oneAccount, added);
          const id = (added as { account: { account_id: string } }).account.account_id;
          const granted = await ok(
            api.post(`/api/accounts/${id}`, { grants: [{ library: "family", level: "reader" }] }),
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
      await report.check("the accounts fit their shape", () =>
        stoppedFrom(server, async () => {
          expectShape("accounts", shapes.managedAccounts, await ok(api.get("/api/accounts"), "accounts"));
        }),
      );
      await report.check("the backup state of an administrator fits its shape", () =>
        stoppedFrom(server, async () => {
          expectShape("backup", shapes.backup, await ok(api.get("/api/backup"), "backup"));
        }),
      );
    } finally {
      await server.stop();
    }
  }

  // 3. accounts, and --no-login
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
