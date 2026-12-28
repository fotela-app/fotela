// Organising in a real browser: a batch of over 5,000 photos with one answer lost and resent, select-all in Favourites, a new album from 20 photos, reloads.
import { collections as collectionWords } from "../../src/i18n/en/collections.ts";
import { common as commonWords } from "../../src/i18n/en/common.ts";
import { organise as organiseWords } from "../../src/i18n/en/organise.ts";
import { timeline as timelineWords } from "../../src/i18n/en/timeline.ts";
import type { Item } from "../../src/api/shapes.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { makeLarge } from "../server.ts";
import { byDesign, type Client, client, type Ctx, browse, LOGIN_OFF, fotela, freshData, pageOf, quiet, say, scenarios, serve, timelineOf, until } from "../walks.ts";

const TILES = "[data-asset]";
const MINIMUM = 5100;

type Month = { month: string; count: number };

/** The check button of the tile of this asset: a sibling of the tile's link, in the tile's wrapper. */
const tileOf = (page: RecordingPage, id: string) => page.locator(`[data-asset="${id}"]`);
/** Starts a selection with a tile: x on the focused tile. */
const startWith = async (page: RecordingPage, tile: ReturnType<RecordingPage["locator"]>) => {
  await tile.focus();
  await page.keyboard.press("x");
};

const selectedText = (page: RecordingPage, count: number) => page.getByText(say(organiseWords.selected, { count }), { exact: true });

/** What the page says of the selection, for a failure's sentence. */
const selectionShown = (page: RecordingPage) =>
  page.evaluate(() => ({
    says: Array.from(document.querySelectorAll("[role=status], [role=alert]"), (one) => one.textContent).filter(Boolean),
    selected: Array.from(document.querySelectorAll("body *"), (one) => (one.children.length === 0 ? one.textContent : "")).filter((text) => text?.includes("selected")),
    last: Array.from(document.querySelectorAll("[data-asset]")).at(-1)?.getAttribute("data-asset"),
    focused: document.activeElement?.closest("[data-asset]")?.getAttribute("data-asset"),
    scrolled: [window.scrollY, window.innerHeight, document.documentElement.scrollHeight],
  }));

/** The journal position of a library, read by `fotela status` (the server must not be running). */
function journalSeq(ctx: Ctx, data: string, slug: string): number {
  const status = JSON.parse(fotela(ctx, data, ["status", "--json"])) as { libraries: { slug: string; journal_seq: number }[] };
  const found = status.libraries.find((one) => one.slug === slug);
  if (found === undefined) throw new Error(`status has no library ${slug}`);
  return found.journal_seq;
}

/** The ids of a collection, as the server lists them. */
async function idsOf(api: Client, slug: string, query: string): Promise<string[]> {
  const answer = await api.get(`/api/v1/libraries/${slug}/assets/ids?${query}`);
  if (answer.status !== 200) throw new Error(`assets/ids?${query}: status ${answer.status}`);
  return (answer.body as { ids: string[] }).ids;
}

async function large(report: Report, ctx: Ctx): Promise<void> {
  const count = Number(process.env.FOTELA_WALK_ORGANISE ?? 5200);
  if (!Number.isInteger(count) || count < MINIMUM) throw new Error(`FOTELA_WALK_ORGANISE is ${process.env.FOTELA_WALK_ORGANISE}: a whole number of ${MINIMUM} or more`);
  const made = performance.now();
  const data = makeLarge(ctx.dir, ctx.options.bin, count);
  report.note(`a library of ${count} photos made and imported in ${Math.round((performance.now() - made) / 1000)} s`);
  const before = journalSeq(ctx, data, "big");
  let server = await serve(ctx, data, LOGIN_OFF);
  const browser = await browse(ctx);
  try {
    const months = ((await client(server.url).get("/api/v1/libraries/big/months")).body as { months: Month[] }).months;
    const dated = months.reduce((sum, one) => sum + one.count, 0);
    if (dated <= 5000) throw new Error(`the months hold ${dated} dated photos, not over 5,000`);
    const chunks = Math.ceil(dated / 1000);
    const sent: { opId: string; body: string }[] = [];
    await scenarios(report, [
      [
        "A batch of over 5,000 photos with one answer lost and resent is recorded once",
        async () => {
          const page = await pageOf(browser, server.url, "big batch");
          let requests = 0;
          // The batch runs from its first request until the page sends the last chunk; thumbnails answered 200 in between are counted.
          let running = false;
          let thumbnails = 0;
          let source = "";
          // What went wrong inside the handler, said after the batch: an error thrown there would end the walk unreported.
          let trouble = "";
          await page.route("**/api/v1/libraries/big/batch", async (route) => {
            const request = route.request();
            if (request.method() !== "POST") return route.continue();
            requests++;
            running = requests <= chunks;
            const body = request.postData() ?? "";
            sent.push({ opId: (request.postDataJSON() as { op_id: string }).op_id, body });
            if (requests === 3) {
              // The server gets it and answers; the page never sees the answer. Meanwhile, halfway through the batch, a thumbnail is asked for.
              try {
                const [answer, asked] = await Promise.all([route.fetch(), page.evaluate(async (url) => (await fetch(url, { cache: "reload" })).status, source)]);
                if (answer.status() !== 200) trouble = `the server answered the third chunk ${answer.status()}`;
                else if (asked !== 200) trouble = `a thumbnail asked for during the batch was answered ${asked}`;
              } catch (error) {
                trouble = `the third chunk or the thumbnail asked for meanwhile failed: ${error instanceof Error ? error.message.split("\n")[0] : String(error)}`;
              }
              return route.abort("failed");
            }
            return route.continue();
          });
          page.on("response", (response) => {
            if (running && new URL(response.url()).pathname.startsWith("/t/") && response.status() === 200) thumbnails++;
          });
          await page.goto(`${server.url}/photos/big`);
          await page.locator(TILES).first().waitFor();
          await quiet(page);
          await startWith(page, page.locator(TILES).first());
          await selectedText(page, 1).waitFor();
          // To the oldest month with the keyboard on the scrubber, and the last tile there.
          await page.getByRole("slider", { name: timelineWords.scrubber }).focus();
          await page.keyboard.press("End");
          await until(
            "the last tile of the oldest month at the bottom of the page",
            () =>
              page.evaluate((selector) => {
                window.scrollTo(0, document.documentElement.scrollHeight);
                const tiles = Array.from(document.querySelectorAll<HTMLElement>(selector));
                const tile = tiles.at(-1);
                if (tile === undefined) return undefined;
                const atEnd = window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 4;
                return atEnd && tile.getBoundingClientRect().bottom <= window.innerHeight + 1 ? true : undefined;
              }, TILES),
            60000,
          );
          await quiet(page);
          // A click on a tile picks it; with Shift, the range from the anchor.
          const last = await page.locator(TILES).last().getAttribute("data-asset");
          await page.locator(TILES).last().click({ modifiers: ["Shift"] });
          try {
            await selectedText(page, dated).waitFor({ timeout: 60000 });
          } catch {
            throw new Error(`the range to ${last} did not select ${dated} photos; the page has ${JSON.stringify(await selectionShown(page))}`);
          }
          source = (await page.locator(`${TILES} img`).first().getAttribute("src")) ?? "";
          if (!source.startsWith("/t/")) throw new Error(`no tile has a thumbnail to ask for again (${source})`);
          await page.getByRole("button", { name: organiseWords.favourite, exact: true }).click();
          await page.getByText(say(organiseWords["done.favourite"], { count: dated }), { exact: true }).waitFor({ timeout: 120000 });
          if (trouble !== "") throw new Error(trouble);
          const ops = sent.map((one) => one.opId);
          const distinct = new Set(ops);
          if (distinct.size !== chunks) throw new Error(`${distinct.size} distinct op_ids were sent, not ${chunks}`);
          if (sent.length !== chunks + 1) throw new Error(`${sent.length} requests were sent, not ${chunks} and the one resent`);
          const third = ops[2]!;
          const again = sent.filter((one) => one.opId === third);
          if (again.length !== 2) throw new Error(`the third op_id was sent ${again.length} time(s), not twice`);
          if (again[0]!.body !== again[1]!.body) throw new Error("the resent body is not the same as the first");
          if (thumbnails < 1) throw new Error("no thumbnail was answered 200 while the batch ran");
          // Only the one expected failure went wrong on this page: the lost answer, once as a failed request and once in the console.
          const lost = ["failed request: /api/v1/libraries/big/batch: net::ERR_FAILED", "console error: Failed to load resource: net::ERR_FAILED"];
          const left = page.recorder.unexpected().filter((line) => {
            const at = lost.indexOf(line);
            if (at < 0) return true;
            lost[at] = "";
            return false;
          });
          if (left.length > 0) throw new Error(`${left.length} thing(s) went wrong:\n  ${left.join("\n  ")}`);
          report.note(`batch: ${dated} photos in ${chunks} chunks, ${sent.length} requests, ${thumbnails} thumbnail(s) answered 200 while it ran`);
          await page.close();
        },
      ],
      [
        "The journal grew by one record per chunk",
        async () => {
          await server.stop();
          let grew: number;
          try {
            grew = journalSeq(ctx, data, "big") - before;
          } finally {
            server = await serve(ctx, data, LOGIN_OFF);
          }
          if (grew !== chunks) throw new Error(`the journal grew by ${grew}, not by ${chunks} (the resent chunk must record nothing)`);
        },
      ],
      [
        "Select all in Favourites",
        async () => {
          const api = client(server.url);
          const favourites = await idsOf(api, "big", "favorite=1");
          if (favourites.length !== dated) throw new Error(`${favourites.length} favourites, not ${dated}`);
          const page = await pageOf(browser, server.url, "favourites");
          await page.goto(`${server.url}/favorites/big`);
          await page.getByRole("heading", { name: collectionWords.favourites, exact: true }).waitFor();
          await page.locator(TILES).first().waitFor();
          await quiet(page);
          await page.locator(TILES).first().focus();
          await page.keyboard.press(process.platform === "darwin" ? "Meta+A" : "Control+A");
          await selectedText(page, dated).waitFor({ timeout: 120000 });
          await page.getByRole("button", { name: organiseWords.clear }).click();
          await selectedText(page, dated).waitFor({ state: "detached" });
          page.expectClean();
          await page.close();
        },
      ],
    ]);
  } finally {
    await browser.close();
    await server.stop();
  }
}

async function small(report: Report, ctx: Ctx): Promise<void> {
  const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
  const browser = await browse(ctx);
  try {
    const api = client(server.url);
    const dated: Item[] = await timelineOf(api, "family", false);
    if (dated.length < 20) throw new Error(`the sample library has only ${dated.length} dated photos`);
    const twenty = dated.slice(0, 20).map((one) => one.id);
    const designed = await byDesign(ctx);
    const page = await pageOf(browser, server.url, "organise");
    const done = (verb: "addToAlbum" | "removeFromAlbum", n: number) => page.getByText(say(organiseWords[`done.${verb}`], { count: n }), { exact: true });
    /** The distinct tiles of the grid, collected while the page is scrolled through (the grid draws only the tiles near the window). */
    const tilesNow = async () => {
      const found = new Set<string>();
      await page.evaluate(() => window.scrollTo(0, 0));
      for (let step = 0; step < 50; step++) {
        for (const id of await page.evaluate((selector) => Array.from(document.querySelectorAll<HTMLElement>(selector)).map((one) => one.dataset["asset"] ?? ""), TILES)) found.add(id);
        const atEnd = await page.evaluate(async () => {
          const before = window.scrollY;
          window.scrollBy({ top: window.innerHeight / 2, behavior: "instant" });
          // Two frames for the grid to draw what is now near the window.
          for (let frame = 0; frame < 2; frame++) await new Promise((resolve) => requestAnimationFrame(resolve));
          return window.scrollY === before;
        });
        if (atEnd) break;
      }
      await page.evaluate(() => window.scrollTo(0, 0));
      return found;
    };
    /** Waits until the grid shows exactly these photos. */
    const tilesAre = async (ids: string[]) => {
      await page.locator(TILES).first().waitFor();
      await quiet(page);
      const want = [...ids].sort().join();
      let seen = new Set<string>();
      try {
        await until(`${ids.length} tiles`, async () => ((seen = await tilesNow()), [...seen].sort().join() === want ? true : undefined));
      } catch (error) {
        throw new Error(`${error instanceof Error ? error.message : String(error)}; ${seen.size} in the document, ${ids.filter((id) => !seen.has(id)).length} of the expected missing`);
      }
    };
    await scenarios(report, [
      [
        "A new album from 20 selected photos",
        async () => {
          await page.goto(`${server.url}/photos/family`);
          await page.locator(TILES).first().waitFor();
          await quiet(page);
          await startWith(page, tileOf(page, twenty[0]!));
          await selectedText(page, 1).waitFor();
          const last = page.locator(`[data-asset="${twenty[19]}"]`);
          // The 20th tile may be below the tiles drawn: scroll until it is there.
          await until("the 20th tile in the document", async () => {
            if ((await last.count()) > 0) return true;
            await page.evaluate(() => window.scrollBy({ top: window.innerHeight, behavior: "instant" }));
            return undefined;
          });
          await tileOf(page, twenty[19]!).click({ modifiers: ["Shift"] });
          await selectedText(page, 20).waitFor();
          await page.getByRole("button", { name: organiseWords.addToAlbum, exact: true }).click();
          const dialog = page.getByRole("dialog", { name: organiseWords.addToAlbum });
          await dialog.getByLabel(organiseWords.newAlbum, { exact: true }).fill("Walk album");
          await dialog.getByRole("button", { name: organiseWords.create, exact: true }).click();
          await done("addToAlbum", 20).waitFor();
        },
      ],
      [
        "The album is listed with 20 items, holds 20 photos, and shows the same after a reload",
        async () => {
          await page.goto(`${server.url}/albums/family`);
          // The sidebar lists it as well.
          const link = page.getByRole("main").getByRole("link", { name: "Walk album" });
          await link.waitFor();
          await link.getByText(say(collectionWords.items, { count: 20 }), { exact: true }).waitFor();
          await link.click();
          const heading = page.getByRole("heading", { name: "Walk album", exact: true });
          await heading.waitFor();
          await tilesAre(twenty);
          await page.reload();
          await heading.waitFor();
          await tilesAre(twenty);
        },
      ],
      [
        "Two removed from the album leave 18, after the result line and after a reload",
        async () => {
          await startWith(page, tileOf(page, twenty[0]!));
          await tileOf(page, twenty[1]!).click();
          await selectedText(page, 2).waitFor();
          await page.getByRole("button", { name: organiseWords.removeFromAlbum, exact: true }).click();
          await done("removeFromAlbum", 2).waitFor();
          await tilesAre(twenty.slice(2));
          await page.getByText(say(collectionWords.items, { count: 18 }), { exact: true }).waitFor();
          // What the removal made the page read again: a reload would cut it off, a failed request to the recorder.
          await quiet(page);
          await page.reload();
          await page.getByRole("heading", { name: "Walk album", exact: true }).waitFor();
          await page.getByText(say(collectionWords.items, { count: 18 }), { exact: true }).waitFor();
          await tilesAre(twenty.slice(2));
        },
      ],
      [
        "Deleting the album leaves the photos in the timeline",
        async () => {
          await page.getByRole("button", { name: collectionWords.albumMenu, exact: true }).click();
          await page.getByRole("menuitem", { name: collectionWords.delete, exact: true }).click();
          const dialog = page.getByRole("dialog", { name: collectionWords.deleteAlbum });
          await dialog.getByRole("button", { name: collectionWords.delete, exact: true }).click();
          await until("the list of albums", () => (new URL(page.url()).pathname === "/albums/family" ? true : undefined));
          await page.getByRole("main").getByRole("heading", { name: collectionWords.albums, exact: true }).waitFor();
          // The list is read (not the loading line) before the album is looked for in it.
          await until("the albums to be read", async () => ((await page.getByText(commonWords.loading, { exact: true }).count()) === 0 ? true : undefined));
          await quiet(page);
          if ((await page.getByText("Walk album").count()) > 0) throw new Error("the deleted album is still listed");
          const after = new Set((await timelineOf(api, "family", false)).map((one) => one.id));
          const lost = twenty.filter((id) => !after.has(id));
          if (lost.length > 0) throw new Error(`${lost.length} photo(s) left the timeline with the album`);
          await page.goto(`${server.url}/photos/family`);
          await page.locator(`[data-asset="${twenty[0]}"]`).waitFor();
          page.expectClean(designed);
        },
      ],
    ]);
  } finally {
    await browser.close();
    await server.stop();
  }
}

export async function organise(report: Report, ctx: Ctx): Promise<void> {
  const failed: string[] = [];
  for (const part of [large, small]) {
    try {
      await part(report, ctx);
    } catch (error) {
      failed.push(error instanceof Error ? error.message : String(error));
    }
  }
  if (failed.length > 0) throw new Error(failed.join("\n"));
}
