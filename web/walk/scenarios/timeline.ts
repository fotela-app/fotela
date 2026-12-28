// The dated timeline over a large synthetic library: bounded tiles, jumps, nothing moving, zones, the viewer, reload, touch, keys.
import { organise as organiseWords } from "../../src/i18n/en/organise.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { timeline as timelineWords } from "../../src/i18n/en/timeline.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import type { Item } from "../../src/api/shapes.ts";
import type { RecordingPage } from "../browser.ts";
import { NotTested, type Report } from "../report.ts";
import { makeLarge } from "../server.ts";
import { type Client, client, type Ctx, browse, LOGIN_OFF, pageOf, quiet, say, scenarios, serve, succeeded, until } from "../walks.ts";

const SLUG = "big";
const TILES = "[data-asset]";
const DESKTOP = { viewport: { width: 1440, height: 900 } } as const;
const PHONE = { viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true } as const;
/** Fewer tiles than this are in the document at any time. */
const MOST_TILES = 600;

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

type Month = { month: string; count: number };

/** Every item of one month, in the server's order. */
async function monthItems(api: Client, month: string): Promise<Item[]> {
  const items: Item[] = [];
  let after = "";
  for (let page = 0; page < 100; page++) {
    const body = succeeded(await api.get(`/api/v1/libraries/${SLUG}/months/${month}?limit=500${after}`), `month ${month}`) as {
      items: Item[];
      more: boolean;
      next?: string;
    };
    items.push(...body.items);
    if (!body.more || body.next === undefined) return items;
    after = `&after=${encodeURIComponent(body.next)}`;
  }
  throw new Error(`month ${month} has more than 100 pages`);
}

async function monthsOf(api: Client): Promise<Month[]> {
  return (succeeded(await api.get(`/api/v1/libraries/${SLUG}/months`), "months") as { months: Month[] }).months;
}

/** The page has what it asked for, has been still for a moment, and its idle timer has run. */
async function settle(page: RecordingPage): Promise<void> {
  await quiet(page);
  await sleep(300);
  await quiet(page);
}

const tileCount = (page: RecordingPage): Promise<number> => page.evaluate((selector) => document.querySelectorAll(selector).length, TILES);

type Seen = { id: string; top: number; left: number; width: number; height: number };

/**
 * The tiles that are in the window below the toolbar (and above `bottom` px from the window's bottom), in the
 * document's order; with `under`, also those partly under the toolbar and partly seen below it.
 */
const visibleTiles = (page: RecordingPage, bottom = 0, anywhere = false, under = false): Promise<Seen[]> =>
  page.evaluate(
    ([selector, margin, all, partly]) => {
      const bar = (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0;
      const found: { id: string; top: number; left: number; width: number; height: number }[] = [];
      for (const one of Array.from(document.querySelectorAll<HTMLElement>(selector as string))) {
        const rect = one.getBoundingClientRect();
        const below = rect.top >= bar + 2 || (partly && rect.bottom > bar + 2);
        if (all || (below && rect.bottom <= window.innerHeight - (margin as number) - 2)) {
          found.push({ id: one.dataset["asset"] ?? "", top: rect.top, left: rect.left, width: rect.width, height: rect.height });
        }
      }
      return found;
    },
    [TILES, bottom, anywhere, under] as const,
  );

/** The month and the asset of the address, once the page has written them. */
const placeOf = (page: RecordingPage): { month: string | null; asset: string | null } => {
  const url = new URL(page.url());
  return { month: url.searchParams.get("month"), asset: url.searchParams.get("asset") };
};

const scrollingTo = (page: RecordingPage, fraction: number) =>
  page.evaluate((f) => window.scrollTo(0, Math.floor((document.documentElement.scrollHeight - window.innerHeight) * f)), fraction);

/** A month in the middle of the list that has at least four photos, and an older month after it with at least two. */
function deepMonth(months: Month[]): number {
  for (let index = Math.floor(months.length * 0.4); index < months.length - 1; index++) {
    if (months[index]!.count >= 4 && months[index + 1]!.count >= 2) return index;
  }
  throw new Error("no month with four photos followed by one with two in the middle of the library");
}

/** Opens the timeline at a month and an asset, as an address does, and waits until that tile is in the document. */
async function openAt(page: RecordingPage, origin: string, month: string, asset: string): Promise<void> {
  await page.goto(`${origin}/photos/${SLUG}?month=${month}&asset=${asset}`);
  await page.locator(`[data-asset="${asset}"]`).waitFor({ timeout: 30000 });
  await settle(page);
}

const dialog = (page: RecordingPage) => page.getByRole("dialog", { name: viewerWords.photo });

/** The id of the photo the viewer shows now, from the address. */
const shownId = (page: RecordingPage): string | null => new URL(page.url()).pathname.match(/^\/photos\/[^/]+\/([^/]+)$/)?.[1] ?? null;

export async function timeline(report: Report, ctx: Ctx): Promise<void> {
  const count = Number(process.env.FOTELA_WALK_LARGE ?? 3000);
  if (!Number.isInteger(count) || count < 1000) throw new Error(`FOTELA_WALK_LARGE is ${process.env.FOTELA_WALK_LARGE}: a whole number of 1000 or more`);
  const made = performance.now();
  const data = makeLarge(ctx.dir, ctx.options.bin, count);
  report.note(`a library of ${count} photos made and imported in ${Math.round((performance.now() - made) / 1000)} s`);
  const server = await serve(ctx, data, LOGIN_OFF);
  const browser = await browse(ctx);
  const api = client(server.url);
  const months = await monthsOf(api);
  if (months.length < 24) throw new Error(`the library has only ${months.length} months`);
  const dated = months.reduce((sum, one) => sum + one.count, 0);
  report.note(`${months.length} months hold ${dated} dated photos (${((dated / count) * 100).toFixed(1)} % of ${count}; the rest are undated)`);
  if (dated < count * 0.9 || dated > count) throw new Error(`the months hold ${dated} photos of ${count}`);
  // No answer of this library is a failure by design: its clips are on the undated timeline, and their thumbnails are made.
  const designed: { path: RegExp; status: number }[] = [];
  const pages: RecordingPage[] = [];
  const open = async (name: string, options = DESKTOP as Parameters<typeof pageOf>[3]) => {
    const page = await pageOf(browser, server.url, name, options);
    pages.push(page);
    return page;
  };
  const clean = (page: RecordingPage) => page.expectClean(designed);
  try {
    await scenarios(report, [
      [
        "Bounded tiles",
        async () => {
          const page = await open("bounded tiles");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          let most = await tileCount(page);
          let steps = 0;
          for (;;) {
            const state = await page.evaluate(() => ({ y: window.scrollY, room: document.documentElement.scrollHeight - window.innerHeight, h: window.innerHeight }));
            if (state.y >= state.room - 2 || steps > 400) break;
            // A viewport at a time at first, then bigger steps, so that a library of 100,000 is crossed in about a hundred steps.
            const by = steps < 40 ? state.h : Math.max(state.h, Math.floor(state.room / 60));
            await page.evaluate((amount) => window.scrollBy({ top: amount, behavior: "instant" }), by);
            await settle(page);
            steps++;
            const now = await tileCount(page);
            most = Math.max(most, now);
            if (now >= MOST_TILES) throw new Error(`${now} tiles are in the document after ${steps} steps`);
            // Few tiles because none are drawn is not what is meant: the window has photos at every step.
            if ((await visibleTiles(page)).length === 0) throw new Error(`no tile is in view after ${steps} steps`);
          }
          const end = await page.evaluate(() => window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 4);
          if (!end) throw new Error(`the bottom was not reached in ${steps} steps`);
          report.note(`bounded tiles: at most ${most} tiles in the document over ${steps} steps to the bottom`);
          // And with the keyboard's way to the end.
          await page.evaluate(() => window.scrollTo(0, 0));
          await settle(page);
          await page.getByRole("slider", { name: timelineWords.scrubber }).focus();
          await page.keyboard.press("End");
          await until("the end of the list", async () => ((await tileCount(page)) > 0 && (await page.evaluate(() => window.scrollY)) > 0 ? true : undefined), 30000);
          await settle(page);
          if ((await tileCount(page)) >= MOST_TILES) throw new Error("too many tiles after End");
          clean(page);
        },
      ],
      [
        "A jump does not read what is between",
        async () => {
          const page = await open("jump");
          const asked: string[] = [];
          page.on("request", (request) => {
            const found = new URL(request.url()).pathname.match(/\/months\/(\d{4}-\d{2})$/);
            if (found !== null) asked.push(found[1]!);
          });
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          asked.length = 0;
          // The scrubber's column is dragged from its top to its bottom, the oldest year, and let go: nothing scrolls while dragging.
          const slider = page.getByRole("slider", { name: timelineWords.scrubber });
          const track = await slider.boundingBox();
          if (track === null) throw new Error("the scrubber has no box");
          const x = track.x + track.width / 2;
          const startY = await page.evaluate(() => window.scrollY);
          await page.mouse.move(x, track.y + 4);
          await page.mouse.down();
          for (let step = 1; step <= 24; step++) {
            await page.mouse.move(x, track.y + 4 + ((track.height - 4.5) * step) / 24);
            await sleep(25);
          }
          const dragged = await page.evaluate(() => window.scrollY);
          const chosen = Number(await slider.getAttribute("aria-valuenow"));
          await page.mouse.up();
          if (dragged !== startY) throw new Error(`the page scrolled from ${startY} to ${dragged} while the scrubber was dragged`);
          const target = months[chosen]?.month;
          if (target === undefined) throw new Error(`the scrubber was let go at month ${chosen} of ${months.length}`);
          if (target.slice(0, 4) !== months.at(-1)!.month.slice(0, 4)) throw new Error(`the bottom of the scrubber is ${target}, not in the oldest year`);
          const ids = new Set((await monthItems(api, target)).map((item) => item.id));
          await until("tiles of the chosen month", async () => {
            const there = await page.evaluate((selector) => Array.from(document.querySelectorAll<HTMLElement>(selector)).map((one) => one.dataset["asset"] ?? ""), TILES);
            return there.some((id) => ids.has(id)) ? true : undefined;
          }, 30000);
          await settle(page);
          const perScreen = Math.max(1, (await visibleTiles(page)).length);
          const targetAt = months.findIndex((one) => one.month === target);
          // The photos between a month and the target, on either side of it.
          const between = (index: number) => {
            let sum = 0;
            for (let i = Math.min(index, targetAt) + 1; i < Math.max(index, targetAt); i++) sum += months[i]!.count;
            return sum;
          };
          // The page reads the window and two windows above it: three windows of photos, and one more for estimated heights.
          const near = 4 * perScreen;
          const read = [...new Set(asked)];
          const distance = (month: string) => {
            const index = months.findIndex((one) => one.month === month);
            return index < 0 ? Infinity : between(index);
          };
          const stray = read.filter((month) => month !== target && distance(month) > near);
          if (stray.length > 0) throw new Error(`months between were read: ${stray.join(", ")} (${perScreen} tiles fill a window, ${near} is near)`);
          if (!read.includes(target)) throw new Error(`the chosen month ${target} was not read after the jump`);
          const farthest = Math.max(0, ...read.map(distance)) / perScreen;
          report.note(
            `jump to ${target} from the newest month: ${read.length} month(s) read (${read.join(", ")}) out of ${months.length}, the farthest ${farthest.toFixed(1)} windows of photos from it`,
          );
          clean(page);
        },
      ],
      [
        "Nothing on screen moves while months arrive above",
        async () => {
          const page = await open("nothing moves");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          await scrollingTo(page, 0.6);
          await settle(page);
          let arrived = 0;
          page.on("response", (response) => {
            if (/\/months\/\d{4}-\d{2}$/.test(new URL(response.url()).pathname)) arrived++;
          });
          let compared = 0;
          let worst = 0;
          let legs = 0;
          // Where the page moved its own scroll to hold the tiles still, or the list's height changed: months laid out above.
          let corrected = 0;
          let largest = 0;
          // Short legs, as many as it takes for two months to be read above the window (at most eighty: a month of a large library is many screens tall).
          while (legs < 80 && (legs < 4 || arrived < 2)) {
            // Those partly under the toolbar too: a leg up brings them down into view, and a few days of one photo each
            // can leave fewer than three whole tiles under it.
            const seen = await visibleTiles(page, 0, false, true);
            if (seen.length < 3) {
              const where = await page.evaluate(() => ({ y: Math.round(window.scrollY), height: document.documentElement.scrollHeight, tiles: document.querySelectorAll("[data-asset]").length }));
              throw new Error(`only ${seen.length} tiles are in view at leg ${legs}, ${arrived} month(s) read meanwhile (at ${where.y} of ${where.height}, ${where.tiles} tiles in the document)`);
            }
            const noted = [seen[0]!, seen[Math.floor(seen.length / 2)]!, seen.at(-1)!];
            const start = await page.evaluate(() => ({ y: window.scrollY, height: document.documentElement.scrollHeight }));
            let total = 0;
            const check = async (when: string, every: boolean) => {
              let found = 0;
              for (const one of noted) {
                const top = await page.evaluate((id) => document.querySelector<HTMLElement>(`[data-asset="${id}"]`)?.getBoundingClientRect().top ?? null, one.id);
                if (top === null) continue;
                found++;
                compared++;
                const moved = top - one.top - total;
                worst = Math.max(worst, Math.abs(moved));
                if (Math.abs(moved) > 1) throw new Error(`${when}: a tile moved ${moved.toFixed(1)} px more than the page was scrolled (${total} px)`);
              }
              if (every && found < noted.length) throw new Error(`${when}: ${noted.length - found} of the ${noted.length} noted tiles left the document`);
            };
            for (let step = 0; step < 20; step++) {
              await page.evaluate(() => window.scrollBy({ top: -30, behavior: "instant" }));
              total += 30;
              await sleep(30);
              await check(`leg ${legs} step ${step}`, false);
            }
            await sleep(500);
            await check(`leg ${legs} after waiting`, true);
            const end = await page.evaluate(() => ({ y: window.scrollY, height: document.documentElement.scrollHeight }));
            const own = end.y - (start.y - total);
            if (Math.abs(own) > 0.5 || end.height !== start.height) {
              corrected++;
              largest = Math.max(largest, Math.abs(own), Math.abs(end.height - start.height));
            }
            legs++;
          }
          if (arrived < 2) throw new NotTested(`only ${arrived} month(s) were read while scrolling up in ${legs} legs; the property was not exercised`);
          if (corrected === 0) throw new NotTested(`${arrived} month(s) were read in ${legs} legs, but none changed the list's height or the scroll: nothing could have moved`);
          report.note(
            `nothing moves: ${compared} tile positions compared over ${legs} legs, ${arrived} month(s) read meanwhile; in ${corrected} leg(s) the page moved its scroll or the list's height changed (up to ${Math.round(largest)} px), the tiles moved at most ${worst.toFixed(2)} px more than the scroll`,
          );
          clean(page);
        },
      ],
      [
        "Zones at a month's end",
        async () => {
          // The pair: 23:30 on a month's last day and 00:10 on the next 1st, in different months.
          let pair: { late: Item; early: Item; lateMonth: string; earlyMonth: string; day: string; first: string } | null = null;
          for (let index = 1; index < months.length && pair === null; index++) {
            const upper = months[index - 1]!.month;
            const lower = months[index]!.month;
            const [year, month] = lower.split("-").map(Number) as [number, number];
            const last = new Date(Date.UTC(year, month, 0)).getUTCDate();
            const lastDay = `${lower}-${String(last).padStart(2, "0")}`;
            const nextFirst = `${new Date(Date.UTC(year, month, 1)).toISOString().slice(0, 7)}-01`;
            if (nextFirst.slice(0, 7) !== upper) continue;
            const late = (await monthItems(api, lower)).find((item) => item.captured === `${lastDay}T23:30:00`);
            const early = (await monthItems(api, upper)).find((item) => item.captured === `${nextFirst}T00:10:00`);
            if (late !== undefined && early !== undefined) pair = { late, early, lateMonth: lower, earlyMonth: upper, day: lastDay, first: nextFirst };
          }
          if (pair === null) throw new Error("the library has no pair at a month's end in neighbouring months");
          const page = await open("zones at a month's end");
          await openAt(page, server.url, pair.lateMonth, pair.late.id);
          // The days' headings are drawn nowhere and read by a screen reader just before each day's first photo: a tile's
          // day is the last heading before it in the document.
          const headingOf = (id: string) =>
            page.evaluate((wanted) => {
              const tile = document.querySelector<HTMLElement>(`[data-asset="${wanted}"]`);
              if (tile === null) return null;
              const heads = Array.from(document.querySelectorAll<HTMLElement>("h2")).filter(
                (one) => (one.compareDocumentPosition(tile) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0,
              );
              return heads.at(-1)?.querySelector("time")?.getAttribute("datetime") ?? null;
            }, id);
          await page.locator(`[data-asset="${pair.early.id}"]`).waitFor({ timeout: 15000 });
          const lateHeading = await headingOf(pair.late.id);
          const earlyHeading = await headingOf(pair.early.id);
          if (lateHeading !== pair.day) throw new Error(`the 23:30 photo is under ${lateHeading}, not ${pair.day}`);
          if (earlyHeading !== pair.first) throw new Error(`the 00:10 photo is under ${earlyHeading}, not ${pair.first}`);
          report.note(`zones: ${pair.late.name} under ${lateHeading} (${pair.lateMonth}), ${pair.early.name} under ${earlyHeading} (${pair.earlyMonth})`);
          clean(page);
        },
      ],
      [
        "Tiles keep proportions",
        async () => {
          const page = await open("proportions");
          const aspects = new Map<string, number | undefined>();
          const reading: Promise<void>[] = [];
          page.on("response", (response) => {
            if (!/\/months\/\d{4}-\d{2}/.test(new URL(response.url()).pathname)) return;
            reading.push(
              response
                .json()
                .then((body: { items: Item[] }) => {
                  for (const item of body.items) aspects.set(item.id, item.aspect);
                })
                .catch(() => {}),
            );
          });
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          await scrollingTo(page, 0.5);
          await settle(page);
          await Promise.all(reading);
          const seen = (await visibleTiles(page, 0, true)).slice(0, 20);
          if (seen.length < 20) throw new Error(`only ${seen.length} tiles are in view`);
          let worst = 0;
          for (const one of seen) {
            if (!aspects.has(one.id)) throw new Error(`the page's answers do not have tile ${one.id}`);
            const given = aspects.get(one.id);
            const aspect = typeof given === "number" && Number.isFinite(given) && given > 0 ? Math.min(4, Math.max(0.25, given)) : 1;
            const off = Math.abs(one.width / one.height / aspect - 1);
            worst = Math.max(worst, off);
            if (off > 0.02) throw new Error(`tile ${one.id} is ${one.width.toFixed(1)} x ${one.height.toFixed(1)} for an aspect of ${aspect}`);
          }
          report.note(`proportions: 20 tiles within ${(worst * 100).toFixed(2)} % of their aspect`);
          clean(page);
        },
      ],
      [
        "Closing the viewer brings back the tile of the photo last shown",
        async () => {
          const at = deepMonth(months);
          const items = await monthItems(api, months[at]!.month);
          const next = await monthItems(api, months[at + 1]!.month);
          const start = items.length - 3;
          const order = [...items.slice(start), ...next].map((item) => item.id);
          const page = await open("close the viewer");
          await openAt(page, server.url, months[at]!.month, order[0]!);
          await page.locator(`[data-asset="${order[0]}"]`).dblclick();
          await dialog(page).waitFor({ state: "visible" });
          for (let step = 1; step <= 4; step++) {
            await page.keyboard.press("ArrowRight");
            await until(`the photo ${step} places on`, () => (shownId(page) === order[step] ? true : undefined));
          }
          await page.keyboard.press("Escape");
          await dialog(page).waitFor({ state: "hidden" });
          const last = order[4]!;
          await until("the tile of the last photo shown to be focused", () =>
            page.evaluate(
              (id) => {
                const tile = document.querySelector<HTMLElement>(`[data-asset="${id}"]`);
                if (tile === null || document.activeElement !== tile) return undefined;
                const rect = tile.getBoundingClientRect();
                const bar = (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0;
                return rect.top >= bar - 1 && rect.bottom <= window.innerHeight + 1 ? true : undefined;
              },
              last,
            ),
          );
          clean(page);
        },
      ],
      [
        "Reload keeps the place",
        async () => {
          const page = await open("reload");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          await scrollingTo(page, 0.45);
          const carried = () => {
            const found = placeOf(page);
            return found.month !== null && found.asset !== null ? { month: found.month, asset: found.asset } : undefined;
          };
          await until("the address to carry the month and the asset", carried);
          // The address once the page has stopped writing it: what a reload reads.
          await settle(page);
          await sleep(500);
          const place = carried();
          if (place === undefined) throw new Error("the address lost its month and asset");
          const ids = new Set((await monthItems(api, place.month)).map((item) => item.id));
          await page.reload();
          await page.locator(TILES).first().waitFor({ timeout: 30000 });
          await settle(page);
          const inView = await visibleTiles(page);
          if (!inView.some((one) => ids.has(one.id))) throw new Error(`no tile of ${place.month} is in view after the reload`);
          const top = await page.evaluate(
            (id) => {
              const rect = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)?.getBoundingClientRect();
              const bar = (document.querySelector("[data-toolbar]") ?? document.querySelector("header"))?.getBoundingClientRect().bottom ?? 0;
              return rect === undefined ? null : rect.top - bar;
            },
            place.asset,
          );
          if (top === null) throw new Error(`the tile of ${place.asset} is not in the document after the reload`);
          if (top < -260 || top > 260) throw new Error(`the tile is ${Math.round(top)} px from the toolbar, more than a band`);
          report.note(`reload: ${place.month}, the tile of the address ${Math.round(top)} px below the toolbar`);
          clean(page);
        },
      ],
      [
        "Where the page is, while it scrolls",
        async () => {
          // The day of every photo, from the server: the page draws none.
          const dayOf = new Map<string, string>();
          for (const items of await Promise.all(months.map((one) => monthItems(api, one.month)))) {
            for (const item of items) if (item.captured !== undefined) dayOf.set(item.id, item.captured.slice(0, 10));
          }
          const page = await open("where the page is");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          const grid = await page.locator(TILES).first().boundingBox();
          if (grid === null) throw new Error("the first tile has no box");
          await page.mouse.move(grid.x + 20, grid.y + 20);
          // What the scrubber's label, the toolbar with the dates in view, and the photos in view show.
          const look = async () => {
            const now = await page.evaluate(() => {
              const bar = 0;
              const toolbar = document.querySelector<HTMLElement>("[data-toolbar]");
              const range = document.querySelector<HTMLElement>("[data-range]");
              const line = toolbar?.getBoundingClientRect().bottom ?? bar;
              const label = document.querySelector('[role="slider"]')?.querySelector<HTMLElement>(":scope > div > span:last-child") ?? null;
              // The photos seen under the toolbar, and those within a gap of its edges.
              const seen: string[] = [];
              const near: string[] = [];
              for (const one of Array.from(document.querySelectorAll<HTMLElement>("[data-asset]"))) {
                const rect = one.getBoundingClientRect();
                const id = one.dataset["asset"]!;
                if (rect.bottom > line + 1 && rect.top < window.innerHeight - 1) seen.push(id);
                if (rect.bottom > line - 16 && rect.top < window.innerHeight + 16) near.push(id);
              }
              const box = range?.getBoundingClientRect();
              // What is drawn at the start of the heading's text: the heading, not a photo passing under the toolbar.
              const hit = box === undefined ? null : document.elementFromPoint(box.left + 6, box.top + box.height / 2);
              return {
                bar,
                line,
                y: window.scrollY,
                toolbarTop: toolbar?.getBoundingClientRect().top ?? null,
                range:
                  range === null || box === undefined
                    ? null
                    : {
                        text: range.textContent ?? "",
                        oldest: range.dataset["oldest"] ?? "",
                        newest: range.dataset["newest"] ?? "",
                        top: box.top,
                        covered: hit !== null && toolbar !== null && !toolbar.contains(hit),
                      },
                label: label === null ? null : { text: label.textContent ?? "", opacity: Number(getComputedStyle(label).opacity) },
                seen,
                near,
              };
            });
            const days = (ids: string[]) => [...new Set(ids.map((id) => dayOf.get(id) ?? `${id} of no day`))].sort();
            return { ...now, seen: days(now.seen), near: days(now.near) };
          };
          const numbers = (text: string): string[] => [...(text.match(/\b\d{1,4}\b/g) ?? [])];
          const dayOfMonth = (day: string) => String(Number(day.slice(8, 10)));
          let checked = 0;
          let first: { line: number; top: number } | null = null;
          for (let leg = 0; leg < 6; leg++) {
            for (let step = 0; step < 8; step++) {
              await page.mouse.wheel(0, 90 + leg * 40);
              await sleep(30);
            }
            await sleep(150);
            const now = await look();
            const where = `at ${now.y}`;
            if (now.range === null) throw new Error(`no dates are named above the photos ${where}`);
            // The toolbar is held under the bar, its height kept: what is under it does not move when its text changes.
            if (now.toolbarTop === null || Math.abs(now.toolbarTop - now.bar) > 0.5) throw new Error(`the toolbar is at ${now.toolbarTop} ${where}, the bar ends at ${now.bar}`);
            first ??= { line: now.line, top: now.range.top };
            if (Math.abs(now.line - first.line) > 0.5 || Math.abs(now.range.top - first.top) > 0.5) {
              throw new Error(`the toolbar ends at ${now.line} and its dates are at ${now.range.top} ${where}, first ${first.line} and ${first.top}`);
            }
            if (now.range.covered) throw new Error(`a photo is drawn over the dates ${where}`);
            // The dates named are those of the photos in view: the newest at the top, the oldest at the bottom.
            const { oldest, newest, text } = now.range;
            if (now.seen.length === 0) throw new Error(`no photo with its day is in view ${where}`);
            if (!now.near.includes(oldest) || !now.near.includes(newest)) throw new Error(`the dates named, ${oldest} to ${newest}, are not of photos in view (${now.seen.join(", ")}) ${where}`);
            const outside = now.seen.find((day) => day < oldest || day > newest);
            if (outside !== undefined) throw new Error(`a photo of ${outside} is in view ${where}, the dates named are ${oldest} to ${newest}`);
            const said = numbers(text);
            for (const part of [dayOfMonth(oldest), dayOfMonth(newest), oldest.slice(0, 4), newest.slice(0, 4)]) {
              if (!said.includes(part)) throw new Error(`the dates read "${text}", which does not say ${part} of ${oldest} to ${newest} ${where}`);
            }
            // The scrubber's label is shown, and names a day of the photos at the top.
            if (now.label === null || now.label.opacity < 0.99) throw new Error(`the scrubber's label is ${JSON.stringify(now.label)} while the page moves`);
            const named = numbers(now.label.text);
            if (!now.near.some((day) => named.includes(dayOfMonth(day)))) throw new Error(`the label says ${now.label.text}, the photos in view are of ${now.seen.join(", ")}`);
            checked++;
          }
          // A second after the page stops, the label is gone; the dates stay.
          const stopped = performance.now();
          const still = await until("the scrubber's label to fade once the page stopped", async () => {
            const now = await look();
            return now.label !== null && now.label.opacity <= 0.01 ? now : undefined;
          }, 5000);
          const faded = performance.now() - stopped;
          // It stays a second after the last scroll, which was some 150 ms before `stopped`, and then fades in 300 ms.
          if (faded < 700) throw new Error(`the scrubber's label faded ${Math.round(faded)} ms after the page stopped, before a second`);
          if (still.range === null || still.range.text === "") throw new Error("the dates above the photos went when the page stopped");
          report.note(`where the page is: ${checked} places while scrolling, the toolbar held under the bar with the dates of the photos in view, the label "${still.label?.text}" faded ${Math.round(faded)} ms after the last check, "${still.range.text}" named at the end`);
          clean(page);
        },
      ],
      [
        "The size of the photos",
        async () => {
          const page = await open("the size of the photos");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          const slider = page.getByRole("slider", { name: timelineWords.size });
          // The photo seen at the top: the first whose middle is under the toolbar; where it is from the toolbar's bottom,
          // and how high it is; where the page can go.
          const atTop = (id?: string) =>
            page.evaluate((wanted) => {
              const line = document.querySelector("[data-toolbar]")?.getBoundingClientRect().bottom ?? 0;
              const end = document.documentElement.scrollHeight - window.innerHeight;
              for (const one of Array.from(document.querySelectorAll<HTMLElement>("[data-asset]"))) {
                const rect = one.getBoundingClientRect();
                if (wanted === undefined ? rect.top + rect.height / 2 >= line : one.dataset["asset"] === wanted) {
                  return { id: one.dataset["asset"] ?? "", top: rect.top - line, height: rect.height, y: window.scrollY, end };
                }
              }
              return null;
            }, id);
          const moved: string[] = [];
          // At each place, the photo seen when the size first changes is the one kept through every change after it while
          // the page is not moved: the size set to 1.8, 0.6 and 1, then dragged with the mouse to the slider's right end and
          // to its left end, a size at each step (photos of the row above flow into its row before it, as the size changes).
          // Each change leaves it less than its row from its place: the same share of it under the toolbar.
          for (const [where, fraction] of [["at the top", 0], ["in the middle", 0.5], ["at the end", 1]] as const) {
            // Each place begins at the usual size: at the end, 0.6 is then smaller than the size the page came there with.
            await slider.fill("1");
            await settle(page);
            await scrollingTo(page, fraction);
            await settle(page);
            const seen = await atTop();
            if (seen === null) throw new Error(`no photo is in view ${where}`);
            // Its place: the share of it under the toolbar, or, wholly below it, how far below its top is.
            const share = Math.min(1, Math.max(0, -seen.top / seen.height));
            const check = async (change: string) => {
              const after = await atTop(seen.id);
              if (after === null) throw new Error(`the photo at the top ${where} is not in the document after ${change}`);
              // How far it is from its place, at the height it has now.
              const delta = after.top - (share > 0 ? -share * after.height : seen.top);
              // Where its place needs the page past an end of the list, the page stops there: at the end the photo is lower,
              // and in view; at the top, higher.
              const atEnd = after.y >= after.end - 1 && delta > 0;
              const atStart = after.y <= 0 && delta < 0;
              if (atEnd ? after.top + after.height > (await page.viewportSize())!.height : !atStart && Math.abs(delta) >= after.height) {
                throw new Error(`the photo at the top ${where} is ${Math.round(delta)} px from its place after ${change}, its row is ${Math.round(after.height)} px high`);
              }
              moved.push(`${where}, ${change}: ${Math.round(delta)} px${atEnd ? " (the page at its end)" : atStart ? " (the page at its top)" : ""}`);
            };
            for (const value of ["1.8", "0.6", "1"]) {
              await slider.fill(value);
              await settle(page);
              await check(value);
            }
            for (const [to, wanted] of [["right", "1.8"], ["left", "0.6"]] as const) {
              const box = await slider.boundingBox();
              if (box === null) throw new Error("the slider has no box");
              const value = Number(await slider.inputValue());
              const from = box.x + 6 + ((value - 0.6) / 1.2) * (box.width - 12);
              const end = to === "right" ? box.x + box.width - 1 : box.x + 1;
              await page.mouse.move(from, box.y + box.height / 2);
              await page.mouse.down();
              for (let step = 1; step <= 12; step++) {
                await page.mouse.move(from + ((end - from) * step) / 12, box.y + box.height / 2);
                await sleep(40);
              }
              await page.mouse.up();
              await settle(page);
              if ((await slider.inputValue()) !== wanted) throw new Error(`the drag to the ${to} left the size at ${await slider.inputValue()}, not ${wanted}`);
              await check(`dragged to ${wanted}`);
            }
          }
          // Kept in the browser: a reload lays the rows out at the size chosen.
          await slider.fill("1.4");
          await settle(page);
          await page.reload();
          await page.locator(TILES).first().waitFor();
          await settle(page);
          const kept = await page.getByRole("slider", { name: timelineWords.size }).inputValue();
          if (kept !== "1.4") throw new Error(`after a reload the size is ${kept}, not 1.4`);
          await page.getByRole("slider", { name: timelineWords.size }).fill("1");
          await settle(page);
          report.note(`the photo at the top as the size changes: ${moved.join("; ")}; the size kept across a reload`);
          clean(page);
        },
      ],
      [
        "At rest the years leave the photos under them to the pointer, and take it at the very edge",
        async () => {
          /** What takes a press this far from the window's right edge, half way down. */
          const at = (page: RecordingPage, right: number) =>
            page.evaluate((from) => {
              const hit = document.elementFromPoint(document.documentElement.clientWidth - from, window.innerHeight / 2);
              return hit?.closest('[role="slider"]') ? "slider" : hit?.closest("[data-asset]") ? "photo" : (hit?.tagName ?? "nothing");
            }, right);
          for (const [name, options, edge] of [
            ["edge", DESKTOP, "slider"],
            ["edge, touch", { viewport: { width: 820, height: 1180 }, hasTouch: true, isMobile: true }, "photo"],
          ] as const) {
            const page = await open(name, options);
            await page.goto(`${server.url}/photos/${SLUG}`);
            await page.locator(TILES).first().waitFor();
            await settle(page);
            if (options === DESKTOP) await page.mouse.move(600, 450);
            await until(`${name}: a photo 30 px from the edge`, async () => ((await at(page, 30)) === "photo" ? true : undefined), 5000);
            // A phone's tab and a tablet's years come with a scroll alone; the rows may end short of the edge by their gap.
            const found = await at(page, 10);
            if (found !== edge) throw new Error(`${name}: at rest the ${found} takes a press at the window's edge, not the ${edge}`);
            clean(page);
          }
        },
      ],
      [
        "Hiding the sidebar and showing it keep the photo at the top",
        async () => {
          const page = await open("sidebar");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          await scrollingTo(page, 0.5);
          await settle(page);
          const top = async () => (await visibleTiles(page, 60))[0];
          const before = await top();
          if (before === undefined) throw new Error("no tile in view");
          for (const button of [shellWords.hideSidebar, shellWords.showSidebar]) {
            await page.getByRole("button", { name: button, exact: true }).click();
            await settle(page);
            const seen = (await visibleTiles(page)).find((one) => one.id === before.id);
            if (seen === undefined) throw new Error(`after "${button}" the photo that was at the top is out of view`);
            if (Math.abs(seen.top - before.top) > 60) throw new Error(`"${button}" moved the photo at the top by ${Math.round(seen.top - before.top)} px`);
          }
          clean(page);
        },
      ],
      [
        "375 px with touch",
        async () => {
          const page = await open("phone", PHONE);
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          await scrollingTo(page, 0.3);
          await settle(page);
          const before = await until("the address to carry a month", () => placeOf(page).month ?? undefined);
          // The tab shows while the page scrolls; it is taken hold of at once, with a finger.
          await page.evaluate(() => window.scrollBy({ top: 40, behavior: "instant" }));
          const tab = await page.getByRole("slider", { name: timelineWords.scrubber }).boundingBox();
          if (tab === null) throw new Error("the month tab has no box");
          const x = tab.x + tab.width - 20;
          const y = tab.y + tab.height / 2;
          const touch = await page.context().newCDPSession(page);
          const send = (type: "touchStart" | "touchMove" | "touchEnd", at: number) => touch.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y: at }] });
          await send("touchStart", y);
          const held = await page.evaluate(() => window.scrollY);
          for (let step = 1; step <= 8; step++) {
            await send("touchMove", y + step * 25);
            await sleep(30);
          }
          const moved = await page.evaluate(() => window.scrollY);
          await send("touchEnd", 0);
          if (Math.abs(moved - held) > 1) throw new Error(`the page scrolled ${moved - held} px while the tab was dragged`);
          await until("the month to change", () => {
            const found = placeOf(page).month;
            return found !== null && found !== before ? found : undefined;
          }, 30000);
          await settle(page);
          // Open a photo with a tap, close it with its button; open another and go back with the browser.
          // The first tap is at a photo's top left corner, where its check is drawn once anything is selected: while
          // nothing is, the check takes no tap, and the tap opens the photo.
          const corners = async () =>
            (await visibleTiles(page, 90)).map((one) => ({ id: one.id, x: one.left + 22, y: one.top + 22 }));
          const [corner] = await corners();
          if (corner === undefined) throw new Error("no tile in view to tap at its corner");
          const under = await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.closest("[data-asset]")?.getAttribute("data-asset") ?? null, [corner.x, corner.y] as const);
          if (under !== corner.id) throw new Error(`the corner of ${corner.id} takes a tap: ${under} is under it`);
          await page.touchscreen.tap(corner.x, corner.y);
          await dialog(page).waitFor({ state: "visible" });
          if (!new URL(page.url()).pathname.endsWith(`/${under}`)) throw new Error(`a tap at the corner of ${under} opened ${page.url()}`);
          await dialog(page).getByRole("button", { name: viewerWords.back }).click();
          await dialog(page).waitFor({ state: "hidden" });
          await page.locator(`[data-asset="${under}"]`).waitFor();
          await settle(page);
          const [middle] = await visibleTiles(page, 90);
          if (middle === undefined) throw new Error("no tile in view to tap");
          await page.touchscreen.tap(middle.left + middle.width / 2, middle.top + middle.height / 2);
          await dialog(page).waitFor({ state: "visible" });
          await page.goBack();
          await dialog(page).waitFor({ state: "hidden" });
          await settle(page);
          // A long press at a photo's corner selects that photo, and only it: its check takes taps from then on, but not
          // the end of that touch.
          const [pressed] = await corners();
          if (pressed === undefined) throw new Error("no tile in view to hold on");
          await touch.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: pressed.x, y: pressed.y }] });
          await sleep(700);
          await touch.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
          await page.getByText(say(organiseWords.selected, { count: 1 }), { exact: true }).waitFor();
          await sleep(300);
          await page.getByText(say(organiseWords.selected, { count: 1 }), { exact: true }).waitFor({ timeout: 1000 });
          await page.getByRole("button", { name: organiseWords.clear }).click();
          await page.getByText(say(organiseWords.selected, { count: 1 }), { exact: true }).waitFor({ state: "hidden" });
          if (!/^\/photos\/[^/]+$/.test(new URL(page.url()).pathname)) throw new Error(`going back left ${page.url()}`);
          clean(page);
        },
      ],
      [
        "Keyboard only",
        async () => {
          const page = await open("keyboard");
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          const focused = () => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset["asset"] ?? null);
          let reached = false;
          for (let press = 0; press < 20 && !reached; press++) {
            await page.keyboard.press("Tab");
            reached = (await focused()) !== null;
          }
          if (!reached) throw new Error("Tab did not reach a tile in 20 presses");
          const start = await focused();
          // Each arrow moves the focus to another tile, not out of the grid.
          const movedFrom = (from: string | null) => async () => {
            const now = await focused();
            return now !== null && now !== from ? now : undefined;
          };
          await page.keyboard.press("ArrowRight");
          const right = await until("the focus to move right", movedFrom(start));
          await page.keyboard.press("ArrowDown");
          const opened = await until("the focus to move down", movedFrom(right));
          const length = await page.evaluate(() => history.length);
          await page.keyboard.press("Enter");
          await dialog(page).waitFor({ state: "visible" });
          await sleep(400);
          const grown = (await page.evaluate(() => history.length)) - length;
          if (grown !== 1) throw new Error(`Enter added ${grown} history entries, not one`);
          await page.keyboard.press("Escape");
          await dialog(page).waitFor({ state: "hidden" });
          await until("the focus to be back on the tile", async () => ((await focused()) === opened ? true : undefined));
          // The tile Tab comes back to, 20 px of it under the toolbar, is scrolled by the browser to clear the toolbar.
          const line = () => page.evaluate(() => document.querySelector("[data-toolbar]")!.getBoundingClientRect().bottom);
          const topOf = (id: string | null) => page.evaluate((one) => document.querySelector(`[data-asset="${one}"]`)!.getBoundingClientRect().top, id);
          // Search is the last thing in the toolbar, before the photos.
          await page.locator("[data-toolbar] :is(button, input)").last().focus();
          await page.evaluate((by) => window.scrollBy({ top: by, behavior: "instant" }), (await topOf(opened)) - ((await line()) - 20));
          await settle(page);
          if ((await topOf(opened)) >= (await line())) throw new Error("the tile is not under the toolbar to begin with");
          await page.keyboard.press("Tab");
          await until("the focus to come back to the tile", async () => ((await focused()) === opened ? true : undefined));
          await settle(page);
          const under = (await line()) - (await topOf(opened));
          if (under > 1) throw new Error(`the tile Tab reached is ${under} px under the toolbar`);
          clean(page);
        },
      ],
      [
        "The undated timeline",
        async () => {
          const page = await open("undated");
          await page.goto(`${server.url}/no-date/${SLUG}`);
          await page.locator(TILES).first().waitFor();
          await settle(page);
          const found = await page.evaluate(() => ({ times: document.querySelectorAll("time").length, sliders: document.querySelectorAll('[role="slider"]').length }));
          if (found.times > 0) throw new Error(`${found.times} <time> heading(s) on the undated timeline`);
          if (found.sliders > 0) throw new Error("the undated timeline has a slider");
          clean(page);
        },
      ],
      [
        "No page went wrong",
        async () => {
          // Each scenario's page was held to the same rules (no console error, policy violation or request elsewhere) when it ended.
          if (pages.length < 10) throw new Error(`only ${pages.length} pages were recorded`);
          for (const page of pages) clean(page);
          report.exercised(`${pages.length} pages: no console error, no policy violation, no request to another host`);
        },
      ],
    ]);
  } finally {
    await browser.close();
    await server.stop();
  }
}
