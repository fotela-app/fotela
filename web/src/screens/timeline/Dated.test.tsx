import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { formatDates, formatDayHeading, t } from "../../i18n";
import { selection } from "../../organise/selection";
import { doubleClick, mouseClick } from "./clicks.test-utils";
import { Dated } from "./Dated";
import { parsePlace } from "./place";
import { BAR, toolbarHeight } from "./toolbar.test-utils";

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
  toolbarHeight();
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
  const tile = (id: string) => document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!;

  it("picks a photo with a click of the mouse and opens one with a double-click, leaving the selection as it was", async () => {
    asWriter();
    const router = start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    expect(mouseClick(tile("m202412n0"))).toBe(false);
    expect(selection.ids()).toEqual(["m202412n0"]);
    doubleClick(tile("m202412n1"));
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family/m202412n1"));
    expect(selection.ids()).toEqual(["m202412n0"]);
    expect(selection.anchor()).toBe("m202412n0");
  });

  /** The check of a tile and its circle. */
  const circleOf = (id: string) => checkOf(id).firstElementChild!;
  const TOUCH_SHOWN = "[@media(hover:none)]:opacity-100";

  it("gives every tile its check at the top left, the first photo of a day too, and shows a hovering pointer no circle", async () => {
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
    for (const id of ["a0", "a1", "b0"]) {
      expect(checkOf(id).getAttribute("aria-label")).toMatch(/^Select /);
      expect(checkOf(id).className).toContain("top-0");
      expect(circleOf(id).className).toContain("opacity-0");
      expect(circleOf(id).className).not.toContain("hover:opacity-100");
    }
    fireEvent.click(checkOf("b0"));
    expect(selection.ids()).toEqual(["b0"]);
    await waitFor(() => expect(circleOf("b0").className).toContain("bg-accent"));
    for (const id of ["a0", "a1", "b0"]) expect(checkOf(id).className).toContain("[@media(hover:hover)]:pointer-events-none");
  });

  it("shows the circles on touch while anything is selected, and takes no tap on them before", async () => {
    asWriter();
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    const [first, second] = ["m202412n0", "m202412n1"];
    expect(circleOf(second!).className).not.toContain(TOUCH_SHOWN);
    expect(checkOf(second!).className.split(" ")).toContain("pointer-events-none");
    act(() => selection.toggle(first!, items["2024-12"]![0]!));
    expect(circleOf(second!).className).toContain(TOUCH_SHOWN);
    expect(checkOf(second!).className.split(" ")).not.toContain("pointer-events-none");
  });

  it("draws one heart for a favourite, at rest and under the pointer, in the same place", async () => {
    months = [{ month: "2024-12", count: 1 }];
    items = { "2024-12": [{ ...entry({ id: "a0", captured: "2024-12-02T10:00:00" }), favorite: true } as ReturnType<typeof entry>] };
    asWriter();
    start();
    await waitFor(() => expect(tiles()).toEqual(["a0"]));
    const wrapper = tile("a0").parentElement!;
    const still = () => within(wrapper).queryByRole("img", { name: t("timeline.favourite") });
    const button = () => within(wrapper).queryByRole("button", { name: /^Favourite / });
    expect(button()).toBeNull();
    const rest = still()!;
    fireEvent.pointerMove(wrapper, { pointerType: "mouse" });
    expect(still()).toBeNull();
    expect(button()!.getAttribute("aria-pressed")).toBe("true");
    expect(button()!.className).not.toContain("opacity-0");
    expect(button()!.className).toContain("left-1.5");
    expect(rest.className).toContain("left-1.5");
    expect(button()!.style.top).toBe(rest.style.top);
    fireEvent.pointerLeave(wrapper, { pointerType: "mouse" });
    expect(button()).toBeNull();
    expect(still()).toBeTruthy();
    // On touch the check takes the heart's corner while anything is selected.
    expect(still()!.className).not.toContain("[@media(hover:none)]:hidden");
    act(() => selection.toggle("a0", items["2024-12"]![0]!));
    expect(still()!.className).toContain("[@media(hover:none)]:hidden");
  });

  it("shows a favourite set on a photo drawn in the row of the month after it, once its own month is read again", async () => {
    // December's one photo and November's are one row, which is November's.
    library(2, 1);
    start();
    const tile = await screen.findByText((_, element) => element?.getAttribute("data-asset") === "m202412n0");
    await waitFor(() => expect(document.querySelectorAll("[data-asset]")).toHaveLength(2));
    const hearts = () => screen.queryAllByRole("img", { name: t("timeline.favourite") });
    expect(hearts()).toHaveLength(0);
    items["2024-12"] = items["2024-12"]!.map((one) => ({ ...one, favorite: true }));
    await act(() => client.invalidateQueries({ queryKey: ["timeline", "family"] }));
    await waitFor(() => expect(hearts()).toHaveLength(1));
    expect(tile.isConnected).toBe(true);
  });

  it("keeps the still heart of a favourite where the tools are not drawn, though they are in the document", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }));
    months = [{ month: "2024-12", count: 1 }];
    items = { "2024-12": [{ ...entry({ id: "a0", captured: "2024-12-02T10:00:00" }), favorite: true } as ReturnType<typeof entry>] };
    asWriter();
    start();
    await waitFor(() => expect(tiles()).toEqual(["a0"]));
    act(() => tile("a0").focus());
    expect(within(tile("a0").parentElement!).getByRole("img", { name: t("timeline.favourite") })).toBeTruthy();
  });

  it("fills the heart clicked, and draws no second mark", async () => {
    const ok = vi.mocked(fetch).getMockImplementation()!;
    // The operation stays on its way.
    vi.mocked(fetch).mockImplementation((path, init) => (init?.method === "POST" ? new Promise<Response>(() => {}) : ok(path)));
    asWriter();
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    const wrapper = tile("m202412n0").parentElement!;
    fireEvent.pointerMove(wrapper, { pointerType: "mouse" });
    const heart = within(wrapper).getByRole("button", { name: /^Favourite / });
    fireEvent.click(heart);
    await waitFor(() => expect(heart.getAttribute("aria-pressed")).toBe("true"));
    expect(heart.querySelector("path")!.getAttribute("fill")).toBe("currentColor");
    expect(within(wrapper).queryByRole("img", { name: t("timeline.favourite") })).toBeNull();
  });

  it("gives a reader no check on a tile", async () => {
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
    // Each read of November, held until it is let go: too far from June for the page to read it by itself.
    const held: (() => void)[] = [];
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (String(path).includes("/months/2024-11")) await new Promise<void>((done) => held.push(done));
      return ok(path);
    });
    asWriter();
    selection.toggle("m202412n0", items["2024-12"]![0]!);
    start("/photos/family?month=2024-06");
    await waitFor(() => expect(tiles()).toContain("m202406n3"));

    // Another pick while November is read: only the two photos picked one by one are selected.
    fireEvent.click(checkOf("m202406n3"), { shiftKey: true });
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(t("timeline.selectingRange")));
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(checkOf("m202406n5"));
    held[0]!();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe(""));
    await new Promise((done) => setTimeout(done, 50));
    expect(selection.ids().sort()).toEqual(["m202406n5", "m202412n0"]);

    // The selection cleared while November is read again: nothing is selected when it arrives.
    client.removeQueries({ queryKey: ["timeline", "family", "month", "2024-11"] });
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
    // December's last two join November's first row, nine across; under the second of them is the second tile of
    // November's next row, seven across: the range runs from December's last to it.
    const range = ["m202412n29", ...Array.from({ length: 9 }, (_, n) => `m202411n${n}`)];
    await waitFor(() => expect(selection.ids().sort()).toEqual(range.sort()));
    expect(selection.anchor()).toBe("m202412n29");
    await waitFor(() => expect(document.activeElement?.getAttribute("data-asset")).toBe("m202411n8"));
  });
});

describe("the days of a month", () => {
  beforeEach(() => {
    months = [{ month: "2024-12", count: 3 }];
    items = {
      "2024-12": [
        entry({ id: "a0", captured: "2024-12-02T10:00:00" }),
        entry({ id: "a1", captured: "2024-12-02T09:00:00" }),
        entry({ id: "b0", captured: "2024-12-01T09:00:00" }),
      ],
    };
  });
  const box = (id: string) => {
    const style = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!.style;
    return { left: parseFloat(style.left), top: parseFloat(style.top), width: parseFloat(style.width) };
  };

  it("share its rows, one day's photos 4 px after the other's, with no heading drawn over or between them", async () => {
    start();
    await waitFor(() => expect(tiles()).toEqual(["a0", "a1", "b0"]));
    const [a0, a1, b0] = [box("a0"), box("a1"), box("b0")];
    expect([a0.top, a1.top, b0.top]).toEqual([0, 0, 0]);
    expect(a1.left).toBe(a0.left + a0.width + 4);
    expect(b0.left).toBe(a1.left + a1.width + 4);
    // Each band is one row of photos and the gap under it: nothing else takes room.
    const band = document.querySelector<HTMLElement>("[data-asset]")!.closest<HTMLElement>("[style*=translateY]")!;
    expect(band.style.height).toBe("164px");
    for (const heading of screen.getAllByRole("heading", { level: 2 })) expect(heading.className).toContain("sr-only");
  });

  it("are named for a screen reader by a heading just before each day's first photo, the year on the month's first", async () => {
    start();
    await waitFor(() => expect(tiles()).toEqual(["a0", "a1", "b0"]));
    const band = document.querySelector<HTMLElement>("[data-asset]")!.closest<HTMLElement>("[style*=translateY]")!;
    const read = Array.from(band.querySelectorAll<HTMLElement>("h2, [data-asset]")).map((one) =>
      one.tagName === "H2" ? `h2 ${one.textContent} ${one.querySelector("time")?.getAttribute("datetime")}` : one.dataset["asset"],
    );
    expect(read).toEqual([
      `h2 ${formatDayHeading("2024-12-02T10:00:00", true)} 2024-12-02`,
      "a0",
      "a1",
      `h2 ${formatDayHeading("2024-12-01T09:00:00", false)} 2024-12-01`,
      "b0",
    ]);
    // Each where its photo is, for a screen reader that shows what it reads.
    const second = screen.getAllByRole("heading", { level: 2 })[1]!;
    expect([parseFloat(second.style.left), parseFloat(second.style.top)]).toEqual([box("b0").left, box("b0").top]);
  });
});

describe("the dates in view, above the photos", () => {
  // Three months of four square photos on their 1st, at 1000 px. The rows flow across the months: December's four
  // and November's share one row of eight, 126 px high (122 of photos, 4 below), from 0; October's four are the
  // timeline's last row, short, from 126 to 290. The window is 200 px high; the photos are seen from the line under
  // the toolbar (52).
  const range = () => document.querySelector<HTMLElement>("[data-range]");
  beforeEach(() => {
    Object.defineProperty(window, "innerHeight", { value: 200, configurable: true });
  });

  it("names the newest day at the top of the window and the oldest at its bottom, and follows the page as it scrolls", async () => {
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    // At the top: the shared row's first photo, December's, at the line (52), and October's row above the bottom (200).
    await waitFor(() => expect(range()?.textContent).toBe(formatDates("2024-10-01", "2024-12-01")));
    // From 80: the line at 132, past the shared row's photos (122), and the bottom at 280, both in October.
    act(() => moveTo(80));
    await waitFor(() => expect(range()?.textContent).toBe(formatDates("2024-10-01", "2024-10-01")));
    // Back to the top.
    act(() => moveTo(0));
    await waitFor(() => expect(range()?.textContent).toBe(formatDates("2024-10-01", "2024-12-01")));
  });

  it("is not a heading, nor read again when it changes: the days' own headings, drawn nowhere, are the structure", async () => {
    start();
    await waitFor(() => expect(tiles()).toHaveLength(12));
    expect(range()!.tagName).toBe("P");
    expect(range()!.getAttribute("aria-live")).toBe("off");
    expect(screen.getAllByRole("heading", { level: 2 })).toHaveLength(3);
  });

  it("says nothing in an empty library", async () => {
    months = [];
    start();
    await screen.findByText(t("timeline.empty"));
    expect(range()).toBeNull();
  });
});

describe("the size of the photos", () => {
  // The tile of a photo: where it is from the top of the window, and its height.
  const seen = (id: string) => {
    const tile = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!;
    const box = tile.closest<HTMLElement>("[style*='left']") ?? tile;
    const band = tile.closest<HTMLElement>("[style*='translateY']")!;
    const shift = Number(/translateY\((-?[\d.]+)px\)/.exec(band.style.transform)![1]);
    return { top: shift + Number.parseFloat(box.style.top) - window.scrollY, height: Number.parseFloat(box.style.height) };
  };
  const slider = () => screen.getByRole("slider", { name: t("timeline.size") });

  beforeEach(() => window.localStorage.clear());
  afterEach(async () => {
    // The size is one for the page: the next test starts from the usual one.
    const { setSize } = await import("./size");
    setSize(1);
    window.localStorage.clear();
  });

  // The first photo of the row holding a month's first: the rows flow across the months, so it may be the month
  // before's (at the usual size December's last five share a row of six, 163 px, with November's first).
  const rowStart = (id = "m202411n0") => tiles().find((one) => one !== undefined && seen(one).top === seen(id).top)!;

  it("lays the rows out again at the size chosen, kept in the browser, with the photo at the top of the window still there", async () => {
    library(3, 12);
    start();
    await waitFor(() => expect(tiles()).toContain("m202411n0"));
    const first = rowStart();
    // That row at the line under the bar.
    act(() => moveTo(seen(first).top + window.scrollY - BAR));
    await waitFor(() => expect(seen(first).top).toBe(BAR));
    const before = seen(first);
    act(() => {
      fireEvent.change(slider(), { target: { value: "1.8" } });
    });
    // Rows of 160 px at 1000 px, justified (six or seven photos to a row): 288 at 1.8 (four, 247 px).
    await waitFor(() => expect(seen(first).height).toBeGreaterThan(before.height * 1.4));
    expect(window.localStorage.getItem("fotela.size")).toBe("1.8");
    // Moved by less than a row: it is still the photo at the top.
    expect(Math.abs(seen(first).top - before.top)).toBeLessThan(seen(first).height);
    expect(slider()).toHaveProperty("value", "1.8");
  });

  it("keeps the photo seen at the top in place through a drag of the slider, a sliver of the row above it showing", async () => {
    // Two months above it, so that at every size there are rows enough above it to keep it where it is.
    library(4, 12);
    start();
    await waitFor(() => expect(tiles()).toContain("m202410n0"));
    const first = rowStart("m202410n0");
    // That row 20 px under the line: of the row above, only its last few px show under the bar.
    act(() => moveTo(seen(first).top + window.scrollY - BAR - 20));
    await waitFor(() => expect(seen(first).top).toBe(BAR + 20));
    for (const value of ["1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.8", "1.4", "1", "0.8", "0.6"]) {
      act(() => {
        fireEvent.change(slider(), { target: { value } });
      });
      await waitFor(() => expect(slider()).toHaveProperty("value", value));
      expect(seen(first).top).toBeCloseTo(BAR + 20, 0);
    }
  });

  it("keeps the same photo at the top through a drag of the slider, the same share of it under the toolbar, though photos of the row above flow into its row", async () => {
    library(3, 12);
    start();
    await waitFor(() => expect(tiles()).toContain("m202411n0"));
    // The first photo of November's second row, a little of it under the toolbar: the row above it has photos that a
    // new size can move into its row, before it.
    const first = seen("m202411n0").top;
    const kept = tiles().find((id) => id?.startsWith("m202411") === true && seen(id).top > first)!;
    act(() => moveTo(seen(kept).top + window.scrollY - BAR + 20));
    await waitFor(() => expect(seen(kept).top).toBe(BAR - 20));
    const hidden = () => (BAR - seen(kept).top) / seen(kept).height;
    const share = hidden();
    for (const value of ["1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.8", "1.4", "1", "0.8", "0.6", "1"]) {
      act(() => {
        fireEvent.change(slider(), { target: { value } });
      });
      await waitFor(() => expect(slider()).toHaveProperty("value", value));
      expect(hidden(), `at ${value}`).toBeCloseTo(share, 6);
    }
  });
});

describe("the end of the timeline", () => {
  // The page scrolls no further than the timeline's end, as a browser brings it there when the timeline gets shorter.
  const height = () => Number.parseFloat(document.querySelector<HTMLElement>(".isolate[style*='height']")?.style.height ?? "0");
  const end = () => Math.max(0, height() - 800);
  const seen = (id: string) => {
    const tile = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!;
    const band = tile.closest<HTMLElement>("[style*='translateY']")!;
    return Number(/translateY\((-?[\d.]+)px\)/.exec(band.style.transform)![1]) - window.scrollY;
  };

  it.each([
    ["was held until the page came to rest", true],
    ["arrives while the page is at rest", false],
  ])("keeps the photos where they are when a month above that %s gets shorter just after a move the browser has not told of yet", async (_, scrolling) => {
    library(12, 40);
    // Narrow photos: more to a row than was estimated, so the month is shorter once it is read.
    items["2024-02"] = items["2024-02"]!.map((one) => ({ ...one, aspect: 0.5 }));
    let release!: () => void;
    const held = new Promise<void>((done) => {
      release = done;
    });
    let asked = false;
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path) => {
      if (String(path).includes("/months/2024-02")) {
        asked = true;
        await held;
      }
      return ok(path);
    });
    vi.spyOn(window, "scrollY", "get").mockImplementation(() => (y = Math.min(y, end())));
    vi.spyOn(document.documentElement, "scrollHeight", "get").mockImplementation(() => height());
    start("/photos/family?month=2024-01");
    const last = "m202401n39";
    await waitFor(() => expect(tiles()).toContain(last));
    act(() => moveTo(end() - 100));
    await waitFor(() => expect(asked).toBe(true));
    let long = height();
    const arrive = () =>
      act(async () => {
        release();
        await new Promise((done) => setTimeout(done, 30));
      });
    if (scrolling) {
      act(() => moveTo(end() - 90));
      await arrive();
      expect(height()).toBe(long);
    } else {
      // At rest once nothing has moved the page for longer than it waits (150 ms): March, held before, moves it once more.
      let since = performance.now();
      const moved = () => (since = performance.now());
      window.addEventListener("scroll", moved);
      await waitFor(() => expect(performance.now() - since).toBeGreaterThan(300), { timeout: 5000 });
      window.removeEventListener("scroll", moved);
    }
    // The browser brings the last photo into view (the focus moving to it), and its scroll event is still to come.
    y = end();
    long = height();
    const before = seen(last);
    if (!scrolling) await arrive();
    await waitFor(() => expect(height()).toBeLessThan(long));
    expect(window.scrollY).toBe(end());
    expect(seen(last)).toBe(before);
  });
});
