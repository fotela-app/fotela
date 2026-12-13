import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { formatDayHeading, formatMoment } from "../i18n";
import { BAR, parsePlace } from "./timeline/place";
import { Timeline } from "./Timeline";

type Entry = { id: string; captured: string; aspect?: number; mime?: string; name?: string };
const entry = (e: Entry) => ({ mime: "image/jpeg", version: "v1", thumb: true, ...e });

// ---- the window: happy-dom has no layout, so its width, height and scroll position are the test's ----
const WIDTH = 1000;
let y = 0;
/** As in a browser, the position changes at once and the scroll event comes after. */
function moveTo(to: number) {
  y = Math.max(0, to);
  queueMicrotask(() => window.dispatchEvent(new Event("scroll")));
}

// ---- the server: the months, and the items of each ------------------------------------------------
let months: { month: string; count: number }[] = [];
let items: Record<string, ReturnType<typeof entry>[]> = {};
let monthsStatus = 200;
let calls: string[] = [];
function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      calls.push(path);
      const url = new URL(path, "http://x");
      if (url.pathname === "/api/v1/libraries/family/months") {
        return new Response(JSON.stringify(monthsStatus === 200 ? { months } : { error: "x" }), { status: monthsStatus });
      }
      const month = /^\/api\/v1\/libraries\/family\/months\/(\d{4}-\d{2})$/.exec(url.pathname)?.[1];
      if (month !== undefined) return new Response(JSON.stringify({ items: items[month] ?? [], more: false }), { status: 200 });
      return new Response(JSON.stringify({ error: "none" }), { status: 404 });
    }),
  );
}
/** The months whose items were asked for, in the order they were. */
const monthCalls = () =>
  calls.map((call) => /\/months\/(\d{4}-\d{2})\?/.exec(call)?.[1]).filter((month): month is string => month !== undefined);

/** `count` months back from December 2024, newest first, each of `per` photos taken on its first day. */
function library(count: number, per: number) {
  months = [];
  items = {};
  for (let index = 0; index < count; index++) {
    const year = 2024 - Math.floor(index / 12);
    const month = `${year}-${String(12 - (index % 12)).padStart(2, "0")}`;
    months.push({ month, count: per });
    items[month] = Array.from({ length: per }, (_, n) =>
      entry({ id: `m${month.replace("-", "")}n${n}`, captured: `${month}-01T${String(23 - (n % 24)).padStart(2, "0")}:00:00` }),
    );
  }
}

let client: QueryClient;
function start(at = "/photos/family") {
  const root = createRootRoute({ component: Outlet });
  const photos = createRoute({
    getParentRoute: () => root,
    path: "/photos/$slug",
    validateSearch: parsePlace,
    component: () => <Timeline slug="family" undated={false} />,
  });
  const photo = createRoute({ getParentRoute: () => photos, path: "$assetId", component: () => <p>the viewer</p> });
  const router = createRouter({
    routeTree: root.addChildren([photos.addChildren([photo])]),
    history: createMemoryHistory({ initialEntries: [at] }),
    defaultPreload: false,
    // As the page's router: the timeline keeps its own place.
    scrollRestoration: ({ location }) => !location.pathname.startsWith("/photos/"),
  });
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return router;
}

beforeEach(() => {
  y = 0;
  calls = [];
  monthsStatus = 200;
  library(3, 4);
  client = createQueryClient();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private callback: ResizeObserverCallback;
      constructor(callback: ResizeObserverCallback) {
        this.callback = callback;
      }
      observe(element: Element) {
        this.callback([{ target: element, contentRect: { width: WIDTH } } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
  Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
  vi.spyOn(window, "scrollTo").mockImplementation(((x: number | ScrollToOptions, to?: number) => {
    moveTo(typeof x === "number" ? (to ?? 0) : (x.top ?? y));
  }) as typeof window.scrollTo);
  vi.spyOn(window, "scrollBy").mockImplementation(((x: number | ScrollToOptions, by?: number) => {
    moveTo(y + (typeof x === "number" ? (by ?? 0) : (x.top ?? 0)));
  }) as typeof window.scrollBy);
  serve();
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);
const tile = (id: string) => document.querySelector<HTMLElement>(`[data-asset="${id}"]`);
const px = (value: string) => Number.parseFloat(value);

describe("the dated timeline", () => {
  it("reads the months first, and then only the months near the top", async () => {
    // Estimated at 1273 px each in a window of 800: only the first few meet three screens below the top.
    library(24, 30);
    start();
    await waitFor(() => expect(tile("m202412n0")).not.toBeNull());
    await new Promise((done) => setTimeout(done, 50));
    // The libraries aside (the toolbar names the one shown), the months come first.
    expect(calls.find((call) => call !== "/api/v1/libraries")).toBe("/api/v1/libraries/family/months");
    const fetched = monthCalls();
    expect(fetched[0]).toBe("2024-12");
    expect(fetched.length).toBeLessThanOrEqual(5);
    expect(fetched).toEqual(months.slice(0, fetched.length).map((one) => one.month));
    expect(new Set(fetched).size).toBe(fetched.length);
  });

  it("gives each tile its asset and its name, links it to the viewer, and heads each day for a screen reader", async () => {
    months = [{ month: "2024-03", count: 3 }];
    items = {
      "2024-03": [
        entry({ id: "a", captured: "2024-03-02T10:30:00" }),
        entry({ id: "b", captured: "2024-03-02T09:00:00", name: "IMG_0001.jpg" }),
        entry({ id: "c", captured: "2024-03-01T09:00:00" }),
      ],
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
    const a = screen.getByRole("link", { name: `JPEG, ${formatMoment("2024-03-02T10:30:00")!}` });
    expect(a.getAttribute("href")).toBe("/photos/family/a");
    expect(a.dataset["asset"]).toBe("a");
    expect(a.querySelector("img")?.getAttribute("src")).toBe("/t/a/256?v=v1");
    const headings = screen.getAllByRole("heading", { level: 2 });
    expect(headings.map((h) => h.textContent)).toEqual([
      formatDayHeading("2024-03-02T10:30:00", true),
      formatDayHeading("2024-03-01T09:00:00", false),
    ]);
    expect(headings.map((h) => h.querySelector("time")?.getAttribute("datetime"))).toEqual(["2024-03-02", "2024-03-01"]);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Photos");
  });

  it("makes the tile of a picture half as wide as high twice as tall as wide, and the tile of one of unknown size square", async () => {
    months = [{ month: "2024-03", count: 3 }];
    items = {
      // Three in one row, the next day's beside the first day's two.
      "2024-03": [
        entry({ id: "tall", captured: "2024-03-02T10:30:00", aspect: 0.5 }),
        entry({ id: "wide", captured: "2024-03-02T09:30:00", aspect: 2 }),
        entry({ id: "plain", captured: "2024-03-01T10:30:00" }),
      ],
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["tall", "wide", "plain"]));
    const tall = tile("tall")!;
    expect(px(tall.style.width)).toBeGreaterThan(0);
    expect(px(tall.style.height)).toBe(2 * px(tall.style.width));
    const plain = tile("plain")!;
    expect(px(plain.style.height)).toBe(px(plain.style.width));
    expect(plain.className).not.toContain("aspect-square");
  });

  it("writes the month and the first photo in view in the address once scrolling stops, and nothing at the top", async () => {
    library(3, 30);
    const router = start();
    await waitFor(() => expect(tile("m202412n7")).not.toBeNull());
    // The first band is a row of seven (139, and 4 below); the second starts at 143, its photos under the line at 256.
    act(() => moveTo(200));
    expect(router.state.location.search).toEqual({});
    await waitFor(() => expect(router.state.location.search).toEqual({ month: "2024-12", asset: "m202412n7" }));
    await new Promise((done) => setTimeout(done, 1100));
    act(() => moveTo(0));
    await waitFor(() => expect(router.state.location.search).toEqual({}));
  });

  it("opens a month far back from the address without reading the months between", async () => {
    library(132, 30);
    start("/photos/family?month=2019-06&asset=m201906n9");
    await waitFor(() => expect(tile("m201906n9")).not.toBeNull());
    await new Promise((done) => setTimeout(done, 50));
    const fetched = monthCalls();
    expect(fetched).toContain("2019-06");
    // Only months next to it: two screens above and three below are a few months of estimated height.
    for (const month of fetched) expect(month >= "2019-01" && month <= "2019-09").toBe(true);
    expect(fetched).not.toContain("2024-12");
    // The document holds the bands near the window only: a few screens of tiles, none of the newest months.
    expect(tiles().length).toBeLessThan(120);
    expect(tiles().some((id) => id?.startsWith("m202412"))).toBe(false);
  });

  it("keeps the photo at the top of the window where it is while the months above it arrive and are applied", async () => {
    library(132, 30);
    start("/photos/family?month=2019-06&asset=m201906n9");
    await waitFor(() => expect(tile("m201906n9")).not.toBeNull());
    // Where the tile is in the window: its band's offset in the list, its own in the band, less the position.
    const onScreen = () => {
      const link = tile("m201906n9")!;
      const band = link.parentElement!;
      const shift = /translateY\((-?[\d.]+)px\)/.exec(band.style.transform)?.[1];
      return Number(shift) + px(link.style.top) - y;
    };
    const first = onScreen();
    expect(first).toBeGreaterThanOrEqual(BAR);
    // The months above, July and August, are read while it lands; they wait for scrolling to stop and are applied then.
    await waitFor(() => expect(monthCalls()).toContain("2019-08"));
    await new Promise((done) => setTimeout(done, 400));
    expect(tiles()).toContain("m201907n29");
    expect(onScreen()).toBe(first);
  });

  /** Lands on June 2019, lets the months around it settle, puts a finger down and moves up until a month above is read. */
  async function holdAMonthAbove(): Promise<string> {
    library(132, 30);
    start("/photos/family?month=2019-06&asset=m201906n9");
    await waitFor(() => expect(tile("m201906n9")).not.toBeNull());
    await new Promise((done) => setTimeout(done, 400));
    act(() => window.dispatchEvent(new Event("touchstart")));
    const read = new Set(monthCalls());
    for (let step = 0; step < 40; step++) {
      act(() => moveTo(y - 100));
      await new Promise((done) => setTimeout(done, 30));
      const fresh = monthCalls().find((month) => !read.has(month));
      if (fresh !== undefined) {
        await new Promise((done) => setTimeout(done, 50));
        return fresh;
      }
    }
    throw new Error("no month above was read");
  }
  /** Where a tile is from the top of the window. */
  const onScreen = (id: string) => {
    const link = tile(id)!;
    const shift = /translateY\((-?[\d.]+)px\)/.exec(link.parentElement!.style.transform)?.[1];
    return Number(shift) + px(link.style.top) - y;
  };
  const scrolls = () => vi.mocked(window.scrollTo).mock.calls.length + vi.mocked(window.scrollBy).mock.calls.length;

  it("holds a month read wholly above the window while a finger is down, and applies it when the finger lifts without moving the photos", async () => {
    const month = await holdAMonthAbove();
    const ids = month.replace("-", "");
    // Its tiles are not laid out and nothing set the scroll position while the finger was down.
    const shown = tiles().find((id) => id !== undefined && onScreen(id) >= BAR && onScreen(id) < 800)!;
    const where = onScreen(shown);
    const count = scrolls();
    await new Promise((done) => setTimeout(done, 300));
    expect(scrolls()).toBe(count);
    expect(tiles().some((id) => id?.startsWith(`m${ids}`))).toBe(false);
    // Lifted: it is applied once scrolling has stopped, and the photo in view has not moved.
    act(() => window.dispatchEvent(new Event("touchend")));
    await waitFor(() => expect(scrolls()).toBeGreaterThan(count));
    await new Promise((done) => setTimeout(done, 50));
    expect(onScreen(shown)).toBe(where);
  });

  it("applies a held month as soon as the window reaches it, with the finger still down", async () => {
    const month = await holdAMonthAbove();
    const ids = month.replace("-", "");
    expect(tiles().some((id) => id?.startsWith(`m${ids}`))).toBe(false);
    // Up by more than the two screens it was read ahead: the top of the window is inside it.
    act(() => moveTo(y - 1700));
    await waitFor(() => expect(tiles().some((id) => id?.startsWith(`m${ids}`))).toBe(true));
  });

  it("leaves a jump to a month that cannot be read where it landed, and does not pull the page back to it", async () => {
    library(132, 30);
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) =>
      String(path).includes("/months/2019-06") ? new Response(JSON.stringify({ error: "x" }), { status: 500 }) : ok(path),
    );
    start("/photos/family?month=2019-06");
    await screen.findByRole("button", { name: "Try again" });
    // Moved by the scroll bar (no touch, wheel or key): the newest months are read and laid out where the person is.
    act(() => moveTo(0));
    await waitFor(() => expect(tile("m202412n0")).not.toBeNull());
    await new Promise((done) => setTimeout(done, 50));
    expect(y).toBe(0);
  });

  it("goes to the nearest older month when the address names one that is not in the list", async () => {
    library(24, 4);
    months = months.filter((one) => one.month !== "2024-06");
    start("/photos/family?month=2024-06");
    await waitFor(() => expect(tile("m202405n0")).not.toBeNull());
    expect(monthCalls()).toContain("2024-05");
    expect(monthCalls()).not.toContain("2024-06");
  });

  it("makes the timeline inert while the viewer is open, and focuses the tile of the photo last shown when it closes", async () => {
    library(132, 30);
    const router = start();
    await waitFor(() => expect(tile("m202412n1")).not.toBeNull());
    fireEvent.click(tile("m202412n1")!);
    await screen.findByText("the viewer");
    expect(tile("m202412n1")?.closest("[inert]")).not.toBeNull();
    // The viewer stepped far away: the photo last shown is of June 2019, a month the timeline has not read.
    client.setQueryData(["asset", "m201906n9"], entry({ id: "m201906n9", captured: "2019-06-01T14:00:00" }));
    await act(() => router.navigate({ to: "/photos/$slug/$assetId", params: { slug: "family", assetId: "m201906n9" }, replace: true }));
    await act(() => router.navigate({ to: "/photos/$slug", params: { slug: "family" } }));
    await waitFor(() => expect(screen.queryByText("the viewer")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(tile("m201906n9")));
    expect(document.querySelector("[inert]")).toBeNull();
    expect(monthCalls()).toContain("2019-06");
    expect(monthCalls()).not.toContain("2022-06");
  });

  it("focuses the tile again when the viewer closes on a photo in view, without scrolling", async () => {
    library(3, 30);
    const router = start();
    // The second row, from 187 to 327: below the bar and inside the window.
    await waitFor(() => expect(tile("m202412n8")).not.toBeNull());
    await act(() => router.navigate({ to: "/photos/$slug/$assetId", params: { slug: "family", assetId: "m202412n8" } }));
    await screen.findByText("the viewer");
    const scrolls = vi.mocked(window.scrollTo).mock.calls.length;
    await act(() => router.navigate({ to: "/photos/$slug", params: { slug: "family" } }));
    await waitFor(() => expect(document.activeElement).toBe(tile("m202412n8")));
    expect(vi.mocked(window.scrollTo).mock.calls.length).toBe(scrolls);
  });

  it("keeps a tile's link to the viewer with the place in the address", async () => {
    library(3, 30);
    start("/photos/family?month=2024-11&asset=m202411n3");
    await waitFor(() => expect(tile("m202411n3")).not.toBeNull());
    expect(tile("m202411n3")!.getAttribute("href")).toBe("/photos/family/m202411n3?month=2024-11&asset=m202411n3");
  });

  it("shows the skeleton while the months are on their way", async () => {
    vi.stubGlobal("fetch", vi.fn(() => new Promise(() => {})));
    start();
    const busy = await waitFor(() => {
      const found = document.querySelector("[aria-busy=true]");
      expect(found).not.toBeNull();
      return found as HTMLElement;
    });
    expect(within(busy).getByText("Loading")).toBeTruthy();
  });

  it("shows the error and Try again when the months cannot be read, and the tiles after it works", async () => {
    monthsStatus = 500;
    start();
    const retry = await screen.findByRole("button", { name: "Try again" });
    monthsStatus = 200;
    fireEvent.click(retry);
    await waitFor(() => expect(tiles()).toContain("m202412n0"));
  });

  it("shows Try again inside a month that cannot be read, and its tiles after it works", async () => {
    months = [{ month: "2024-03", count: 1 }];
    items = {};
    const ok = vi.mocked(fetch).getMockImplementation()!;
    let broken = true;
    vi.mocked(fetch).mockImplementation(async (path) =>
      broken && String(path).includes("/months/2024-03") ? new Response(JSON.stringify({ error: "x" }), { status: 500 }) : ok(path),
    );
    start();
    const retry = await screen.findByRole("button", { name: "Try again" });
    expect(screen.getByRole("alert")).toBeTruthy();
    broken = false;
    items = { "2024-03": [entry({ id: "a", captured: "2024-03-01T10:00:00" })] };
    fireEvent.click(retry);
    await waitFor(() => expect(tiles()).toEqual(["a"]));
  });

  it("draws the skeleton as several grey tiles while the months are on their way", async () => {
    vi.stubGlobal("fetch", vi.fn(() => new Promise(() => {})));
    start();
    const busy = await waitFor(() => {
      const found = document.querySelector("[aria-busy=true]");
      expect(found).not.toBeNull();
      return found as HTMLElement;
    });
    await waitFor(() => expect(busy.querySelectorAll(".animate-pulse").length).toBeGreaterThan(3));
  });

  it("lets Tab reach one tile only, and the arrow keys move the focus to the next tile", async () => {
    start();
    await waitFor(() => expect(tiles()).toContain("m202412n0"));
    const stops = Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0);
    expect(stops).toHaveLength(1);
    stops[0]!.focus();
    const first = document.activeElement as HTMLElement;
    const ids = tiles();
    fireEvent.keyDown(first, { key: "ArrowRight" });
    await waitFor(() => expect(document.activeElement).toBe(tile(ids[ids.indexOf(first.dataset["asset"]!) + 1]!)));
    expect(Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0)).toHaveLength(1);
  });

  it("opens the viewer with Space on the focused tile", async () => {
    const router = start();
    await waitFor(() => expect(tiles()).toContain("m202412n0"));
    const first = tile("m202412n0")!;
    first.focus();
    fireEvent.keyDown(first, { key: " " });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family/m202412n0"));
  });

  it("opens the viewer with Enter on the focused tile", async () => {
    const router = start();
    await waitFor(() => expect(tiles()).toContain("m202412n0"));
    const first = tile("m202412n0")!;
    first.focus();
    fireEvent.keyDown(first, { key: "Enter" });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family/m202412n0"));
  });

  it("gives Tab's one stop to the first tile in view once the tile focused last has left the document", async () => {
    library(24, 30);
    start();
    await waitFor(() => expect(tile("m202412n0")).not.toBeNull());
    tile("m202412n0")!.focus();
    act(() => moveTo(6000));
    await waitFor(() => expect(tile("m202412n0")).toBeNull());
    const shift = (band: HTMLElement) => Number(/translateY\((-?[\d.]+)px\)/.exec(band.style.transform)?.[1]);
    await waitFor(() => {
      const bands = [...new Set(Array.from(document.querySelectorAll<HTMLElement>("[data-asset]"), (el) => el.parentElement!))];
      const inView = bands.filter((band) => shift(band) + px(band.style.height) > y + BAR).sort((a, b) => shift(a) - shift(b))[0];
      const stops = Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0);
      expect(stops).toEqual([inView!.querySelector("[data-asset]")]);
    });
  });

  it("moves the focus into the next month with ArrowDown on a month's last band, once that month arrives after another", async () => {
    library(24, 30);
    let release!: () => void;
    const held = new Promise<void>((done) => {
      release = done;
    });
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (String(path).includes("/months/2024-11")) await held;
      return ok(path);
    });
    start();
    // December is five rows of seven and two; November is wanted but held.
    await waitFor(() => expect(tile("m202412n29")).not.toBeNull());
    await waitFor(() => expect(monthCalls()).toContain("2024-10"));
    await new Promise((done) => setTimeout(done, 50));
    const from = tile("m202412n29")!;
    from.focus();
    fireEvent.keyDown(from, { key: "ArrowDown" });
    // Another month changes first: the key waits on for November.
    act(() => client.setQueryData(["timeline", "family", "month", "2024-10"], [...items["2024-10"]!]));
    await new Promise((done) => setTimeout(done, 50));
    release();
    // December's last two join November's first row, nine across; under the second of them is the second tile of
    // November's next row, seven across.
    await waitFor(() => expect(document.activeElement).toBe(tile("m202411n8")));
  });

  /** December laid out, November failing (`late`: only after the key), ArrowDown from December's last band. */
  async function keyIntoAFailingMonth(late: boolean) {
    library(24, 30);
    let broken = true;
    let release!: () => void;
    const held = new Promise<void>((done) => {
      release = done;
    });
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (!broken || !String(path).includes("/months/2024-11")) return ok(path);
      if (late) await held;
      return new Response(JSON.stringify({ error: "x" }), { status: 500 });
    });
    start();
    await waitFor(() => expect(tile("m202412n29")).not.toBeNull());
    if (!late) await screen.findByRole("button", { name: "Try again" });
    const from = tile("m202412n29")!;
    from.focus();
    fireEvent.keyDown(from, { key: "ArrowDown" });
    release();
    const retry = await screen.findByRole("button", { name: "Try again" });
    // Moved back by the scroll bar (no touch, wheel or key), and then November is read after all.
    act(() => moveTo(0));
    await new Promise((done) => setTimeout(done, 50));
    broken = false;
    fireEvent.click(retry);
    await waitFor(() => expect(tile("m202411n1")).not.toBeNull());
    await new Promise((done) => setTimeout(done, 50));
    expect(y).toBe(0);
    expect(document.activeElement).not.toBe(tile("m202411n1"));
  }

  it("does not wait with a key for a month that has failed, so that reading it later leaves the page where it is", async () => {
    await keyIntoAFailingMonth(false);
  });

  it("gives up a key waiting for a month that then fails, so that reading it later leaves the page where it is", async () => {
    await keyIntoAFailingMonth(true);
  });

  it("says that there is nothing yet", async () => {
    months = [];
    start();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Nothing here yet."));
  });

  it("does not throw when its queries are reset after a 401", async () => {
    start();
    await waitFor(() => expect(tiles()).toContain("m202412n0"));
    await act(async () => {
      for (const query of client.getQueryCache().getAll()) query.reset();
    });
    expect(document.querySelector("main")).not.toBeNull();
  });
});
