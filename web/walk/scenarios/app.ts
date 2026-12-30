// The page as a whole: carried by the binary, cached as it should be, following the server, reaching every photo.
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdtempSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { common } from "../../src/i18n/en/common.ts";
import { admin as adminWords } from "../../src/i18n/en/admin.ts";
import { devices as devicesWords } from "../../src/i18n/en/devices.ts";
import { login as loginWords } from "../../src/i18n/en/login.ts";
import { family as familyWords } from "../../src/i18n/en/family.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { timeline as timelineWords } from "../../src/i18n/en/timeline.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import { zones as zonesWords } from "../../src/i18n/en/zones.ts";
import { welcome as welcomeWords } from "../../src/i18n/en/welcome.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { announcementReader } from "../server.ts";
import {
  browse,
  byDesign,
  client,
  type Ctx,
  expectBuiltPage,
  focusPage,
  freshData,
  LOGIN_OFF,
  pageOf,
  quiet,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  timelineOf,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const SLUG = "family";
const ON_THE_SCREEN = '[data-asset]';

/** The ids of the tiles in the document, in the order they are there. */
const tileIds = (page: RecordingPage): Promise<string[]> =>
  page.evaluate((selector) => Array.from(document.querySelectorAll<HTMLElement>(selector)).map((one) => one.dataset["asset"] ?? ""), ON_THE_SCREEN);

/** Where the first tile that is below the toolbar is, and which. */
const topTile = (page: RecordingPage): Promise<{ id: string; top: number } | null> =>
  page.evaluate((selector) => {
    const from = (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0;
    for (const one of Array.from(document.querySelectorAll<HTMLElement>(selector))) {
      const rect = one.getBoundingClientRect();
      if (rect.bottom > from) return { id: one.dataset["asset"] ?? "", top: rect.top };
    }
    return null;
  }, ON_THE_SCREEN);

const scrollTo = (page: RecordingPage, y: number | "end") =>
  page.evaluate((to) => window.scrollTo(0, to === "end" ? document.body.scrollHeight : to), y);

// ---- the screens ------------------------------------------------------------

/** Opens every screen the page has, as the administrator of a library with two libraries, and calls `each` on each. */
async function everyScreen(page: RecordingPage, origin: string, each: (screen: string) => Promise<void>): Promise<void> {
  const next = async (screen: string, go: () => Promise<unknown>, ready: () => Promise<void>) => {
    await quiet(page);
    await go();
    await ready();
    await quiet(page);
    await each(screen);
  };
  const tile = page.locator(ON_THE_SCREEN).first();
  const me = page.getByRole("link", { name: say(shellWords.accountOf, { name: "Anna" }) });
  const administration = page.getByRole("navigation", { name: adminWords.title });
  await page.goto(`${origin}/`);
  await waitForAccount(page, "Anna");
  await next("the timeline", async () => {}, () => tile.waitFor());
  await next("the viewer", () => tile.dblclick(), () => page.getByRole("dialog", { name: viewerWords.photo }).waitFor());
  await next(
    "the information card",
    // Open at first on a wide window (821 px and more): pressed only when it is not.
    async () => {
      const toggle = page.getByRole("dialog", { name: viewerWords.photo }).getByRole("button", { name: viewerWords.info, exact: true });
      if ((await toggle.getAttribute("aria-pressed")) !== "true") await toggle.click();
    },
    () => page.getByRole("dialog", { name: viewerWords.photo }).getByRole("complementary", { name: viewerWords.info }).getByText(viewerWords.rating).waitFor(),
  );
  await next("the timeline again", () => page.getByRole("button", { name: viewerWords.back }).click(), () => tile.waitFor());
  await next("your account", () => me.click(), () => page.getByRole("heading", { name: devicesWords.title }).waitFor());
  await next("the time zones", () => page.getByRole("main").getByRole("link", { name: /time zone/ }).click(), () => page.getByRole("heading", { name: zonesWords.title }).waitFor());
  await next("family & friends", () => page.getByRole("link", { name: shellWords.familyAndFriends }).first().click(), () => page.getByRole("heading", { name: familyWords.title }).waitFor());
  await next("administration", () => page.getByRole("link", { name: new RegExp(`^${adminWords.title}`) }).click(), () => page.getByRole("heading", { name: adminWords.overview, level: 1 }).waitFor());
  for (const name of [shellWords.libraries, adminWords.imports, shellWords.search, shellWords.backup, adminWords.checks, adminWords.address, adminWords.system]) {
    await next(name, () => administration.getByRole("link", { name, exact: true }).click(), () => page.getByRole("heading", { name, level: 1, exact: true }).waitFor());
  }
  await next("a library with nothing in it", () => page.goto(`${origin}/`).then(() => page.getByRole("button", { name: /Change library/ }).click()).then(() => page.getByRole("link", { name: "trips" }).click()), () => page.getByRole("heading", { name: timelineWords.noPhotosTitle }).waitFor());
  await next("photos with no date", () => page.getByRole("navigation", { name: shellWords.views }).getByRole("link", { name: shellWords.noDate }).first().click(), () => page.getByRole("heading", { name: shellWords.noDate }).waitFor());
  await next("more", async () => page.goto(`${origin}/more`), () => page.getByRole("heading", { name: shellWords.more }).waitFor());
  await next("an address with nothing", async () => page.goto(`${origin}/photos/nowhere`), () => page.getByRole("heading", { name: common.notFound }).waitFor());
}

export async function app(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "Running fotela needs nothing but fotela",
        async () => {
          // The binary alone in a folder, and nothing on PATH.
          const folder = mkdtempSync(join(ctx.dir, "alone-"));
          const bin = join(folder, "fotela");
          copyFileSync(ctx.options.bin, bin);
          chmodSync(bin, 0o755);
          const data = join(folder, "data");
          const env = { PATH: "", FOTELA_DATA: data, FOTELA_DEBUG_TUNING: "durable=0,password_memory_kib=64,password_passes=1" };
          for (const args of [["init", data], ["library", "create", SLUG], ["import", join(ctx.dir, "samples", "family", "big"), "--library", SLUG]]) {
            const done = spawnSync(bin, args, { env, cwd: folder, encoding: "utf8" });
            if (done.error) throw done.error;
            if (done.status !== 0) throw new Error(`fotela ${args.join(" ")} exited ${done.status}\n${done.stdout}${done.stderr}`);
          }
          const child: ChildProcess = spawn(bin, ["serve", "--port", "0", "--json", ...LOGIN_OFF], { env, cwd: folder, stdio: ["ignore", "pipe", "pipe"] });
          const gone = new Promise<void>((resolve) => child.once("close", () => resolve()));
          try {
            const url = await new Promise<string>((resolve, reject) => {
              const reader = announcementReader();
              let errors = "";
              child.stderr?.setEncoding("utf8");
              child.stderr?.on("data", (chunk: string) => {
                errors += chunk;
              });
              child.stdout?.setEncoding("utf8");
              child.stdout?.on("data", (chunk: string) => {
                try {
                  const said = reader.push(chunk);
                  if (said !== null) resolve(said.url);
                } catch (error) {
                  reject(error);
                }
              });
              void gone.then(() => reject(new Error(`the server exited before announcing itself\n${errors}`)));
            });
            await expectBuiltPage(url);
            const page = await pageOf(browser, url, "the binary alone");
            await page.goto(`${url}/`);
            await page.locator(ON_THE_SCREEN).first().waitFor();
            if ((await tileIds(page)).length !== 3) throw new Error(`expected the 3 photos of the folder, found ${(await tileIds(page)).length}`);
            await quiet(page);
            page.expectClean();
          } finally {
            child.kill("SIGTERM");
            const timer = setTimeout(() => child.kill("SIGKILL"), 10000);
            await gone;
            clearTimeout(timer);
          }
        },
      ],
      [
        "A walk through the page",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "a walk through the page");
            await withSessionOf(page, server.url, anna);
            const seen: string[] = [];
            let notices: string | null = null;
            await everyScreen(page, server.url, async (screen) => {
              seen.push(screen);
              if (screen === "your account") notices = await page.getByRole("link", { name: shellWords.notices }).getAttribute("href");
            });
            // The licences are a file of the page's own server.
            if (notices === null) throw new Error("the page links no licences");
            const licences = new URL(notices, server.url);
            if (licences.origin !== new URL(server.url).origin) throw new Error(`the licences are at ${licences.href}, elsewhere`);
            if ((await fetch(licences)).status !== 200) throw new Error("the licences are not served");
            report.note(`screens opened: ${seen.join(", ")}`);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Reloading after an upgrade",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const document = await fetch(`${server.url}/`);
            const text = await document.text();
            const control = document.headers.get("cache-control") ?? "";
            if (!/\bno-cache\b/.test(control)) throw new Error(`the document is sent with cache-control: ${control}`);
            const files = [...text.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)].map((one) => one[1] ?? "");
            if (files.length === 0) throw new Error("the document names no asset");
            for (const file of files) {
              const reply = await fetch(`${server.url}${file}`);
              if (!/\bimmutable\b/.test(reply.headers.get("cache-control") ?? "")) throw new Error(`${file} is sent with cache-control: ${reply.headers.get("cache-control")}`);
              if (!/-[A-Za-z0-9_-]{6,}\./.test(file)) throw new Error(`${file} has no content in its name`);
            }
            // In the browser: every load of the document goes to the server, and the assets stay.
            const page = await pageOf(browser, server.url, "reloading");
            const cdp = await page.context().newCDPSession(page);
            await cdp.send("Network.enable");
            const kinds = new Map<string, string>();
            const served: { path: string; kind: string; cached: boolean }[] = [];
            cdp.on("Network.requestWillBeSent", (event) => kinds.set(event.requestId, event.type ?? ""));
            cdp.on("Network.responseReceived", (event) =>
              served.push({ path: new URL(event.response.url).pathname, kind: kinds.get(event.requestId) ?? "", cached: event.response.fromDiskCache === true || event.response.fromPrefetchCache === true }),
            );
            await page.goto(`${server.url}/`);
            await page.locator(ON_THE_SCREEN).first().waitFor();
            await quiet(page);
            await page.reload();
            await page.locator(ON_THE_SCREEN).first().waitFor();
            await quiet(page);
            const documents = served.filter((one) => one.kind === "Document");
            if (documents.length < 2) throw new Error(`the document was asked for ${documents.length} time(s) in two loads`);
            if (documents.some((one) => one.cached)) throw new Error("a load of the document came from the cache");
            const assets = served.filter((one) => files.includes(one.path));
            if (assets.length === 0) throw new Error("no asset was seen");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Photos arrived meanwhile",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const api = client(server.url);
            const sample = readFileSync(join(ctx.dir, "samples", "family", "big", "wide.jpg"));
            const arrive = async (name: string, date: string): Promise<string> => {
              // The same bytes with a later date written over the capture time (the same length), so that it is a new photo.
              const bytes = Buffer.from(sample);
              const old = Buffer.from("2025:03:01 12:00:00");
              let at = bytes.indexOf(old);
              if (at < 0) throw new Error("the sample has no capture time to change");
              while (at >= 0) {
                Buffer.from(date).copy(bytes, at);
                at = bytes.indexOf(old, at + 1);
              }
              const sent = await fetch(`${server.url}/api/v1/libraries/${SLUG}/uploads`, {
                method: "POST",
                headers: { Origin: server.url, "X-Fotela-Request": "1", "Fotela-Name": encodeURIComponent(name) },
                body: bytes,
              });
              const outcome = sent.headers.get("fotela-outcome");
              if (sent.status < 200 || sent.status > 299) throw new Error(`the upload was answered ${sent.status}: ${await sent.text()}`);
              if (outcome !== "imported") throw new Error(`the upload's outcome is ${outcome}`);
              const id = sent.headers.get("fotela-asset");
              if (id === null) throw new Error("the upload's answer names no asset");
              await until("the server's timeline to have the photo", async () => ((await timelineOf(api, SLUG, false))[0]?.id === id ? true : undefined));
              return id;
            };
            const page = await pageOf(browser, server.url, "photos arrived");
            await page.goto(`${server.url}/photos/${SLUG}`);
            await page.locator(ON_THE_SCREEN).first().waitFor();
            // Scroll to the middle of the list: the months there are read, the others are not in the document.
            const months = async () => Number(await page.getByRole("slider", { name: timelineWords.scrubber }).getAttribute("aria-valuemax"));
            const slots = await months();
            await page.evaluate(() => window.scrollTo(0, Math.floor((document.documentElement.scrollHeight - window.innerHeight) / 2)));
            await quiet(page);
            await page.waitForTimeout(400);
            await quiet(page);
            const before = await topTile(page);
            if (before === null) throw new Error("no tile is at the top of the view");
            const middle = await page.evaluate(() => window.scrollY);
            if (middle <= 0) throw new Error("the page is not scrolled");
            await arrive("arrived-1.jpg", "2026:06:01 12:00:00");
            await focusPage(page);
            // The photo is in a month of its own, far above: the page shows it in its list of months and holds the rest still.
            await until("the new month in the scrubber", async () => ((await months()) > slots ? true : undefined));
            await quiet(page);
            await page.waitForTimeout(400);
            await quiet(page);
            const after = await page.evaluate(
              ([id]) => document.querySelector<HTMLElement>(`[data-asset="${id}"]`)?.getBoundingClientRect().top ?? null,
              [before.id],
            );
            if (after === null) throw new Error("the tile that was at the top of the view is gone");
            if (Math.abs(after - before.top) >= 2) throw new Error(`the tile that was at the top moved by ${(after - before.top).toFixed(1)} px`);
            // At the top of the timeline, what arrives is seen.
            await scrollTo(page, 0);
            await quiet(page);
            const second = await arrive("arrived-2.jpg", "2026:07:01 12:00:00");
            await focusPage(page);
            await until("the second photo to be the first tile", async () => ((await tileIds(page))[0] === second ? true : undefined));
            const seen = await page.evaluate(
              ([id]) => {
                const rect = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)?.getBoundingClientRect();
                const bar = (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0;
                return rect === undefined ? null : rect.top >= bar && rect.bottom <= window.innerHeight;
              },
              [second],
            );
            if (seen !== true) throw new Error("the photo that arrived while the timeline was at the top is not in view");
            await quiet(page);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The timelines",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const api = client(server.url);
            for (const undated of [false, true]) {
              const expected = (await timelineOf(api, SLUG, undated)).map((one) => one.id);
              if (!undated && expected.length < 600) throw new Error(`the dated timeline has only ${expected.length} photos`);
              const page = await pageOf(browser, server.url, undated ? "the undated timeline" : "the dated timeline");
              await page.goto(`${server.url}/${undated ? "no-date" : "photos"}/${SLUG}`);
              await page.locator(ON_THE_SCREEN).first().waitFor();
              // The photos are read as the page scrolls by: the dated timeline keeps only those near the window in the document.
              const seen = new Set<string>();
              let previous = new Set<string>();
              const collect = async () => {
                const here = await tileIds(page);
                if (new Set(here).size !== here.length) throw new Error("a photo is in the document twice");
                // Scrolling down, a photo that has left the document does not come back: one that does is shown twice, far apart.
                const again = here.find((id) => seen.has(id) && !previous.has(id));
                if (again !== undefined) throw new Error(`the photo ${again} is shown again further down`);
                for (const id of here) seen.add(id);
                previous = new Set(here);
              };
              await until("the last line of the timeline", async () => {
                await collect();
                if (undated) {
                  await scrollTo(page, "end");
                  return (await page.getByText(say(timelineWords.shown, { count: expected.length })).count()) > 0 ? true : undefined;
                }
                const atEnd = await page.evaluate(() => window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 4);
                if (atEnd) return true;
                await page.evaluate(() => window.scrollBy({ top: window.innerHeight * 0.7, behavior: "instant" }));
                await quiet(page);
                // Months that are still being read are placeholders; the window waits for them.
                await until("the months in the window to be read", async () =>
                  (await page.evaluate(() => {
                    const bar = (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0;
                    return Array.from(document.querySelectorAll<HTMLElement>('main [aria-busy="true"]')).every((one) => {
                      const rect = one.getBoundingClientRect();
                      return rect.bottom < bar || rect.top > window.innerHeight;
                    });
                  }))
                    ? true
                    : undefined,
                );
                return undefined;
              }, 120000);
              await collect();
              const ids = [...seen];
              if (ids.length !== expected.length) throw new Error(`${ids.length} tiles for ${expected.length} photos`);
              const wrong = ids.findIndex((id, index) => id !== expected[index]);
              if (wrong >= 0) throw new Error(`tile ${wrong} is not the photo the server lists at that place`);
              report.note(`${undated ? "undated" : "dated"} timeline: ${ids.length} photos reached by scrolling, in the server's order`);
              await quiet(page);
              page.expectClean(designed);
            }
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The viewer's keys",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const ids = (await timelineOf(client(server.url), SLUG, false)).map((one) => one.id);
            const page = await pageOf(browser, server.url, "the viewer's keys");
            await page.goto(`${server.url}/photos/${SLUG}`);
            await page.locator(`[data-asset="${ids[0]}"]`).dblclick();
            const dialog = page.getByRole("dialog", { name: viewerWords.photo });
            await dialog.waitFor();
            const at = () => new URL(page.url()).pathname;
            const expectAt = async (id: string | undefined, what: string) => {
              try {
                await page.waitForURL((url) => url.pathname === `/photos/${SLUG}/${id}`);
              } catch {
                throw new Error(`${what}: the address is ${at()}, not the photo ${id}`);
              }
            };
            await expectAt(ids[0], "opening the first tile");
            await page.keyboard.press("ArrowLeft");
            await quiet(page);
            await expectAt(ids[0], "left on the first photo");
            await page.keyboard.press("ArrowRight");
            await expectAt(ids[1], "right");
            await page.keyboard.press("ArrowRight");
            await expectAt(ids[2], "right again");
            await page.keyboard.press("ArrowLeft");
            await expectAt(ids[1], "left");
            await page.keyboard.press("Escape");
            await dialog.waitFor({ state: "detached" });
            if (at() !== `/photos/${SLUG}`) throw new Error(`after Escape the address is ${at()}`);
            await quiet(page);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Closing puts the focus on the tile",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const ids = (await timelineOf(client(server.url), SLUG, false)).map((one) => one.id);
            const page = await pageOf(browser, server.url, "closing");
            await page.goto(`${server.url}/photos/${SLUG}`);
            const focusAndPlace = (id: string) =>
              page.evaluate(
                ([wanted]) => {
                  const active = document.activeElement as HTMLElement | null;
                  const tile = document.querySelector<HTMLElement>(`[data-asset="${wanted}"]`);
                  const rect = tile?.getBoundingClientRect();
                  return {
                    focused: active?.dataset["asset"] ?? null,
                    inside: rect !== undefined && rect.top >= 0 && rect.left >= 0 && rect.bottom <= window.innerHeight && rect.right <= window.innerWidth,
                    top: rect?.top ?? null,
                    bar: (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0,
                  };
                },
                [id],
              );
            const dialog = page.getByRole("dialog", { name: viewerWords.photo });
            for (const [how, steps] of [["at once", 0], ["after stepping 30 photos on", 30]] as const) {
              await scrollTo(page, 0);
              await page.locator(`[data-asset="${ids[0]}"]`).dblclick();
              await dialog.waitFor();
              for (let step = 1; step <= steps; step++) {
                await page.keyboard.press("ArrowRight");
                await page.waitForURL((url) => url.pathname === `/photos/${SLUG}/${ids[step]}`);
              }
              const wanted = ids[steps] ?? "";
              await page.getByRole("button", { name: viewerWords.back }).click();
              await dialog.waitFor({ state: "detached" });
              const placed = await until(`the focus to come back to the tile (${how})`, async () => {
                const now = await focusAndPlace(wanted);
                return now.focused === wanted ? now : undefined;
              });
              if (!placed.inside) throw new Error(`the tile of the photo (${how}) is not inside the window (top ${placed.top}, window ${(await page.viewportSize())?.height})`);
              if (placed.top !== null && placed.top < placed.bar) report.note(`${how}: the tile is inside the window but under the toolbar (top ${placed.top}, bar ends at ${placed.bar})`);
              await quiet(page);
            }
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Unreachable",
        async () => {
          const data = freshData(ctx);
          let server = await serve(ctx, data, LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const port = Number(new URL(server.url).port);
            const page = await pageOf(browser, server.url, "unreachable");
            await page.goto(`${server.url}/photos/${SLUG}`);
            await page.locator(ON_THE_SCREEN).first().waitFor();
            await quiet(page);
            page.expectClean(designed);
            const shown = (await tileIds(page)).length;
            await server.stop();
            await focusPage(page);
            const bar = page.getByRole("status").filter({ hasText: common.unreachable });
            await bar.waitFor();
            // A request that failed for want of the server is asked once more a second later
            // (`retry` in queries.ts): had the server come back by then, that answer would take the bar
            // away before Try again is pressed. Its retries are spent first.
            await page.waitForTimeout(2500);
            await quiet(page);
            await bar.waitFor();
            if ((await tileIds(page)).length !== shown) throw new Error("the photos that were loaded went when the server did");
            // What the browser refused while there was no server is the scenario itself.
            page.recorder.clear();
            server = await until("the server to start again on the same port", async () => {
              try {
                return await serve(ctx, data, LOGIN_OFF, port);
              } catch {
                return undefined;
              }
            });
            await bar.getByRole("button", { name: common.tryAgain }).click();
            await bar.waitFor({ state: "detached" });
            await quiet(page);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Before an archive exists",
        async () => {
          // Albums, favourites and tags exist since web-organise, search since semantic-search,
          // upload since web-upload; this does not yet.
          const forbidden = /^Archive$/i;
          const roles = ["link", "button", "tab", "menuitem", "searchbox", "textbox", "combobox", "checkbox", "switch", "heading"] as const;
          const offered = async (page: RecordingPage, screen: string) => {
            const found: string[] = [];
            for (const role of roles) {
              const count = await page.getByRole(role, { name: forbidden }).count();
              if (count > 0) found.push(`${count} ${role}(s)`);
            }
            if ((await page.getByLabel(forbidden).count()) > 0) found.push("a labelled control");
            if (found.length > 0) throw new Error(`${screen}: ${found.join(", ")} named like one of the views that do not exist yet`);
          };
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            // A server without accounts: the first-run wizard, and nothing else.
            const plain = await pageOf(browser, server.url, "without accounts");
            await plain.goto(`${server.url}/welcome`);
            await plain.getByRole("heading", { name: welcomeWords.accountTitle }).waitFor();
            await quiet(plain);
            await offered(plain, "the first-run wizard");
            plain.expectClean(designed);
            // With accounts: the login form, then every screen.
            const anna = await setUpAdministrator(server.url);
            const nobody = await pageOf(browser, server.url, "the login form");
            await nobody.goto(`${server.url}/`);
            await nobody.getByRole("button", { name: loginWords.logIn }).waitFor();
            await offered(nobody, "the login form");
            const page = await pageOf(browser, server.url, "every screen");
            await withSessionOf(page, server.url, anna);
            const names: string[] = [];
            await everyScreen(page, server.url, async (screen) => {
              names.push(screen);
              await offered(page, screen);
            });
            report.note(`no such view on ${names.length + 2} screens`);
            page.expectClean(designed);
            nobody.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
    ]);
  } finally {
    await browser.close();
  }
}
