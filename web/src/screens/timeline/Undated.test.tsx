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
import { createQueryClient, listenForFocus } from "../../api/queries";
import { formatMoment, t } from "../../i18n";
import { selection } from "../../organise/selection";
import { useEscapeClears } from "../../organise/SelectionBar";
import { doubleClick, mouseClick, tap } from "./clicks.test-utils";
import { BAR } from "./place";
import { toolbarHeight } from "./toolbar.test-utils";
import { Undated } from "./Undated";

type Entry = {
  id: string;
  aspect?: number;
  mime?: string;
  captured?: string;
  name?: string;
  thumb?: boolean;
  duration_ms?: number;
  live_video?: boolean;
  favorite?: boolean;
};
const entry = (e: Entry) => ({ mime: "image/jpeg", version: "v1", thumb: true, ...e });

// ---- the window: happy-dom has no layout, so its width, height and scroll position are the test's ----
const WIDTH = 1000;
let y = 0;
/** As in a browser, the position changes at once and the scroll event comes after, if it changed. */
function moveTo(to: number) {
  const next = Math.max(0, to);
  if (next === y) return;
  y = next;
  queueMicrotask(() => window.dispatchEvent(new Event("scroll")));
}

// ---- the server -------------------------------------------------------------
let pages: Record<string, { body?: unknown; status?: number }> = {};
let calls: string[] = [];
function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      calls.push(path);
      const after = new URL(path, "http://x").searchParams.get("after") ?? "";
      const page = pages[after] ?? { status: 404, body: { error: "none" } };
      return new Response(JSON.stringify(page.body ?? {}), { status: page.status ?? 200 });
    }),
  );
}
const timelineCalls = () => calls.filter((call) => call.includes("/timeline"));

let client: QueryClient;
// The page frame's Escape, which clears the selection.
function EscapeClears() {
  useEscapeClears();
  return null;
}

/** `frame`: the page frame's Escape beside the grid. */
function start(at = "/no-date/family", scrollRestoration = false, frame = false) {
  const root = createRootRoute({ component: Outlet });
  const noDate = createRoute({
    getParentRoute: () => root,
    path: "/no-date/$slug",
    component: () => (
      <>
        {frame ? <EscapeClears /> : null}
        <Undated slug="family" />
      </>
    ),
  });
  const asset = createRoute({ getParentRoute: () => noDate, path: "$assetId", component: () => <p>the viewer</p> });
  const router = createRouter({
    routeTree: root.addChildren([noDate.addChildren([asset])]),
    history: createMemoryHistory({ initialEntries: [at] }),
    defaultPreload: false,
    scrollRestoration,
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
  pages = {};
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
  // No scope empties the selection, for the next test.
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const px = (value: string) => Number.parseFloat(value);
/** `count` square tiles: seven to a row of 143 px at this width. */
const many = (prefix: string, count: number) => Array.from({ length: count }, (_, n) => entry({ id: `${prefix}${n}` }));
const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);

describe("the undated timeline", () => {
  it("asks for the second page once the end is within two windows, with the cursor the server gave, adds its tiles after the others without moving the page, and asks for nothing after the last", async () => {
    pages = {
      "": { body: { items: many("p", 300), more: true, next: "n 1" } },
      "n 1": { body: { items: [entry({ id: "z" })], more: false } },
    };
    start();
    await waitFor(() => expect(tiles()).toContain("p0"));
    await new Promise((done) => setTimeout(done, 20));
    // 43 rows of 143 px, 6149 px in all: the end is far from a window of 800.
    expect(timelineCalls()).toEqual(["/api/v1/libraries/family/timeline?undated=1&limit=240"]);
    expect(screen.getByRole("status").textContent).toBe("");
    // At 3700 the window's bottom is 4500, more than two windows (1600) from the end; at 3800 it is less.
    act(() => moveTo(3700));
    await new Promise((done) => setTimeout(done, 20));
    expect(timelineCalls()).toHaveLength(1);
    const scrolled = vi.mocked(window.scrollTo).mock.calls.length + vi.mocked(window.scrollBy).mock.calls.length;
    act(() => moveTo(3800));
    await waitFor(() => expect(timelineCalls()).toHaveLength(2));
    expect(timelineCalls()[1]).toBe("/api/v1/libraries/family/timeline?undated=1&limit=240&after=n%201");
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("301 shown: that is all of them."));
    // The page appended adds rows after the others: nothing above moves, so nothing is corrected.
    expect(vi.mocked(window.scrollTo).mock.calls.length + vi.mocked(window.scrollBy).mock.calls.length).toBe(scrolled);
    expect(y).toBe(3800);
    act(() => moveTo(5600));
    await waitFor(() => expect(tiles().at(-1)).toBe("z"));
    expect(tiles().at(-2)).toBe("p299");
    await new Promise((done) => setTimeout(done, 20));
    expect(timelineCalls()).toHaveLength(2);
  });

  it("keeps only the rows near the window in the document", async () => {
    pages = { "": { body: { items: many("p", 300), more: false } } };
    start();
    await waitFor(() => expect(tiles()).toContain("p0"));
    expect(tiles().length).toBeLessThan(60);
    expect(tiles()).not.toContain("p299");
  });

  it("places the tiles in justified rows, a tile of aspect 2 twice as wide as high", async () => {
    pages = { "": { body: { items: [entry({ id: "wide", aspect: 2 }), entry({ id: "plain" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["wide", "plain"]));
    const wide = document.querySelector<HTMLElement>("[data-asset=wide]")!;
    expect(px(wide.style.width)).toBeGreaterThan(0);
    expect(px(wide.style.width)).toBe(2 * px(wide.style.height));
    const plain = document.querySelector<HTMLElement>("[data-asset=plain]")!;
    expect(px(plain.style.height)).toBe(px(plain.style.width));
    expect(wide.style.top).toBe(plain.style.top);
  });

  it("shows nothing that claims a date: no time element, no heading but the page's own", async () => {
    pages = { "": { body: { items: [entry({ id: "a", captured: "2024-03-02T10:00:00" }), entry({ id: "b" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    expect(document.querySelector("time")).toBeNull();
    expect(screen.getAllByRole("heading").map((h) => h.tagName)).toEqual(["H1"]);
  });

  it("asks for the next page once however many scroll events come before the page has arrived", async () => {
    let answer: (response: Response) => void = () => {};
    pages = { "": { body: { items: many("p", 300), more: true, next: "n1" } } };
    const fetchFirst = vi.mocked(fetch);
    start();
    await waitFor(() => expect(tiles()).toContain("p0"));
    await new Promise((done) => setTimeout(done, 20));
    fetchFirst.mockImplementation(async (path) => {
      calls.push(String(path));
      return new Promise<Response>((done) => {
        answer = done;
      });
    });
    act(() => {
      y = 4000;
      window.dispatchEvent(new Event("scroll"));
      window.dispatchEvent(new Event("scroll"));
      window.dispatchEvent(new Event("scroll"));
    });
    await new Promise((done) => setTimeout(done, 20));
    expect(timelineCalls()).toHaveLength(2);
    answer(new Response(JSON.stringify({ items: [entry({ id: "z" })], more: false })));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("301 shown: that is all of them."));
    expect(timelineCalls()).toHaveLength(2);
  });

  it("loads again after a page arrives while the end is still in reach, until the last page", async () => {
    pages = {
      "": { body: { items: [entry({ id: "a" })], more: true, next: "n1" } },
      n1: { body: { items: [entry({ id: "b" })], more: true, next: "n2" } },
      n2: { body: { items: [entry({ id: "c" })], more: false } },
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
    expect(timelineCalls()).toHaveLength(3);
  });

  it("does not loop after a failed page, and asks again only when Try again is pressed", async () => {
    pages = {
      "": { body: { items: [entry({ id: "a" })], more: true, next: "n1" } },
      n1: { status: 500, body: { error: "x" } },
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const retry = await screen.findByRole("button", { name: "Try again" });
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(tiles()).toEqual(["a"]);
    const asked = timelineCalls().length;
    act(() => moveTo(100));
    await new Promise((done) => setTimeout(done, 20));
    expect(timelineCalls()).toHaveLength(asked);
    pages["n1"] = { body: { items: [entry({ id: "b" })], more: false } };
    fireEvent.click(retry);
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the error and Try again when the first read fails, and the tiles after it works", async () => {
    pages = { "": { status: 500, body: { error: "x" } } };
    start();
    const retry = await screen.findByRole("button", { name: "Try again" });
    pages[""] = { body: { items: [entry({ id: "a" })], more: false } };
    fireEvent.click(retry);
    await waitFor(() => expect(tiles()).toEqual(["a"]));
  });

  it("shows the skeleton while the first read is on its way", async () => {
    vi.stubGlobal("fetch", vi.fn(() => new Promise(() => {})));
    start();
    const busy = await waitFor(() => {
      const found = document.querySelector("[aria-busy=true]");
      expect(found).not.toBeNull();
      return found as HTMLElement;
    });
    expect(within(busy).getByText("Loading")).toBeTruthy();
  });

  it("lets Tab reach one tile only, and ArrowRight moves the focus to the next one", async () => {
    pages = { "": { body: { items: [entry({ id: "a" }), entry({ id: "b" }), entry({ id: "c" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
    const stops = Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0);
    expect(stops.map((el) => el.dataset["asset"])).toEqual(["a"]);
    stops[0]!.focus();
    fireEvent.keyDown(stops[0]!, { key: "ArrowRight" });
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=b]")));
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=c]")));
    expect(Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0)).toHaveLength(1);
  });

  it("opens the viewer with Space on the focused tile", async () => {
    pages = { "": { body: { items: [entry({ id: "a" })], more: false } } };
    const router = start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const link = document.querySelector<HTMLElement>("[data-asset=a]")!;
    link.focus();
    fireEvent.keyDown(link, { key: " " });
    await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/a"));
  });

  it("opens the viewer with Enter on the focused tile", async () => {
    pages = { "": { body: { items: [entry({ id: "a" })], more: false } } };
    const router = start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const link = document.querySelector<HTMLElement>("[data-asset=a]")!;
    link.focus();
    fireEvent.keyDown(link, { key: "Enter" });
    await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/a"));
  });

  it("gives Tab's one stop to the first tile in view once the tile focused last has left the document", async () => {
    pages = { "": { body: { items: many("p", 300), more: false } } };
    toolbarHeight();
    start();
    await waitFor(() => expect(tiles()).toContain("p0"));
    document.querySelector<HTMLElement>("[data-asset=p0]")!.focus();
    // Rows of seven, 143 px each: at 3000 the first band whose bottom is below the toolbar (3052) is the 22nd, from p147.
    act(() => moveTo(3000));
    await waitFor(() => expect(tiles()).not.toContain("p0"));
    await waitFor(() => {
      const stops = Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0);
      expect(stops.map((el) => el.dataset["asset"])).toEqual(["p147"]);
    });
  });

  it("keeps Tab's stop where it is while the page scrolls, and gives it to the first tile in view when it stops", async () => {
    pages = { "": { body: { items: many("p", 300), more: false } } };
    start();
    await waitFor(() => expect(tiles()).toContain("p0"));
    const stops = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0).map((el) => el.dataset["asset"]);
    expect(stops()).toEqual(["p0"]);
    // At 300 the first band below the bar (364) is the third, from p14; the first is still in the document.
    act(() => moveTo(300));
    await new Promise((done) => setTimeout(done, 20));
    expect(tiles()).toContain("p0");
    expect(stops()).toEqual(["p0"]);
    await waitFor(() => expect(stops()).toEqual(["p14"]));
  });

  it("moves the focus into the next page with ArrowDown on the last band while that page is still on its way", async () => {
    pages = {
      "": { body: { items: many("p", 14), more: true, next: "n1" } },
      n1: { body: { items: many("q", 7), more: false } },
    };
    let release!: () => void;
    const held = new Promise<void>((done) => {
      release = done;
    });
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (String(path).includes("after=n1")) await held;
      return ok(path);
    });
    start();
    await waitFor(() => expect(tiles()).toContain("p8"));
    // The end is within two windows: the next page is asked for at once, before any key.
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([path]) => String(path).includes("after=n1"))).toBe(true));
    const from = document.querySelector<HTMLElement>("[data-asset=p8]")!;
    from.focus();
    fireEvent.keyDown(from, { key: "ArrowDown" });
    release();
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=q1]")));
  });

  it("shows a tile whose picture fails to load as its type and 'no preview yet'", async () => {
    pages = { "": { body: { items: [entry({ id: "a", mime: "image/heic" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const link = document.querySelector<HTMLElement>("[data-asset=a]")!;
    const img = link.querySelector("img")!;
    expect(img.getAttribute("src")).toBe("/t/a/256?v=v1");
    expect(img.getAttribute("loading")).toBe("lazy");
    fireEvent.error(img);
    await waitFor(() => expect(link.querySelector("img")).toBeNull());
    expect(link.querySelector("b")?.textContent).toBe("HEIC");
    expect(link.textContent).toContain("no preview yet");
  });

  it("shows a type without a thumbnail as its name, with a badge for a duration and for a live photo", async () => {
    pages = {
      "": {
        body: {
          items: [
            entry({ id: "v", mime: "video/mp4", thumb: false, duration_ms: 65000 }),
            entry({ id: "l", live_video: true }),
          ],
          more: false,
        },
      },
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["v", "l"]));
    const video = document.querySelector<HTMLElement>("[data-asset=v]")!;
    expect(video.querySelector("img")).toBeNull();
    expect(video.querySelector("b")?.textContent).toBe("Video");
    expect(video.textContent).toContain("1:05");
    // A Live Photo is marked with its icon, named for a screen reader; a plain picture is not.
    expect(document.querySelector("[data-asset=l] [role=img]")?.getAttribute("aria-label")).toBe("Live photo");
    expect(video.querySelector("[role=img][aria-label='Live photo']")).toBeNull();
  });

  it("names each tile by type and moment, or by the file's name, and links it to its viewer", async () => {
    pages = {
      "": {
        body: {
          items: [entry({ id: "a", captured: "2024-03-02T10:30:00" }), entry({ id: "b", name: "IMG_0001.jpg" })],
          more: false,
        },
      },
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    const when = formatMoment("2024-03-02T10:30:00")!;
    const a = screen.getByRole("link", { name: `JPEG, ${when}` });
    expect(a.getAttribute("href")).toBe("/no-date/family/a");
    const b = screen.getByRole("link", { name: "JPEG, IMG_0001.jpg" });
    expect(b.getAttribute("href")).toBe("/no-date/family/b");
  });

  it("links the tiles of the undated timeline to the undated viewer, with no month headings", async () => {
    pages = { "": { body: { items: [entry({ id: "a", name: "x.jpg" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    expect(screen.getByRole("link", { name: "JPEG, x.jpg" }).getAttribute("href")).toBe("/no-date/family/a");
    expect(screen.queryAllByRole("heading", { level: 2 })).toHaveLength(0);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("No date");
  });

  it("says that every photo has a date when there is nothing without one", async () => {
    pages = { "": { body: { items: [], more: false } } };
    start();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Every photo in this library has a date."));
  });

  it("shows new items after a focus event and keeps the old ones in the document", async () => {
    listenForFocus();
    pages = { "": { body: { items: [entry({ id: "a" }), entry({ id: "b" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    const old = document.querySelector("[data-asset=a]");
    pages[""] = { body: { items: [entry({ id: "x" }), entry({ id: "a" }), entry({ id: "b" })], more: false } };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(tiles()).toEqual(["x", "a", "b"]));
    expect(document.querySelector("[data-asset=a]")).toBe(old);
  });

  it("keeps the tiles in the document when new items arrive above them", async () => {
    listenForFocus();
    const old = [entry({ id: "a", captured: "2024-02-01T10:00:00" })];
    pages = { "": { body: { items: old, more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const node = document.querySelector("[data-asset=a]");
    pages[""] = { body: { items: [entry({ id: "x", captured: "2024-03-01T10:00:00" }), ...old], more: false } };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(tiles()).toEqual(["x", "a"]));
    expect(document.querySelector("[data-asset=a]")).toBe(node);
  });

  it("keeps the first tile in view where it was when something arrives above it", async () => {
    listenForFocus();
    const old = many("n", 30);
    pages = { "": { body: { items: old, more: false } } };
    start();
    await waitFor(() => expect(tiles()).toContain("n14"));
    // Rows of seven, 143 px each: at 300 the first row below the bar is the third, which starts with n14.
    act(() => moveTo(300));
    await waitFor(() => expect(tiles()).toContain("n14"));
    const scrollTo = vi.mocked(window.scrollTo);
    pages[""] = { body: { items: [...many("x", 7), ...old], more: false } };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(tiles()).toContain("x0"));
    // A row of seven more above: 143 px further down.
    expect(scrollTo).toHaveBeenCalledWith(0, 443);
    expect(y).toBe(443);
  });

  it("does not scroll at the very top, so that new photos appear", async () => {
    listenForFocus();
    pages = { "": { body: { items: [entry({ id: "a" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const scrollBy = vi.spyOn(window, "scrollBy").mockImplementation(() => {});
    const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    pages[""] = { body: { items: [entry({ id: "x" }), entry({ id: "a" })], more: false } };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(tiles()).toEqual(["x", "a"]));
    expect(scrollBy).not.toHaveBeenCalled();
    // Nothing takes the page from the top (the virtualiser sets it where it is).
    const to = scrollTo.mock.calls.map((call) => {
      const [x, top] = call as unknown as [number | ScrollToOptions | undefined, number | undefined];
      return typeof x === "number" ? (top ?? 0) : (x?.top ?? 0);
    });
    expect(to.every((one) => one === 0)).toBe(true);
  });

  it("makes the timeline inert while the viewer is open, and focuses the tile when it closes", async () => {
    pages = { "": { body: { items: [entry({ id: "a" }), entry({ id: "b" })], more: false } } };
    const router = start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    await act(() => router.navigate({ to: "/no-date/$slug/$assetId", params: { slug: "family", assetId: "b" } }));
    await screen.findByText("the viewer");
    expect(document.querySelector("[data-asset=b]")?.closest("[inert]")).not.toBeNull();
    expect(tiles()).toEqual(["a", "b"]);
    await act(() => router.navigate({ to: "/no-date/$slug", params: { slug: "family" } }));
    await waitFor(() => expect(screen.queryByText("the viewer")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=b]")));
    expect(document.querySelector("[inert]")).toBeNull();
  });

  it("coming back from a viewer that stepped far along, puts the photo last shown just below the bar and focuses it, over the router's own restore", async () => {
    pages = { "": { body: { items: many("p", 300), more: false } } };
    const router = start("/no-date/family", true);
    await waitFor(() => expect(tiles()).toContain("p0"));
    // The router keeps the place of the page from the scroll events it sees on the document.
    act(() => {
      moveTo(286);
      document.dispatchEvent(new Event("scroll"));
    });
    await waitFor(() => expect(tiles()).toContain("p20"));
    await act(() => router.navigate({ to: "/no-date/$slug/$assetId", params: { slug: "family", assetId: "p20" }, resetScroll: false }));
    await screen.findByText("the viewer");
    await act(() =>
      router.navigate({ to: "/no-date/$slug/$assetId", params: { slug: "family", assetId: "p280" }, replace: true, resetScroll: false }),
    );
    expect(tiles()).not.toContain("p280");
    const scrollTo = vi.mocked(window.scrollTo);
    scrollTo.mockClear();
    await act(async () => {
      router.history.back();
    });
    await waitFor(() => expect(screen.queryByText("the viewer")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=p280]")));
    // p280 opens row 40 of rows of 143 px; it is put just below the bar, and stays there.
    expect(y).toBe(40 * 143 - BAR);
    expect(scrollTo).toHaveBeenCalledWith(0, 40 * 143 - BAR);
    await new Promise((done) => setTimeout(done, 20));
    expect(y).toBe(40 * 143 - BAR);
    expect(document.activeElement).toBe(document.querySelector("[data-asset=p280]"));
  });

  it("leaves the focus where the person put it after coming back from the viewer", async () => {
    pages = { "": { body: { items: many("p", 30), more: false } } };
    const router = start("/no-date/family", true);
    await waitFor(() => expect(tiles()).toContain("p0"));
    await act(() => router.navigate({ to: "/no-date/$slug/$assetId", params: { slug: "family", assetId: "p1" }, resetScroll: false }));
    await screen.findByText("the viewer");
    await act(async () => {
      router.history.back();
    });
    await waitFor(() => expect(screen.queryByText("the viewer")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=p1]")));
    await new Promise((done) => setTimeout(done, 20));
    document.querySelector<HTMLElement>("[data-asset=p2]")!.focus();
    act(() => moveTo(10));
    await new Promise((done) => setTimeout(done, 20));
    act(() => moveTo(20));
    await new Promise((done) => setTimeout(done, 20));
    expect(document.activeElement).toBe(document.querySelector("[data-asset=p2]"));
  });

  it("does not throw when its query is reset after a 401", async () => {
    pages = { "": { body: { items: [entry({ id: "a" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    await act(async () => {
      for (const query of client.getQueryCache().getAll()) query.reset();
    });
    expect(document.querySelector("main")).not.toBeNull();
  });

  it("keeps what it shows when reading it again fails", async () => {
    listenForFocus();
    pages = { "": { body: { items: [entry({ id: "a" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    pages[""] = { status: 500, body: { error: "x" } };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(timelineCalls()).toHaveLength(2));
    await new Promise((done) => setTimeout(done, 20));
    expect(tiles()).toEqual(["a"]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  describe("the size of the photos", () => {
    afterEach(async () => {
      // The size is one for the page: the next test starts from the usual one.
      const { setSize } = await import("./size");
      setSize(1);
      window.localStorage.clear();
    });

    /** Where a tile is from the top of the window, and how high. */
    const seen = (id: string) => {
      const tile = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!;
      const box = tile.closest<HTMLElement>("[style*='left']") ?? tile;
      const band = tile.closest<HTMLElement>("[style*='translateY']")!;
      const shift = Number(/translateY\((-?[\d.]+)px\)/.exec(band.style.transform)![1]);
      return { top: shift + px(box.style.top) - window.scrollY, height: px(box.style.height) };
    };

    it("keeps the same photo at the top through a drag of the slider, the same share of it under the toolbar, though photos of the row above flow into its row", async () => {
      pages = { "": { body: { items: many("n", 120), more: false } } };
      start();
      await waitFor(() => expect(tiles()).toContain("n14"));
      // n14 begins the third row; 20 px of it under the toolbar.
      act(() => moveTo(seen("n14").top + window.scrollY - BAR + 20));
      await waitFor(() => expect(seen("n14").top).toBe(BAR - 20));
      const hidden = () => (BAR - seen("n14").top) / seen("n14").height;
      const share = hidden();
      const slider = screen.getByRole("slider", { name: t("timeline.size") });
      for (const value of ["1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.8", "1.4", "1", "0.8", "0.6", "1"]) {
        act(() => {
          fireEvent.change(slider, { target: { value } });
        });
        await waitFor(() => expect(slider).toHaveProperty("value", value));
        expect(hidden(), `at ${value}`).toBeCloseTo(share, 6);
      }
    });
  });

  describe("selecting", () => {
    const asWriter = () => selection.setScope({ key: "no-date:family", slug: "family", writer: true, all: { undated: true } });
    const three = () => {
      pages = {
        "": {
          body: { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" }), entry({ id: "c", name: "c.jpg" })], more: false },
        },
      };
    };
    const check = (name: string) => screen.getByRole("button", { name: `Select JPEG, ${name}` });
    const link = (id: string) => document.querySelector<HTMLElement>(`[data-asset=${id}]`)!;
    /** Time for a navigation the router might have started to finish. */
    const settle = () => new Promise((done) => setTimeout(done, 20));

    it("gives a writer a check on a tile, and pressing it selects the tile", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      expect(check("a.jpg").getAttribute("aria-pressed")).toBe("false");
      fireEvent.click(check("a.jpg"));
      expect(selection.count()).toBe(1);
      expect(selection.has("a")).toBe(true);
      expect(check("a.jpg").getAttribute("aria-pressed")).toBe("true");
    });

    it("keeps Tab's one stop on a tile and leaves the checks out of it, and gives the focus to the tile whose check was pressed", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      expect(Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).filter((el) => el.tabIndex === 0)).toHaveLength(1);
      expect(screen.getAllByRole("button", { name: /^Select / }).map((button) => button.tabIndex)).toEqual([-1, -1, -1]);
      expect(check("b.jpg").closest("a")).toBeNull();
      fireEvent.click(check("b.jpg"));
      expect(document.activeElement).toBe(link("b"));
      fireEvent.keyDown(document.activeElement!, { key: "x" });
      expect(selection.count()).toBe(0);
    });

    it("picks a tile with a click of the mouse, and a second click puts it back, without opening the viewer", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      expect(mouseClick(link("b"))).toBe(false);
      expect(selection.ids()).toEqual(["b"]);
      expect(check("b.jpg").getAttribute("aria-pressed")).toBe("true");
      expect(mouseClick(link("c"))).toBe(false);
      expect(selection.ids()).toEqual(["b", "c"]);
      // Later, not a double-click: a click on its own again.
      expect(mouseClick(link("b"))).toBe(false);
      expect(selection.ids()).toEqual(["c"]);
      await settle();
      expect(router.state.location.pathname).toBe("/no-date/family");
    });

    it("opens the viewer with a double-click and leaves the selection, its anchor too, as it was before the first click", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("a"));
      expect(doubleClick(link("b"))).toBe(false);
      await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/b"));
      expect(selection.ids()).toEqual(["a"]);
      expect(selection.anchor()).toBe("a");
    });

    it("opens a picked tile with a double-click and keeps it picked", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("b"));
      mouseClick(link("a"));
      doubleClick(link("b"));
      await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/b"));
      expect(selection.ids().sort()).toEqual(["a", "b"]);
      expect(selection.anchor()).toBe("a");
    });

    it("selects the range between the anchor and a Shift-click, and a Shift double-click does not open the viewer", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("a"));
      expect(mouseClick(link("c"), { shiftKey: true })).toBe(false);
      expect(selection.ids()).toEqual(["a", "b", "c"]);
      expect(selection.anchor()).toBe("a");
      // The second click of the pair: the browser would open a window with Shift, and the range stays.
      expect(mouseClick(link("c"), { shiftKey: true }, 2)).toBe(false);
      expect(selection.ids()).toEqual(["a", "b", "c"]);
      await settle();
      expect(router.state.location.pathname).toBe("/no-date/family");
    });

    it("leaves a Ctrl-click or Cmd-click on a tile to the browser, selected or not", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      // The router does not open a new tab itself: it lets the browser do it, and so does the tile.
      expect(mouseClick(link("b"), { metaKey: true })).toBe(true);
      expect(selection.count()).toBe(0);
      mouseClick(link("a"));
      expect(mouseClick(link("b"), { ctrlKey: true })).toBe(true);
      expect(mouseClick(link("c"), { metaKey: true })).toBe(true);
      expect(selection.ids()).toEqual(["a"]);
    });

    it("toggles the focused tile with x and with Space, whether or not anything is selected", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      link("b").focus();
      fireEvent.keyDown(link("b"), { key: " " });
      expect(selection.ids()).toEqual(["b"]);
      fireEvent.keyDown(link("b"), { key: "x" });
      expect(selection.count()).toBe(0);
      fireEvent.keyDown(link("b"), { key: "x" });
      fireEvent.keyDown(link("b"), { key: " " });
      expect(selection.count()).toBe(0);
      await settle();
      expect(router.state.location.pathname).toBe("/no-date/family");
    });

    it("opens the viewer with Enter, whatever is selected, and keeps the selection", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("a"));
      link("b").focus();
      fireEvent.keyDown(link("b"), { key: "Enter" });
      await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/b"));
      expect(selection.ids()).toEqual(["a"]);
    });

    it("opens the viewer with a tap while nothing is selected, and picks with a tap while something is", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      fireEvent.click(check("a.jpg"));
      expect(tap(link("b"))).toBe(false);
      expect(selection.ids()).toEqual(["a", "b"]);
      tap(link("a"));
      tap(link("b"));
      expect(selection.count()).toBe(0);
      await settle();
      expect(router.state.location.pathname).toBe("/no-date/family");
      tap(link("c"));
      await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/c"));
      expect(selection.count()).toBe(0);
    });

    it("focuses the tile again when the viewer closes", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      await act(() => router.navigate({ to: "/no-date/$slug/$assetId", params: { slug: "family", assetId: "b" } }));
      await screen.findByText("the viewer");
      await act(() => router.navigate({ to: "/no-date/$slug", params: { slug: "family" } }));
      await waitFor(() => expect(document.activeElement).toBe(link("b")));
    });

    it("extends the selection from the tile it starts on with Shift and an arrow", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      link("a").focus();
      fireEvent.keyDown(link("a"), { key: "ArrowRight", shiftKey: true });
      expect(selection.ids().sort()).toEqual(["a", "b"]);
      expect(document.activeElement).toBe(link("b"));
      fireEvent.keyDown(link("b"), { key: "ArrowRight", shiftKey: true });
      expect(selection.ids().sort()).toEqual(["a", "b", "c"]);
    });

    it("extends the selection into the next page with Shift+ArrowDown on the last band while that page is still on its way", async () => {
      asWriter();
      pages = {
        "": { body: { items: many("p", 14), more: true, next: "n1" } },
        n1: { body: { items: many("q", 7), more: false } },
      };
      let release!: () => void;
      const held = new Promise<void>((done) => {
        release = done;
      });
      const ok = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (path) => {
        if (String(path).includes("after=n1")) await held;
        return ok(path);
      });
      start();
      await waitFor(() => expect(tiles()).toContain("p8"));
      await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([path]) => String(path).includes("after=n1"))).toBe(true));
      link("p8").focus();
      fireEvent.keyDown(link("p8"), { key: "ArrowDown", shiftKey: true });
      expect(selection.count()).toBe(0);
      release();
      await waitFor(() => expect(document.activeElement).toBe(link("q1")));
      expect(selection.ids().sort()).toEqual(["p10", "p11", "p12", "p13", "p8", "p9", "q0", "q1"]);
    });

    it("selects with a long press, and the click that ends the touch does not open the viewer", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      fireEvent.pointerDown(link("b"), { pointerType: "touch", clientX: 10, clientY: 10 });
      await waitFor(() => expect(selection.ids()).toEqual(["b"]), { timeout: 1500 });
      fireEvent.pointerUp(link("b"), { pointerType: "touch" });
      expect(fireEvent.click(link("b"), { detail: 1 })).toBe(false);
      await settle();
      expect(router.state.location.pathname).toBe("/no-date/family");
      expect(selection.ids()).toEqual(["b"]);
    });

    it("does not let the click that ends a long press on a photo toggle its check, which takes taps once anything is selected", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      fireEvent.pointerDown(link("b"), { pointerType: "touch", clientX: 10, clientY: 10 });
      await waitFor(() => expect(selection.ids()).toEqual(["b"]), { timeout: 1500 });
      fireEvent.pointerUp(link("b"), { pointerType: "touch" });
      // The finger was on the check's corner: where the click lands once the check takes taps.
      fireEvent.click(within(link("b").parentElement!).getByRole("button", { name: /^Select / }), { detail: 1 });
      expect(selection.ids()).toEqual(["b"]);
      // A tap that begins on the check is its own.
      tap(within(link("b").parentElement!).getByRole("button", { name: /^Select / }));
      expect(selection.ids()).toEqual([]);
    });

    it("does nothing with a click whose press began on another photo, as when the page moves under a long press", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      fireEvent.pointerDown(link("b"), { pointerType: "touch", clientX: 10, clientY: 10 });
      await waitFor(() => expect(selection.ids()).toEqual(["b"]), { timeout: 1500 });
      fireEvent.pointerUp(link("b"), { pointerType: "touch" });
      expect(fireEvent.click(link("a"), { detail: 1 })).toBe(false);
      await settle();
      expect(selection.ids()).toEqual(["b"]);
      expect(router.state.location.pathname).toBe("/no-date/family");
      // The next tap on it is its own.
      tap(link("a"));
      expect(selection.ids().sort()).toEqual(["a", "b"]);
    });

    it("does not select when the finger moves more than 10 px before the long press", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      fireEvent.pointerDown(link("b"), { pointerType: "touch", clientX: 10, clientY: 10 });
      fireEvent.pointerMove(link("b"), { pointerType: "touch", clientX: 10, clientY: 25 });
      await new Promise((done) => setTimeout(done, 600));
      expect(selection.count()).toBe(0);
    });

    it("fetches every undated id with Ctrl+A and selects them", async () => {
      asWriter();
      three();
      const ok = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (path) => {
        if (String(path).includes("/assets/ids")) {
          calls.push(String(path));
          return new Response(JSON.stringify({ ids: ["a", "b", "c", "d"] }));
        }
        return ok(path);
      });
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      link("a").focus();
      fireEvent.keyDown(link("a"), { key: "a", ctrlKey: true });
      await waitFor(() => expect(selection.count()).toBe(4));
      expect(calls.some((call) => call.includes("/assets/ids?undated=1"))).toBe(true);
    });

    it("gives a reader no check, and a click of the mouse opens the viewer", async () => {
      selection.setScope({ key: "no-date:family", slug: "family", writer: false });
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      expect(screen.queryByRole("button", { name: /^Select/ })).toBeNull();
      link("a").focus();
      fireEvent.keyDown(link("a"), { key: "x" });
      expect(selection.count()).toBe(0);
      mouseClick(screen.getByRole("link", { name: "JPEG, a.jpg" }));
      await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/a"));
      expect(selection.count()).toBe(0);
    });

    it("marks a favourite with a heart and says so in the tile's name", async () => {
      pages = { "": { body: { items: [entry({ id: "a", name: "a.jpg", favorite: true })], more: false } } };
      start();
      await waitFor(() => expect(tiles()).toEqual(["a"]));
      const tile = screen.getByRole("link", { name: "JPEG, a.jpg, favourite" });
      expect(within(tile).getByRole("img", { name: "Favourite" })).toBeTruthy();
    });
  });

  describe("the heart and the menu of a tile", () => {
    const asWriter = () => selection.setScope({ key: "no-date:family", slug: "family", writer: true });
    const three = () => {
      pages = {
        "": {
          body: { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" }), entry({ id: "c", name: "c.jpg" })], more: false },
        },
      };
    };
    const link = (id: string) => document.querySelector<HTMLElement>(`[data-asset=${id}]`)!;
    /** The mouse moved over a tile. */
    const hover = (id: string) => fireEvent.pointerMove(link(id).parentElement!, { pointerType: "mouse" });
    /** The `···` of a tile; of the one the mouse is over, unless `id` says which. */
    const more = (id?: string) => (id === undefined ? screen : within(link(id).parentElement!)).getByRole("button", { name: /^More actions for / });
    const items = () => within(screen.getByRole("menu")).getAllByRole("menuitem");
    const item = (name: string) => within(screen.getByRole("menu")).getByRole("menuitem", { name });
    let posts: { path: string; body: { op: string; args: Record<string, unknown> } }[] = [];
    /** The server takes operations too, and answers each as recorded. */
    const takeOps = () => {
      posts = [];
      const ok = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (path, init) => {
        if (init?.method === "POST") {
          posts.push({ path: String(path), body: JSON.parse(String(init.body)) });
          return new Response(JSON.stringify({ seq: posts.length, op_id: "o", duplicate: false }));
        }
        return ok(path);
      });
    };

    it("shows a writer the heart and More actions while the mouse is over the tile, beside its link, and takes them away after", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      expect(screen.queryByRole("button", { name: /^More actions for / })).toBeNull();
      hover("b");
      expect(screen.getByRole("button", { name: /^Favourite / }).getAttribute("aria-pressed")).toBe("false");
      expect(more().closest("[data-asset]")).toBeNull();
      expect(more().tabIndex).toBe(-1);
      fireEvent.pointerLeave(link("b").parentElement!, { pointerType: "mouse" });
      expect(screen.queryByRole("button", { name: /^More actions for / })).toBeNull();
      // A finger over a tile is no hover.
      fireEvent.pointerMove(link("c").parentElement!, { pointerType: "touch" });
      expect(screen.queryByRole("button", { name: /^More actions for / })).toBeNull();
    });

    it("gives no tools to the photos that scroll past under a mouse held still, and gives them to the one where the scroll comes to rest", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      // What the browser sends as the photos pass under a pointer that does not move: each is entered, not moved over.
      const enter = (id: string) => {
        fireEvent.pointerOver(link(id), { pointerType: "mouse" });
        fireEvent.pointerEnter(link(id).parentElement!, { pointerType: "mouse" });
      };
      enter("a");
      expect(screen.queryByRole("button", { name: /^More actions for / })).toBeNull();
      fireEvent.pointerLeave(link("a").parentElement!, { pointerType: "mouse" });
      enter("b");
      await waitFor(() => expect(more("b")).toBeTruthy());
      expect(within(link("a").parentElement!).queryByRole("button", { name: /^More actions for / })).toBeNull();
    });

    it("brings the tools at once when the mouse moves over a photo", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      hover("c");
      expect(more("c")).toBeTruthy();
    });

    it("names the heart and the menu after their photo, so that they are never taken for the selection's Favourite", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("a"));
      hover("b");
      // One button is called Favourite: the toolbar's, which acts on what is selected.
      expect(screen.getAllByRole("button", { name: "Favourite" })).toHaveLength(1);
      expect(within(link("b").parentElement!).getByRole("button", { name: /^Favourite .*b\.jpg/ })).toBeTruthy();
      fireEvent.click(more("b"));
      expect(screen.getByRole("menu", { name: /^More actions for .*b\.jpg/ })).toBeTruthy();
    });

    it("gives a reader no heart and no menu, under the mouse or from the keys", async () => {
      selection.setScope({ key: "no-date:family", slug: "family", writer: false });
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      fireEvent.pointerMove(link("b"), { pointerType: "mouse" });
      act(() => link("b").focus());
      fireEvent.keyDown(link("b"), { key: "F10", shiftKey: true });
      expect(screen.queryByRole("button", { name: /^More actions for / })).toBeNull();
      expect(screen.queryByRole("button", { name: /^Favourite / })).toBeNull();
      expect(screen.queryByRole("menu")).toBeNull();
    });

    it("favourites the photo with the heart: one favorite.set for that one id, without picking or opening it", async () => {
      asWriter();
      three();
      takeOps();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      hover("b");
      fireEvent.click(screen.getByRole("button", { name: /^Favourite / }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.path).toBe("/api/v1/libraries/family/ops");
      expect(posts[0]!.body).toMatchObject({ op: "favorite.set", args: { assets: ["b"], value: true } });
      expect(selection.count()).toBe(0);
      expect(router.state.location.pathname).toBe("/no-date/family");
    });

    it("opens a menu of Open, Favourite, Download and Move to trash whose items the arrows move between, and Escape closes it, back on the tile, the selection kept", async () => {
      asWriter();
      three();
      start("/no-date/family", false, true);
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("a"));
      hover("b");
      fireEvent.click(more());
      expect(more().getAttribute("aria-expanded")).toBe("true");
      expect(items().map((one) => one.textContent)).toEqual(["Open", "Favourite", "Download the original", "Move to trash"]);
      expect(document.activeElement).toBe(items()[0]);
      fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
      expect(document.activeElement).toBe(items()[1]);
      fireEvent.keyDown(document.activeElement!, { key: "End" });
      expect(document.activeElement).toBe(items()[3]);
      fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
      expect(document.activeElement).toBe(items()[0]);
      fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
      expect(document.activeElement).toBe(items()[3]);
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(screen.queryByRole("menu")).toBeNull();
      expect(document.activeElement).toBe(link("b"));
      // The frame takes Escape to clear the selection: not this one.
      expect(selection.ids()).toEqual(["a"]);
    });

    it("opens the menu with Shift+F10 or the menu key on the focused tile", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      act(() => link("b").focus());
      fireEvent.keyDown(link("b"), { key: "F10", shiftKey: true });
      expect(document.activeElement).toBe(items()[0]);
      fireEvent.keyDown(document.activeElement!, { key: "Tab" });
      expect(screen.queryByRole("menu")).toBeNull();
      expect(document.activeElement).toBe(link("b"));
      fireEvent.keyDown(link("b"), { key: "ContextMenu" });
      expect(screen.getByRole("menu")).toBeTruthy();
    });

    it("closes the menu when the page scrolls or the mouse presses elsewhere", async () => {
      asWriter();
      three();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      hover("b");
      fireEvent.click(more());
      act(() => {
        window.dispatchEvent(new Event("scroll"));
      });
      expect(screen.queryByRole("menu")).toBeNull();
      fireEvent.click(more());
      fireEvent.pointerDown(link("c"), { pointerType: "mouse" });
      expect(screen.queryByRole("menu")).toBeNull();
    });

    it("opens the viewer with Open, and keeps the selection", async () => {
      asWriter();
      three();
      const router = start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("a"));
      hover("b");
      fireEvent.click(more());
      fireEvent.click(item("Open"));
      await waitFor(() => expect(router.state.location.pathname).toBe("/no-date/family/b"));
      expect(selection.ids()).toEqual(["a"]);
    });

    it("favourites with the menu's Favourite: one favorite.set for that one id", async () => {
      asWriter();
      three();
      takeOps();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      hover("c");
      fireEvent.click(more());
      fireEvent.click(item("Favourite"));
      expect(screen.queryByRole("menu")).toBeNull();
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body).toMatchObject({ op: "favorite.set", args: { assets: ["c"], value: true } });
    });

    it("offers the original to download, and a JPEG copy of a HEIC photo", async () => {
      asWriter();
      pages = {
        "": { body: { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "h", name: "h.heic", mime: "image/heic" })], more: false } },
      };
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "h"]));
      hover("a");
      fireEvent.click(more());
      expect(item("Download the original").getAttribute("href")).toBe("/o/a");
      expect(item("Download the original").getAttribute("download")).toBe("a.jpg");
      expect(within(screen.getByRole("menu")).queryByRole("menuitem", { name: /JPEG/ })).toBeNull();
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      hover("h");
      fireEvent.click(more("h"));
      expect(item("Download a JPEG copy").getAttribute("href")).toBe("/api/v1/assets/h/jpeg");
    });

    it("moves the photo to the trash with the menu: one asset.trash for that one id, and the tile leaves the grid and the selection", async () => {
      asWriter();
      three();
      takeOps();
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      mouseClick(link("b"));
      mouseClick(link("c"));
      hover("b");
      fireEvent.click(more());
      fireEvent.click(item("Move to trash"));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.path).toBe("/api/v1/libraries/family/ops");
      expect(posts[0]!.body).toMatchObject({ op: "asset.trash", args: { assets: ["b"] } });
      await waitFor(() => expect(tiles()).toEqual(["a", "c"]));
      expect(selection.ids()).toEqual(["c"]);
    });

    it("says why an action failed, and keeps saying it after the mouse leaves the tile, until it is dismissed", async () => {
      asWriter();
      three();
      const ok = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (path, init) =>
        init?.method === "POST" ? new Response(JSON.stringify({ error: "That photo is not in the library." }), { status: 409 }) : ok(path),
      );
      start();
      await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
      hover("b");
      fireEvent.click(screen.getByRole("button", { name: /^Favourite / }));
      expect(await screen.findByRole("alert")).toBeTruthy();
      fireEvent.pointerLeave(link("b").parentElement!, { pointerType: "mouse" });
      expect(screen.getByRole("alert").textContent).toContain("That photo is not in the library.");
      fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
      await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    });
  });
});
