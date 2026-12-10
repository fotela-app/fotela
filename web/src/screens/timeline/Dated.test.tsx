import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { formatDayHeading, t } from "../../i18n";
import { selection } from "../../organise/selection";
import { Dated } from "./Dated";
import { CLIPPED } from "./heading";
import { BAR, parsePlace } from "./place";

type Entry = { id: string; captured: string; aspect?: number };
const entry = (e: Entry) => ({ mime: "image/jpeg", version: "v1", thumb: true, ...e });

// ---- the window: happy-dom has no layout, so its width, height and scroll position are the test's ----
const WIDTH = 1000;
let y = 0;
function moveTo(to: number) {
  y = Math.max(0, to);
  queueMicrotask(() => window.dispatchEvent(new Event("scroll")));
}

// ---- the server: the months, and the items of each ----
let months: { month: string; count: number }[] = [];
let items: Record<string, ReturnType<typeof entry>[]> = {};
let calls: string[] = [];
function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      calls.push(path);
      const url = new URL(path, "http://x");
      if (url.pathname === "/api/v1/libraries/family/months") return new Response(JSON.stringify({ months }), { status: 200 });
      const month = /^\/api\/v1\/libraries\/family\/months\/(\d{4}-\d{2})$/.exec(url.pathname)?.[1];
      if (month !== undefined) return new Response(JSON.stringify({ items: items[month] ?? [], more: false }), { status: 200 });
      return new Response(JSON.stringify({ error: "none" }), { status: 404 });
    }),
  );
}
const monthCalls = () => calls.map((call) => /\/months\/(\d{4}-\d{2})\?/.exec(call)?.[1]).filter((month): month is string => month !== undefined);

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
    component: () => <Dated slug="family" />,
  });
  const photo = createRoute({ getParentRoute: () => photos, path: "$assetId", component: () => <p>the viewer</p> });
  const router = createRouter({
    routeTree: root.addChildren([photos.addChildren([photo])]),
    history: createMemoryHistory({ initialEntries: [at] }),
    defaultPreload: false,
    scrollRestoration: false,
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
  // Unmounted while the window and the server are still the test's: else a month left failing is read from the real network.
  cleanup();
  // No scope empties the selection, for the next test.
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);
const checkOf = (id: string) => document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!.parentElement!.querySelector("button")!;

describe("selecting in the dated timeline", () => {
  const asWriter = () => selection.setScope({ key: "photos:family", slug: "family", writer: true });

  it("selects every photo of a day with the check of its heading, focusing the day's first photo, and clears them when it is pressed again", async () => {
    months = [{ month: "2024-12", count: 3 }];
    items = {
      "2024-12": [
        entry({ id: "a0", captured: "2024-12-02T10:00:00" }),
        entry({ id: "a1", captured: "2024-12-02T09:00:00" }),
        entry({ id: "b0", captured: "2024-12-01T09:00:00" }),
      ],
    };
    asWriter();
    start();
    await waitFor(() => expect(tiles()).toEqual(["a0", "a1", "b0"]));
    const day = screen.getByRole("button", { name: `Select ${formatDayHeading("2024-12-02T10:00:00", true)}` });
    expect(day.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(day);
    expect(selection.ids().sort()).toEqual(["a0", "a1"]);
    // The keys answer the day's first photo, not the check.
    expect(document.activeElement?.getAttribute("data-asset")).toBe("a0");
    const pressed = screen.getByRole("button", { name: `Clear ${formatDayHeading("2024-12-02T10:00:00", true)}` });
    expect(pressed.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(pressed);
    expect(selection.count()).toBe(0);
  });

  it("gives a reader no check, on a tile or on a day", async () => {
    selection.setScope({ key: "photos:family", slug: "family", writer: false });
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    expect(screen.queryAllByRole("button", { name: /^Select / })).toEqual([]);
  });

  it("selects nothing with Ctrl+A", async () => {
    asWriter();
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    const first = document.querySelector<HTMLElement>("[data-asset]")!;
    first.focus();
    const proceeded = fireEvent.keyDown(first, { key: "a", ctrlKey: true });
    expect(proceeded).toBe(true);
    expect(selection.count()).toBe(0);
  });

  it("reads a month that is not read yet when Shift-clicking across it, and selects every photo from the anchor to the one clicked", async () => {
    library(12, 30);
    asWriter();
    // The anchor is in the newest month, which is never read here; the photo clicked is in June.
    selection.toggle("m202412n0", items["2024-12"]![0]!);
    start("/photos/family?month=2024-06");
    await waitFor(() => expect(tiles()).toContain("m202406n3"));
    const before = monthCalls();
    expect(before).not.toContain("2024-09");
    fireEvent.click(checkOf("m202406n3"), { shiftKey: true });
    await waitFor(() => expect(selection.count()).toBe(6 * 30 + 4));
    expect(monthCalls()).toContain("2024-09");
    expect(selection.has("m202412n0")).toBe(true);
    expect(selection.has("m202409n7")).toBe(true);
    expect(selection.has("m202406n3")).toBe(true);
    expect(selection.has("m202406n4")).toBe(false);
    expect(selection.anchor()).toBe("m202412n0");
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("says it is selecting while the months between are read, and selects nothing but says why when one cannot be read", async () => {
    library(12, 30);
    let release!: () => void;
    const held = new Promise<void>((done) => {
      release = done;
    });
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (String(path).includes("/months/2024-09")) {
        await held;
        return new Response(JSON.stringify({ error: "broken" }), { status: 500 });
      }
      return ok(path);
    });
    asWriter();
    selection.toggle("m202412n0", items["2024-12"]![0]!);
    start("/photos/family?month=2024-06");
    await waitFor(() => expect(tiles()).toContain("m202406n3"));
    fireEvent.click(checkOf("m202406n3"), { shiftKey: true });
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(t("timeline.selectingRange")));
    release();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(t("common.serverFailed")));
    expect(selection.ids()).toEqual(["m202412n0"]);
    expect(selection.anchor()).toBe("m202412n0");
  });

  it("does not select a range across months whose reading was overtaken by another pick or by clearing the selection", async () => {
    library(12, 30);
    // Each read of September, held until it is let go.
    const held: (() => void)[] = [];
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (String(path).includes("/months/2024-09")) await new Promise<void>((done) => held.push(done));
      return ok(path);
    });
    asWriter();
    selection.toggle("m202412n0", items["2024-12"]![0]!);
    start("/photos/family?month=2024-06");
    await waitFor(() => expect(tiles()).toContain("m202406n3"));

    // Another pick while September is read: only the two photos picked one by one are selected.
    fireEvent.click(checkOf("m202406n3"), { shiftKey: true });
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(t("timeline.selectingRange")));
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(checkOf("m202406n5"));
    held[0]!();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(""));
    await new Promise((done) => setTimeout(done, 50));
    expect(selection.ids().sort()).toEqual(["m202406n5", "m202412n0"]);

    // The selection cleared while September is read again: nothing is selected when it arrives.
    client.removeQueries({ queryKey: ["timeline", "family", "month", "2024-09"] });
    selection.setAnchor("m202412n0");
    fireEvent.click(checkOf("m202406n7"), { shiftKey: true });
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(t("timeline.selectingRange")));
    await waitFor(() => expect(held).toHaveLength(2));
    act(() => selection.clear());
    held[1]!();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(""));
    await new Promise((done) => setTimeout(done, 50));
    expect(selection.count()).toBe(0);
  });

  it("selects from the anchor across into the next month with Shift+ArrowDown on a month's last band, once that month arrives", async () => {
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
    asWriter();
    start();
    // December is laid out; November is wanted but held, so the key waits for it.
    await waitFor(() => expect(tiles()).toContain("m202412n29"));
    await waitFor(() => expect(monthCalls()).toContain("2024-10"));
    await new Promise((done) => setTimeout(done, 50));
    const from = document.querySelector<HTMLElement>('[data-asset="m202412n29"]')!;
    from.focus();
    fireEvent.keyDown(from, { key: "ArrowDown", shiftKey: true });
    await new Promise((done) => setTimeout(done, 50));
    expect(selection.count()).toBe(0);
    release();
    // From the second tile of December's last band down to November's tile nearest it, the second.
    await waitFor(() => expect(selection.ids().sort()).toEqual(["m202411n0", "m202411n1", "m202412n29"]));
    expect(selection.anchor()).toBe("m202412n29");
    await waitFor(() => expect(document.activeElement?.getAttribute("data-asset")).toBe("m202411n1"));
  });
});

describe("the heading kept at the top", () => {
  // Three months of four photos on their 1st, at 1000 px: one band each, 175 px high (12 above the heading's row,
  // 160 of photos, 3 below), December from 0, November from 175, October from 350; each heading 12 px into its band.
  const pinned = () => document.querySelector<HTMLElement>("[data-pinned]");
  const december = formatDayHeading("2024-12-01T23:00:00", true)!;
  const november = formatDayHeading("2024-11-01T23:00:00", false)!;

  it("holds the day at the top under the bar while its photos pass, is pushed up by the next day's heading, and is not there at the very top", async () => {
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    expect(pinned()).toBeNull();
    // The line under the bar at 114: December's photos, its heading up at 12, November's at 187.
    act(() => moveTo(114 - BAR));
    await waitFor(() => expect(pinned()?.textContent).toBe(december));
    expect(pinned()!.style.transform).toBe("translateY(0px)");
    // Its own heading, going under the bar, is not drawn meanwhile: the two would be seen one over the other.
    const own = (text: string) => screen.getAllByRole("heading", { level: 2 }).find((one) => one.textContent === text)!;
    expect(own(december).className).toContain(CLIPPED);
    expect(own(november).className).not.toContain(CLIPPED);
    // At 164, November's heading is 23 px below the line: December's, 44 px high, has gone 21 px up.
    act(() => moveTo(164 - BAR));
    await waitFor(() => expect(pinned()!.style.transform).toBe("translateY(-21px)"));
    expect(pinned()!.textContent).toBe(december);
    // Once November's heading reaches the line, it is the one held, where it is.
    act(() => moveTo(194 - BAR));
    await waitFor(() => expect(pinned()?.textContent).toBe(november));
    expect(pinned()!.style.transform).toBe("translateY(0px)");
    act(() => moveTo(0));
    await waitFor(() => expect(pinned()).toBeNull());
    expect(own(december).className).not.toContain(CLIPPED);
  });

  it("selects every photo of its day with its check, and is not a second heading or button for a screen reader", async () => {
    selection.setScope({ key: "photos:family", slug: "family", writer: true });
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    act(() => moveTo(194 - BAR));
    await waitFor(() => expect(pinned()?.textContent).toBe(november));
    expect(pinned()!.closest("[aria-hidden='true']")).not.toBeNull();
    expect(screen.getAllByRole("heading", { level: 2 })).toHaveLength(3);
    expect(screen.getAllByRole("button", { name: /^Select / }).filter((one) => one.closest("[data-pinned]") !== null)).toEqual([]);
    fireEvent.click(pinned()!.querySelector("button")!);
    expect(selection.ids().sort()).toEqual(["m202411n0", "m202411n1", "m202411n2", "m202411n3"]);
    // The keys answer the day's first photo.
    expect(document.activeElement?.getAttribute("data-asset")).toBe("m202411n0");
  });
});
