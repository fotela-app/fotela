// Every scenario of the page's specs, walked in a real browser on the production build served by the real binary.
import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync } from "node:fs";
import { join } from "node:path";
import type { Item } from "../src/api/shapes.ts";
import { admin as adminWords } from "../src/i18n/en/admin.ts";
import { login as loginWords } from "../src/i18n/en/login.ts";
import { shell as shellWords } from "../src/i18n/en/shell.ts";
import type { BrowserContextOptions, Request } from "playwright-core";
import { type Allowed, type Opened, open, newPage, type RecordingPage } from "./browser.ts";
import type { Report } from "./report.ts";
import { makeData, type Running, savePort, start } from "./server.ts";
import { family } from "./scenarios/family.ts";
import { people } from "./scenarios/people.ts";
import { placeNames } from "./scenarios/places.ts";
import { collect, collectShare } from "./scenarios/collect.ts";
import { sharing } from "./scenarios/sharing.ts";
import { join as joinWalk } from "./scenarios/join.ts";
import { signIn } from "./scenarios/signIn.ts";
import { backup } from "./scenarios/backup.ts";
import { app } from "./scenarios/app.ts";
import { adminConsole } from "./scenarios/console.ts";
import { addPhone } from "./scenarios/addPhone.ts";
import { devices } from "./scenarios/devices.ts";
import { duplicates } from "./scenarios/duplicates.ts";
import { faces } from "./scenarios/faces.ts";
import { firstPhotos } from "./scenarios/firstPhotos.ts";
import { language } from "./scenarios/language.ts";
import { layout } from "./scenarios/layout.ts";
import { login } from "./scenarios/login.ts";
import { organise } from "./scenarios/organise.ts";
import { outside } from "./scenarios/outside.ts";
import { timeline } from "./scenarios/timeline.ts";
import { trash } from "./scenarios/trash.ts";
import { upload } from "./scenarios/upload.ts";
import { viewer } from "./scenarios/viewer.ts";
import { zones } from "./scenarios/zones.ts";

/** What a scenario group is given. */
export type Ctx = { dir: string; options: { bin: string; only?: string[]; except?: string[]; headed: boolean; channel?: string } };

export type Walk = { name: string; run(report: Report, dir: string, options: Ctx["options"]): Promise<void> };

// ---- words of the page ------------------------------------------------------

type Message = string | { readonly other: string; readonly one?: string };

const numbers = new Intl.NumberFormat("en-GB");
const plurals = new Intl.PluralRules("en-GB");

/** A string of the page's English catalogue with its placeholders filled in, as the page writes it. */
export function say(message: Message, values: Record<string, string | number> = {}): string {
  let text: string;
  if (typeof message === "string") text = message;
  else {
    const count = values["count"];
    const form = typeof count === "number" ? plurals.select(count) : "other";
    text = (form === "one" ? message.one : undefined) ?? message.other;
  }
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => {
    const value = values[name];
    if (value === undefined) return whole;
    return typeof value === "number" ? numbers.format(value) : value;
  });
}

// ---- waiting ----------------------------------------------------------------

/** Calls `test` every `every` ms until it gives something other than `undefined`/`false`, for at most `ms`. */
export async function until<T>(what: string, test: () => Promise<T | undefined | false> | T | undefined | false, ms = 15000, every = 50): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    const found = await test();
    if (found !== undefined && found !== false) return found;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await new Promise((resolve) => setTimeout(resolve, every));
  }
}

// ---- the server's interface, as another program would use it ----------------

export type Answer = { status: number; body: unknown; headers: Headers };

/** One program talking to the server: it keeps the session cookie the server gives it. */
export function client(origin: string, cookie = "") {
  let jar = cookie;
  async function call(method: string, path: string, body?: unknown, extra: Record<string, string | null> = {}): Promise<Answer> {
    const headers: Record<string, string> = { accept: "application/json", Origin: origin, "X-Fotela-Request": "1" };
    for (const [name, value] of Object.entries(extra)) {
      if (value === null) delete headers[name];
      else headers[name] = value;
    }
    if (body !== undefined) headers["content-type"] = "application/json";
    if (jar !== "") headers.cookie = jar;
    const response = await fetch(origin + path, {
      method,
      headers,
      body: body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body),
    });
    const set = response.headers.getSetCookie()[0];
    if (set !== undefined) jar = set.split(";")[0] ?? "";
    const text = await response.text();
    let parsed: unknown = null;
    if (text !== "") {
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = text;
      }
    }
    return { status: response.status, body: parsed, headers: response.headers };
  }
  return {
    get: (path: string) => call("GET", path),
    post: (path: string, body: unknown) => call("POST", path, body),
    del: (path: string) => call("DELETE", path, {}),
    /** A request with a device's token and no session. */
    withToken: (method: string, path: string, token: string) => {
      const saved = jar;
      jar = "";
      return call(method, path, undefined, { authorization: `Bearer ${token}`, Origin: null, "X-Fotela-Request": null }).finally(() => {
        jar = saved;
      });
    },
    cookie: () => jar,
  };
}

export type Client = ReturnType<typeof client>;

/** Throws unless the answer is a success; gives its body. */
export function succeeded(answer: Answer, what: string): unknown {
  if (answer.status < 200 || answer.status > 299) throw new Error(`${what}: status ${answer.status}: ${JSON.stringify(answer.body)}`);
  return answer.body;
}

/** Every item of one timeline of a library, in the server's order. */
export async function timelineOf(api: Client, slug: string, undated: boolean): Promise<Item[]> {
  const items: Item[] = [];
  let after = "";
  for (let page = 0; page < 100; page++) {
    const body = succeeded(await api.get(`/api/v1/libraries/${slug}/timeline?undated=${undated ? 1 : 0}&limit=240${after}`), "timeline") as {
      items: Item[];
      more: boolean;
      next?: string;
    };
    items.push(...body.items);
    if (!body.more || body.next === undefined) return items;
    after = `&after=${encodeURIComponent(body.next)}`;
  }
  throw new Error("a timeline of more than 100 pages");
}

/** The item with this file name, on either timeline of the library. */
export async function itemNamed(api: Client, slug: string, name: string): Promise<{ item: Item; undated: boolean }> {
  for (const undated of [false, true]) {
    const found = (await timelineOf(api, slug, undated)).find((one) => one.name === name);
    if (found !== undefined) return { item: found, undated };
  }
  throw new Error(`no sample is named ${name}`);
}

/** The address of an item in the page. */
export const addressOf = (slug: string, found: { item: Item; undated: boolean }): string =>
  `/${found.undated ? "no-date" : "photos"}/${slug}/${found.item.id}`;

/** The thumbnails of this one asset answer 404, by design. */
export function noThumbnail(id: string): Allowed {
  return { path: new RegExp(`^/t/${id}/(256|1440)$`), status: 404 };
}

/** A new ULID, as the interface wants an operation's id: made the way the page makes one. */
export { opId as ulid } from "../src/api/opId.ts";

// ---- servers and data -------------------------------------------------------

const masters = new Map<string, string>();

/** A new data directory with both libraries filled in: a copy of one made once for the whole run. */
export function freshData(ctx: Ctx): string {
  let master = masters.get(ctx.dir);
  if (master === undefined) {
    master = makeData(ctx.dir, ctx.options.bin);
    masters.set(ctx.dir, master);
  }
  const copy = mkdtempSync(join(ctx.dir, "copy-"));
  cpSync(master, copy, { recursive: true });
  return copy;
}

// A sign-in wait is held 3 s, not 25 s, so a walk that waits for a "still waiting" answer is quick.
const TUNING = "durable=0,password_memory_kib=64,password_passes=1,sign_in_wait_ms=3000";

/** Runs the binary on a data directory, once; throws when it fails. */
export function fotela(ctx: Ctx, data: string, args: string[]): string {
  const done = spawnSync(ctx.options.bin, args, {
    env: { ...process.env, FOTELA_DATA: data, FOTELA_DEBUG_TUNING: TUNING },
    encoding: "utf8",
  });
  if (done.error) throw done.error;
  if (done.status !== 0) throw new Error(`fotela ${args.join(" ")} exited ${done.status}\n${done.stdout}${done.stderr}`);
  return done.stdout;
}

/** Throws when what `/` answers is the stand-in for a page that was not built into the binary. */
export async function expectBuiltPage(origin: string): Promise<void> {
  const text = await (await fetch(`${origin}/`)).text();
  if (/<meta name="fotela-page" content="not built"/.test(text)) {
    throw new Error("the binary has the stand-in page: run npm run build in web, then cargo build, and walk again");
  }
  if (!/<meta name="fotela-page" content="built"/.test(text)) throw new Error("`/` is not the page of the build (no meta fotela-page)");
}

/**
 * The arguments of a server whose page nobody in particular looks at. With login on and no account, the page is the
 * first-run wizard and nothing else; with login off it shows the libraries to anyone at this computer, as it showed
 * them on a server with no account before the wizard.
 */
export const LOGIN_OFF = ["--no-login"];

/** Starts the server on a data directory, after seeing that it carries the real page; `port` null: where `config.toml` says. */
export async function serve(ctx: Ctx, data: string, args: string[] = [], port: number | null = 0, tuning?: string): Promise<Running> {
  const server = await start(data, ctx.options.bin, args, port, tuning);
  try {
    await expectBuiltPage(server.url);
  } catch (error) {
    await server.stop();
    throw error;
  }
  return server;
}

/**
 * Starts the server on a port saved in the data directory, as `install.sh` sets it up: no listening flag, so an
 * administrator may change where it listens from the page.
 */
export async function serveSaved(ctx: Ctx, data: string, args: string[] = []): Promise<Running> {
  await savePort(data, ctx.options.bin);
  return serve(ctx, data, args, null);
}

/** A browser for one group of scenarios. */
export function browse(ctx: Ctx): Promise<Opened> {
  return open({ headed: ctx.options.headed, ...(ctx.options.channel === undefined ? {} : { channel: ctx.options.channel }) });
}

const DESKTOP = { viewport: { width: 1280, height: 800 } } as const;

// The page's GET requests that have not ended: Playwright's own "network idle" waits for half a second of nothing every time.
const pending = new WeakMap<object, Set<Request>>();

/** A page in a context of its own, at desktop width. */
export async function pageOf(browser: Opened, origin: string, name: string, options: BrowserContextOptions = {}): Promise<RecordingPage> {
  const page = await newPage(await browser.context(origin, { ...DESKTOP, ...options }), name);
  const open = new Set<Request>();
  pending.set(page, open);
  page.on("request", (request) => {
    if (request.method() === "GET") open.add(request);
  });
  page.on("requestfinished", (request) => open.delete(request));
  page.on("requestfailed", (request) => open.delete(request));
  return page;
}

/** Gives the page's browser the session of a client that is logged in, as if the person had logged in before. */
export async function withSessionOf(page: RecordingPage, origin: string, api: Client): Promise<void> {
  const [pair] = api.cookie().split(";");
  const cut = (pair ?? "").indexOf("=");
  if (cut < 1) throw new Error("the client has no session cookie");
  await page.context().addCookies([{ name: (pair ?? "").slice(0, cut), value: (pair ?? "").slice(cut + 1), url: origin }]);
}

/** Waits until the page has what it asked for, and asks for nothing more for a moment. */
export async function quiet(page: RecordingPage): Promise<void> {
  const open = pending.get(page);
  if (open === undefined) throw new Error("this page was not made by pageOf");
  let calm = 0;
  await until("the page to have loaded what it asked for", () => {
    calm = open.size === 0 ? calm + 1 : 0;
    return calm >= 5 ? true : undefined;
  });
}

let designed: Allowed[] | undefined;

/** The thumbnails that answer 404 by design (`broken.jpg`, `h263.3gp`), by their asset ids: the same in every copy of the data. */
export async function byDesign(ctx: Ctx): Promise<Allowed[]> {
  if (designed === undefined) {
    const server = await serve(ctx, freshData(ctx));
    try {
      const api = client(server.url);
      const found: Allowed[] = [];
      for (const name of ["broken.jpg", "h263.3gp"]) found.push(noThumbnail((await itemNamed(api, "family", name)).item.id));
      designed = found;
    } finally {
      await server.stop();
    }
  }
  return designed;
}

/** The password every account of the walk has. */
export const PASSWORD = "correct horse battery";

/** The login form is filled in and sent. */
export async function logIn(page: RecordingPage, login: string, password: string): Promise<void> {
  await page.getByLabel(loginWords.login, { exact: true }).fill(login);
  await page.getByLabel(loginWords.password, { exact: true }).fill(password);
  await page.getByRole("button", { name: loginWords.logIn }).click();
}

/** Waits for the row of the sidebar that names this person (in the document though hidden, in a window with no room for it): the frame is shown, for them. */
export async function waitForAccount(page: RecordingPage, name: string): Promise<void> {
  await page.locator(`[data-sidebar] a[aria-label="${say(shellWords.accountOf, { name })}"]`).waitFor({ state: "attached" });
}

/** From the photos to administration by the foot of their sidebar, and there to one of its pages. */
export async function toAdministration(page: RecordingPage, section: string): Promise<void> {
  // The row says after its name how the server stands.
  await page.getByRole("link", { name: new RegExp(`^${adminWords.title}`) }).click();
  await page.getByRole("navigation", { name: adminWords.title, exact: true }).getByRole("link", { name: section, exact: true }).click();
}

/** What the page does when it gets the focus back: it reads again what it shows. */
export async function focusPage(page: RecordingPage): Promise<void> {
  await page.evaluate(() => {
    window.dispatchEvent(new Event("focus"));
    document.dispatchEvent(new Event("visibilitychange"));
  });
}

/** Sets up the first administrator through the interface and gives a client that is logged in as them. */
export async function setUpAdministrator(origin: string, login = "anna", name = "Anna"): Promise<Client> {
  const api = client(origin);
  succeeded(await api.post("/api/setup", { login, name, password: PASSWORD }), "setup");
  return api;
}

/** Adds a member who may read the given libraries; gives their account id. */
export async function addMember(api: Client, login: string, name: string, libraries: string[]): Promise<string> {
  const added = succeeded(await api.post("/api/v1/accounts", { login, name, role: "member", password: PASSWORD }), `add ${login}`) as {
    account: { account_id: string };
  };
  const id = added.account.account_id;
  if (libraries.length > 0) {
    succeeded(await api.post(`/api/v1/accounts/${id}`, { grants: libraries.map((library) => ({ library, level: "reader" })) }), `grant ${login}`);
  }
  return id;
}

/** The scenarios of a group, run one after another; the group fails when one did. */
export async function scenarios(report: Report, steps: [string, () => Promise<void>][]): Promise<void> {
  const failed: string[] = [];
  for (const [name, step] of steps) if (!(await report.check(name, step))) failed.push(name);
  if (failed.length > 0) throw new Error(`${failed.length} scenario(s) failed: ${failed.join("; ")}`);
}

const groups: [string, (report: Report, ctx: Ctx) => Promise<void>][] = [
  ["viewer", viewer],
  ["trash", trash],
  ["backup", backup],
  ["login", login],
  ["first-photos", firstPhotos],
  ["family", family],
  ["sharing", sharing],
  ["people", people],
  ["collect", collect],
  ["collect-share", collectShare],
  ["join", joinWalk],
  ["sign-in", signIn],
  ["outside", outside],
  ["zones", zones],
  ["devices", devices],
  ["add-a-phone", addPhone],
  ["app", app],
  ["language", language],
  ["layout", layout],
  ["timeline", timeline],
  ["organise", organise],
  ["upload", upload],
  ["faces", faces],
  ["duplicates", duplicates],
  ["places", placeNames],
  ["console", adminConsole],
];

export const walks: Walk[] = groups.map(([name, run]) => ({
  name,
  run: (report, dir, options) => run(report, { dir, options }),
}));
