// The page in the made-up language (`vite build --mode pseudo`): every string must come from the catalogue, and dates are the language's.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, realpathSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import type { Route } from "playwright-core";
import { family as familyWords } from "../../src/i18n/en/family.ts";
import { common } from "../../src/i18n/en/common.ts";
import { libraries as librariesWords } from "../../src/i18n/en/libraries.ts";
import { login as loginWords } from "../../src/i18n/en/login.ts";
import { maintenance as maintenanceWords } from "../../src/i18n/en/maintenance.ts";
import { moving as movingWords } from "../../src/i18n/en/moving.ts";
import { organise as organiseWords } from "../../src/i18n/en/organise.ts";
import { search as searchWords } from "../../src/i18n/en/search.ts";
import { server as serverWords } from "../../src/i18n/en/server.ts";
import { timeline as timelineWords } from "../../src/i18n/en/timeline.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import { watched as watchedWords } from "../../src/i18n/en/watched.ts";
import { zones as zonesWords } from "../../src/i18n/en/zones.ts";
import type { Opened, RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { repoRoot, madeUpTakeout } from "../server.ts";
import { jobEnded } from "./console.ts";
import {
  addMember,
  addressOf,
  browse,
  type Client,
  client,
  type Ctx,
  focusPage,
  freshData,
  fotela,
  itemNamed,
  LOGIN_OFF,
  PASSWORD,
  pageOf,
  quiet,
  scenarios,
  serve,
  serveSaved,
  setUpAdministrator,
  succeeded,
  ulid,
  until,
  withSessionOf,
} from "../walks.ts";

// ---- the made-up build, and the browser's route to it -------------------------

let built: string | undefined;

/**
 * The folder of the made-up build: `FOTELA_PSEUDO_DIR` when that names one (a copy that was changed to see that the walk notices),
 * else `npx vite build --mode pseudo` in `web/`, which writes only `web/dist/pseudo`.
 */
export function pseudoFolder(): string {
  if (built !== undefined) return built;
  const given = process.env["FOTELA_PSEUDO_DIR"];
  if (given !== undefined && given !== "") {
    if (!existsSync(join(given, "index.html"))) throw new Error(`FOTELA_PSEUDO_DIR=${given} has no index.html`);
    built = resolve(given);
    return built;
  }
  const web = join(repoRoot, "web");
  // The page links to a file that is made, not committed; the walk may run where nothing else has made it.
  const notices = spawnSync(process.execPath, ["scripts/notices.mjs"], { cwd: web, encoding: "utf8" });
  if (notices.error) throw notices.error;
  if (notices.status !== 0) throw new Error(`scripts/notices.mjs exited ${notices.status}\n${notices.stdout}${notices.stderr}`);
  const done = spawnSync("npx", ["vite", "build", "--mode", "pseudo"], { cwd: web, encoding: "utf8" });
  if (done.error) throw done.error;
  if (done.status !== 0) throw new Error(`vite build --mode pseudo exited ${done.status}\n${done.stdout}${done.stderr}`);
  built = join(web, "dist", "pseudo");
  return built;
}

const TYPES: Record<string, string> = {
  ".js": "text/javascript",
  ".css": "text/css",
  ".txt": "text/plain; charset=utf-8",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
  ".html": "text/html; charset=utf-8",
};

// The headers of the real server's answer for the document, less what describes a body that is not the one sent.
const OWN_TO_BODY = new Set(["content-length", "content-encoding", "transfer-encoding", "connection", "keep-alive", "content-type"]);

async function documentHeaders(origin: string): Promise<Record<string, string>> {
  const answer = await fetch(`${origin}/`);
  const headers: Record<string, string> = {};
  for (const [name, value] of answer.headers) if (!OWN_TO_BODY.has(name)) headers[name] = value;
  if (headers["content-security-policy"] === undefined) throw new Error("the server's answer for the page carries no content security policy");
  await answer.arrayBuffer();
  return headers;
}

/**
 * Puts the made-up build in front of the real server: the document and `/assets/*` come from the folder (with the real
 * server's policy header), everything else goes to the server. With `alias` the page is at another host name, which is
 * all a request for the server then needs: it is sent on to `origin`. Without `pseudo`, the real page is used as it is.
 */
export async function routeTo(page: RecordingPage, origin: string, options: { pseudo: boolean; alias?: string }): Promise<void> {
  const headers = options.pseudo ? await documentHeaders(origin) : {};
  const folder = options.pseudo ? pseudoFolder() : "";
  const forward = async (route: Route, path: string) => {
    if (options.alias === undefined) return route.continue();
    try {
      return await route.fulfill({ response: await route.fetch({ url: `${origin}${path}` }) });
    } catch {
      return route.abort();
    }
  };
  await page.route("**/*", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const path = `${url.pathname}${url.search}`;
    if (options.pseudo && request.method() === "GET") {
      if (url.pathname.startsWith("/assets/")) {
        const file = join(folder, url.pathname);
        if (file.startsWith(`${folder}/`) && existsSync(file)) {
          return route.fulfill({ body: readFileSync(file), contentType: TYPES[extname(file)] ?? "application/octet-stream", headers: { "cache-control": "no-cache" } });
        }
      } else if (request.resourceType() === "document" && !/^\/(api|t|o)\//.test(url.pathname)) {
        return route.fulfill({ body: readFileSync(join(folder, "index.html")), contentType: TYPES[".html"] ?? "text/html", headers });
      }
    }
    return forward(route, path);
  });
}

/** What the page calls `text` in either language: its vowels may carry the made-up language's accents, and it may be inside `⟦…⟧`. */
export function named(text: string): RegExp {
  const body = text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/[aeiouAEIOU]/g, "[aeiouAEIOUáéíóúÁÉÍÓÚ]");
  return new RegExp(`^(?:⟦)?${body}(?:~+⟧)?$`);
}

// ---- every screen ------------------------------------------------------------

export type Visit = { screen: string; pseudo: boolean; page: RecordingPage };

export type Walked = { visits: number; expected: number; unopened: string[] };

type World = { origin: string; alias: string; emptyOrigin: string; address: Record<string, string> };

type Need = "no accounts" | "no session" | "session" | "no library";

type Screen = { name: string; needs: Need; alias?: true; open(page: RecordingPage, world: World): Promise<void>; undo?(page: RecordingPage): Promise<void> };

const TILE = "[data-asset]";
const DIALOG = "dialog[open]";

/** Where the page goes: the address, and the first thing that shows it is there. */
async function at(page: RecordingPage, world: World, path: string, ready: string): Promise<void> {
  await page.goto(`${world.origin}${path}`);
  await page.locator(ready).first().waitFor();
}

/** A viewer on a sample, with its information card open. `wait` is what shows that this kind of asset has been drawn. */
const viewing = (name: string, wait: (page: RecordingPage) => Promise<void>): Screen => ({
  name: `the viewer with its information card, ${name}`,
  needs: "session",
  async open(page, world) {
    await page.goto(`${world.origin}${world.address[name]}`);
    await page.locator(DIALOG).waitFor();
    await wait(page);
    // The information card's toggle is the toolbar's first pressed-or-not button; Favourite (web-organise) follows it.
    const toggle = page.locator(`${DIALOG} button[aria-pressed]`).first();
    if ((await toggle.getAttribute("aria-pressed")) !== "true") await toggle.click();
    await page.locator(`${DIALOG} aside dl`).first().waitFor();
  },
});

const blocked = new WeakMap<RecordingPage, (route: Route) => unknown>();

const screens: Screen[] = [
  // The first-run wizard: its first step wherever a server with no account is opened, and its others at their addresses.
  { name: "the first-run wizard, the administrator", needs: "no accounts", open: (page, world) => at(page, world, "/welcome", 'main input[name="login"]') },
  {
    name: "the first-run wizard, the library",
    needs: "no library",
    async open(page, world) {
      await page.goto(`${world.emptyOrigin}/welcome?step=library`);
      await page.locator('main input[name="folder"]').waitFor();
    },
  },
  { name: "the first-run wizard, the photos", needs: "session", open: (page, world) => at(page, world, "/welcome?step=photos&library=family", "main h2") },
  { name: "the first-run wizard, from a phone", needs: "session", open: (page, world) => at(page, world, "/welcome?step=photos&library=family&way=phone", "main svg[role=img]") },
  { name: "the first-run wizard, from a folder", needs: "session", open: (page, world) => at(page, world, "/welcome?step=photos&library=family&way=folder", 'main input[name="dir"]') },
  { name: "the first-run wizard, from another service", needs: "session", open: (page, world) => at(page, world, "/welcome?step=photos&library=family&way=takeout", "main select") },
  { name: "the first-run wizard, the end", needs: "session", open: (page, world) => at(page, world, "/welcome?step=done&library=family", "main dl") },
  {
    name: "the login form",
    needs: "no session",
    open: (page, world) => at(page, world, "/", 'input[type="password"]'),
  },
  {
    name: "the login form with the unencrypted warning",
    needs: "no session",
    alias: true,
    async open(page, world) {
      await page.goto(`${world.alias}/`);
      await page.locator('input[type="password"]').waitFor();
      // The warning is the point of this screen: if it is not there, the screen was not reached.
      await page.getByText(named(loginWords.clear)).waitFor({ timeout: 3000 });
    },
  },
  { name: "the timeline", needs: "session", open: (page, world) => at(page, world, "/photos/family", TILE) },
  {
    // The toolbar above the photos holds the count, Clear and the actions.
    name: "the timeline, two photos selected",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/photos/family", TILE);
      // x on a tile is the selection's key.
      for (const index of [0, 1]) {
        await page.locator(TILE).nth(index).focus();
        await page.keyboard.press("x");
      }
      await page.getByRole("button", { name: named(organiseWords.clear) }).waitFor();
    },
    undo: (page) => page.keyboard.press("Escape"),
  },
  { name: "photos with no date", needs: "session", open: (page, world) => at(page, world, "/no-date/family", TILE) },
  {
    // The panel under the search field: what was found, or why search cannot be used (the walk's server has no model).
    name: "the timeline, the search panel open",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/photos/family", TILE);
      await page.keyboard.press("/");
      await page.locator("search input").fill("a dog on a beach");
      await page.keyboard.press("Enter");
      await page.locator("[data-search-panel] details + *").first().waitFor();
    },
    undo: (page) => page.keyboard.press("Escape"),
  },
  { name: "the trash, with two photos in it", needs: "session", open: (page, world) => at(page, world, "/trash/family", TILE) },
  {
    name: "the trash, a photo's dialog",
    needs: "session",
    open: (page, world) => at(page, world, `/trash/family/${world.address["trashed"]}`, DIALOG),
  },
  viewing("wide.jpg", (page) => page.locator(`${DIALOG} [data-stage] img`).waitFor()),
  viewing("turned.jpg", (page) => page.locator(`${DIALOG} [data-stage] img`).waitFor()),
  viewing("vp9.webm", (page) => page.locator(`${DIALOG} video`).waitFor()),
  viewing("h263.3gp", (page) => page.locator(DIALOG).getByText(named(viewerWords.cannotPlay)).waitFor()),
  viewing("IMG_1.JPG", (page) => page.locator(DIALOG).getByRole("button", { name: named(viewerWords.playLive) }).waitFor()),
  viewing("broken.jpg", (page) => page.locator(DIALOG).getByText(named(viewerWords.cannotShow)).waitFor()),
  { name: "More", needs: "session", open: (page, world) => at(page, world, "/more", "main h1") },
  { name: "administration: the overview", needs: "session", open: (page, world) => at(page, world, "/admin", "main dl") },
  {
    name: "administration: backup",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/backup", "main h1");
      await quiet(page);
    },
  },
  {
    name: "administration: imports, a watched folder's dialog",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/imports", "main h1");
      await page.getByRole("button", { name: named(watchedWords.edit) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  {
    name: "administration: an external library, the dialog of a scan",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/libraries/holiday", "main h1");
      await page.getByRole("button", { name: named(librariesWords.scanOptions) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  { name: "account settings", needs: "session", open: (page, world) => at(page, world, "/settings/account", "main h1") },
  {
    name: "account settings, with one phone",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/settings/account", "main h1");
      await page.getByText("Phone A", { exact: true }).waitFor();
    },
  },
  {
    name: "time zones, with a preview",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/settings/time-zones?library=family", "main input[list]");
      await page.locator("main input[list]").fill("America/New_York");
      await page.getByRole("button", { name: named(zonesWords.preview) }).click();
      const apply = page.getByRole("button", { name: named(zonesWords.apply) });
      await until("Apply to be pressable after the preview", async () => ((await apply.isEnabled()) ? true : undefined));
    },
  },
  {
    name: "family & friends",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/family", "main h1");
      await page.getByRole("main").getByRole("link", { name: "Ben", exact: true }).waitFor();
    },
  },
  {
    name: "family & friends, the invitation dialog",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/family", "main h1");
      await page.getByRole("button", { name: named(familyWords.invite) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  {
    name: "family & friends, one person",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/family", "main h1");
      await page.getByRole("main").getByRole("link", { name: "Ben", exact: true }).click();
      await page.locator("main section").first().waitFor();
    },
  },
  { name: "administration: system", needs: "session", open: (page, world) => at(page, world, "/admin/system", "main progress") },
  {
    name: "administration: address",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/address", "main h1");
      await page.getByRole("button", { name: named(serverWords.change) }).waitFor();
    },
  },
  {
    name: "administration: address, the listening dialog",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/address", "main h1");
      await page.getByRole("button", { name: named(serverWords.change) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  {
    name: "administration: an external library, scanned",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/libraries/holiday", "main h1");
      await page.getByRole("heading", { name: named(librariesWords.lastScan) }).waitFor();
    },
  },
  {
    name: "administration: libraries, the dialog of a new one",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/libraries", "main h1");
      await page.getByRole("button", { name: named(librariesWords.create) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  {
    name: "administration: imports, with a watched folder",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/imports", "main h1");
      await page.getByRole("button", { name: named(watchedWords.edit) }).waitFor();
    },
  },
  {
    name: "administration: imports, the add dialog",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/imports", "main h1");
      await page.getByRole("button", { name: named(watchedWords.add) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  {
    name: "administration: an import, what was found",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/imports/last", "main h1");
      await page.getByRole("button", { name: named(movingWords.import) }).waitFor();
    },
  },
  {
    name: "administration: imports, the dialog of an export",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/imports", "main h1");
      await page.getByRole("button", { name: named(movingWords.choose) }).click();
      await page.locator(DIALOG).waitFor();
    },
  },
  {
    name: "administration: search",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/search", "main h1");
      await page.getByRole("heading", { name: named(searchWords.models) }).waitFor();
    },
  },
  {
    name: "administration: checks and trash, after a check",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/admin/maintenance", "main h1");
      await page.getByRole("heading", { name: named(maintenanceWords.lastVerify) }).waitFor();
    },
  },
  {
    name: "an address with nothing",
    needs: "session",
    async open(page, world) {
      await page.goto(`${world.origin}/photos/nowhere`);
      await page.getByText(named(common.notFound)).waitFor();
    },
  },
  {
    name: "the unreachable bar",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/photos/family", TILE);
      await quiet(page);
      const refuse = (route: Route) => route.abort();
      blocked.set(page, refuse);
      await page.route("**/api/**", refuse);
      await focusPage(page);
      await page.locator("output:has(button)").waitFor();
    },
    async undo(page) {
      const refuse = blocked.get(page);
      if (refuse !== undefined) await page.unroute("**/api/**", refuse);
    },
  },
  {
    name: "a library with nothing in it",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/photos/trips", "main h1");
      await page.getByRole("heading", { name: named(timelineWords.noPhotosTitle) }).waitFor();
    },
  },
  {
    name: "an upload that has ended",
    needs: "session",
    async open(page, world) {
      await at(page, world, "/photos/trips", "main h1");
      // A file that is no photo is not sent: the panel names it, and the library stays as it is.
      await page.getByTestId("upload-files").first().setInputFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("x") });
      await page.getByText("notes.txt", { exact: true }).waitFor();
    },
  },
  {
    name: "no library",
    needs: "no library",
    async open(page, world) {
      await page.goto(`${world.emptyOrigin}/`);
      // The way to the wizard: what this screen alone has.
      await page.locator('main a[href="/welcome"]').waitFor();
    },
  },
];

/** The screens `visitScreens` opens, for the count it reports. */
export const SCREEN_COUNT = screens.length;

/**
 * Opens every screen, once for each language in `languages` (true: the made-up one), as the people and servers that each
 * needs, and calls `each` on it, then `finish`. A screen that cannot be opened is listed, not thrown. One server walks
 * through its states (no accounts, accounts and nobody logged in, an administrator); a second has no library.
 */
export async function visitScreens(
  ctx: Ctx,
  browser: Opened,
  languages: boolean[],
  each: (visit: Visit) => Promise<void>,
  finish?: (visit: Visit) => Promise<void>,
): Promise<Walked> {
  const walked: Walked = { visits: 0, expected: screens.length * languages.length, unopened: [] };
  // A port saved as install.sh saves it, so that where the server listens can be changed on the page.
  const server = await serveSaved(ctx, freshData(ctx));
  const emptyData = mkdtempSync(join(ctx.dir, "empty-"));
  fotela(ctx, emptyData, ["init", emptyData]);
  // Login off and an account: an administrator without a session, who gets the page for no library rather than the
  // wizard's first step.
  const empty = await serve(ctx, emptyData, LOGIN_OFF);
  try {
    await setUpAdministrator(empty.url);
    const origin = server.url;
    const world: World = { origin, alias: `http://nas.test:${new URL(origin).port}`, emptyOrigin: empty.url, address: {} };
    const phase = async (needs: Need, session?: Client): Promise<void> => {
      for (const pseudo of languages) {
        const page = await pageOf(browser, needs === "no library" ? empty.url : origin, `${needs}, ${pseudo ? "made-up" : "English"}`, {
          viewport: { width: 1440, height: 900 },
        });
        if (session !== undefined) await withSessionOf(page, origin, session);
        await routeTo(page, needs === "no library" ? empty.url : origin, { pseudo });
        // The login form reached by a host name the server does not know: only the page's own requests go on to it.
        const aliased = await pageOf(browser, origin, `${needs}, aliased`, { viewport: { width: 1440, height: 900 } });
        await routeTo(aliased, origin, { pseudo, alias: world.alias });
        for (const screen of screens.filter((one) => one.needs === needs)) {
          const where = screen.alias === true ? aliased : page;
          const label = `${pseudo ? "made-up" : "English"}: ${screen.name}`;
          try {
            await screen.open(where, world);
            await quiet(where);
            const lang = await where.evaluate(() => document.documentElement.lang);
            if (pseudo ? lang !== "de-DE" : !lang.startsWith("en")) throw new Error(`the page says its language is "${lang}"`);
            const visit = { screen: screen.name, pseudo, page: where };
            await each(visit);
            if (finish !== undefined) {
              // `each` may have changed the window's size, and a dialog gives the focus back to what opened it, which a
              // layout of another size may have replaced: `finish` gets the screen as it is opened.
              await screen.undo?.(where).catch(() => {});
              await screen.open(where, world);
              await quiet(where);
              await finish(visit);
            }
            walked.visits += 1;
          } catch (error) {
            walked.unopened.push(`${label}: ${(error instanceof Error ? error.message : String(error)).split("\n")[0]}`);
          } finally {
            await screen.undo?.(where).catch(() => {});
          }
        }
        await page.context().close();
        await aliased.context().close();
      }
    };
    await phase("no accounts");
    const anna = await setUpAdministrator(origin);
    succeeded(await client(origin).post("/api/v1/devices", { login: "anna", password: PASSWORD, name: "Phone A" }), "a device");
    await addMember(anna, "ben", "Ben", ["family"]);
    for (const name of ["wide.jpg", "turned.jpg", "vp9.webm", "h263.3gp", "IMG_1.JPG", "broken.jpg"]) world.address[name] = addressOf("family", await itemNamed(anna, "family", name));
    await phase("no session");
    // Two photos for the trash screens (nothing else on a screen names them), the second a clip.
    const toTrash = [(await itemNamed(anna, "family", "tall.jpg")).item.id, (await itemNamed(anna, "family", "one-second.mp4")).item.id];
    succeeded(await anna.post("/api/v1/libraries/family/ops", { op_id: ulid(), op: "asset.trash", args: { assets: toTrash } }), "trash two photos");
    world.address["trashed"] = toTrash[0] ?? "";
    // The console's sections with something in them: an external library scanned, a watched folder, a verify.
    const external = mkdtempSync(join(ctx.dir, "holiday-"));
    for (const name of ["wide.jpg", "tall.jpg"]) copyFileSync(join(ctx.dir, "samples", "family", "big", name), join(external, name));
    succeeded(await anna.post("/api/admin/libraries", { slug: "holiday", name: "Holiday", external_root: external }), "an external library");
    succeeded(await anna.post("/api/admin/libraries/holiday/scan", { full: false }), "a scan");
    await jobEnded(anna, "scan");
    const drop = realpathSync(mkdtempSync(join(ctx.dir, "drop-")));
    succeeded(await anna.post("/api/admin/watch", { dir: drop, library: "family", delete_after_import: false }), "a watched folder");
    succeeded(await anna.post("/api/admin/migrate", { source: "takeout", folder: madeUpTakeout(ctx.dir), library: "family", apply: false }), "a look through an export");
    await until("the look through the export to end", async () => {
      const state = succeeded(await anna.get("/api/admin/migrate"), "migrate") as { last?: { report?: unknown } };
      return state.last?.report !== undefined ? true : undefined;
    });
    succeeded(await anna.post("/api/admin/verify", { full: false }), "a verify");
    await jobEnded(anna, "verify");
    await until("the watcher to list the folder", async () => {
      const state = succeeded(await anna.get("/api/watch"), "watch") as { folders: { dir: string }[] };
      return state.folders.some((one) => one.dir === drop) ? true : undefined;
    });
    await phase("session", anna);
    await phase("no library");
  } finally {
    await empty.stop();
    await server.stop();
  }
  return walked;
}

// ---- what is on a screen ------------------------------------------------------

type Found = { offenders: string[]; months: string[]; times: string[]; ranges: string[] };

/** In the page: the strings that are not the catalogue's, the month headings, the text of every <time>, and the dates named above the photos. */
function readLanguage(): Found {
  const LETTER = /\p{L}/u;
  // A message that holds another (a tile's "type, name") has runs inside runs: the innermost go first.
  const INNERMOST = /⟦[^⟦⟧]*⟧/g;
  const bad = (text: string) => {
    let left = text;
    for (let before = ""; before !== left; ) {
      before = left;
      left = left.replace(INNERMOST, "");
    }
    return LETTER.test(left);
  };
  // Data, not words: a name or a format the page marks, a time, a number.
  const data = (element: Element | null) => element !== null && element.closest('[translate="no"], time, [data-format]') !== null;
  const shown = (element: Element) => element.checkVisibility({ visibilityProperty: true });
  // The options of a closed list are not drawn, and are as much words (or data) as any.
  const counts = (element: Element) => element.tagName === "OPTION" || element.tagName === "OPTGROUP" || shown(element);
  const offenders: string[] = [];
  const say = (kind: string, element: Element, text: string) =>
    offenders.push(`${kind} “${text.trim().replace(/\s+/g, " ").slice(0, 60)}” in <${element.tagName.toLowerCase()}>`);
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const parent = node.parentElement;
    const text = node.textContent ?? "";
    if (parent === null || ["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE"].includes(parent.tagName) || !LETTER.test(text)) continue;
    if (counts(parent) && !data(parent) && bad(text)) say("text", parent, text);
  }
  for (const element of Array.from(document.body.querySelectorAll("*"))) {
    if (!counts(element)) continue;
    for (const attribute of ["aria-label", "title", "placeholder", "alt"]) {
      const value = element.getAttribute(attribute);
      if (value !== null && !data(element) && bad(value)) say(attribute, element, value);
    }
  }
  const text = (element: Element) => (element.textContent ?? "").trim();
  return {
    offenders,
    months: Array.from(document.querySelectorAll("h2 time")).map(text),
    times: Array.from(document.querySelectorAll("time")).map(text),
    ranges: Array.from(document.querySelectorAll("[data-range]")).map(text),
  };
}

// German names that no English month or weekday shares, and English ones that no German one does.
const GERMAN_ONLY = /\b(Januar|Februar|März|Mai|Juni|Juli|Oktober|Dezember|Okt|Dez)\b/;
const GERMAN = /\b(Januar|Februar|März|April|Mai|Juni|Juli|August|September|Oktober|November|Dezember|Jan|Feb|Mär|Apr|Aug|Sep|Sept|Okt|Nov|Dez)\b/;
const ENGLISH_ONLY = /\b(January|February|March|May|June|July|October|December|Mar|Jun|Jul|Oct|Dec|Mon|Tue|Wed|Thu|Fri|Sat|Sun|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)\b/;

export async function language(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    const english = new Map<string, Set<string>>();
    const dates: string[] = [];
    let walked: Walked = { visits: 0, expected: 0, unopened: [] };
    let months = 0;
    let germanOnly = 0;
    let ranges = 0;
    await scenarios(report, [
      [
        "Every screen is opened in the made-up language",
        async () => {
          walked = await visitScreens(ctx, browser, [true], async ({ screen, page }) => {
            const found = await page.evaluate(readLanguage);
            for (const offender of found.offenders) {
              const screensWith = english.get(offender) ?? new Set<string>();
              screensWith.add(screen);
              english.set(offender, screensWith);
            }
            if (screen === "the timeline") {
              months = found.months.length;
              for (const month of found.months) {
                if (GERMAN_ONLY.test(month)) germanOnly += 1;
                if (!GERMAN.test(month) || ENGLISH_ONLY.test(month)) dates.push(`${screen}: the month heading “${month}” is not a German month`);
              }
              // The dates of the photos in view, above them.
              ranges = found.ranges.filter((range) => range !== "").length;
              for (const range of found.ranges.filter((one) => one !== "")) {
                if (!GERMAN.test(range) || ENGLISH_ONLY.test(range)) dates.push(`${screen}: the dates in view “${range}” are not written as German writes them`);
              }
            }
            for (const time of found.times) if (ENGLISH_ONLY.test(time)) dates.push(`${screen}: “${time}” has an English month or weekday`);
          });
          report.note(`language: ${walked.visits} of ${walked.expected} screen visits made (${SCREEN_COUNT} screens, made-up language)`);
          if (walked.unopened.length > 0) throw new Error(`${walked.unopened.length} screen(s) could not be opened:\n  ${walked.unopened.join("\n  ")}`);
        },
      ],
      [
        "Every string is from the catalogue",
        async () => {
          if (english.size > 0) {
            const lines = [...english].map(([what, where]) => `${what}, on ${[...where].join("; ")}`);
            throw new Error(`${lines.length} string(s) are not from the catalogue:\n  ${lines.join("\n  ")}`);
          }
        },
      ],
      [
        "Dates are the language's",
        async () => {
          if (months === 0) throw new Error("the timeline has no month heading to read");
          if (germanOnly === 0) throw new Error(`none of the ${months} month heading(s) names a month that only German writes that way`);
          if (ranges === 0) throw new Error("the timeline names no dates above its photos");
          if (dates.length > 0) throw new Error(`${dates.length} date(s) are not the language's:\n  ${[...new Set(dates)].join("\n  ")}`);
        },
      ],
    ]);
  } finally {
    await browser.close();
  }
}
