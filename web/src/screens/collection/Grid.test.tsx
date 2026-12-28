import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { t } from "../../i18n";
import { selection } from "../../organise/selection";
import { doubleClick, mouseClick } from "../timeline/clicks.test-utils";
import { BAR, toolbarHeight } from "../timeline/toolbar.test-utils";
import { Grid } from "./Grid";

const WIDTH = 1000;
const entry = (id: string, captured?: string) => ({ id, mime: "image/jpeg", version: "v1", thumb: true, ...(captured === undefined ? {} : { captured }) });

let pages: Record<string, unknown> = {};
let calls: string[] = [];
let client: QueryClient;

function start(writer: boolean) {
  const root = createRootRoute({ component: Outlet });
  const favourites = createRoute({
    getParentRoute: () => root,
    path: "/favorites/$slug",
    component: () => (
      <Grid
        slug="family"
        filter={{ favorite: true }}
        scope={{ key: "favorites:family", slug: "family", writer, all: { favorite: true }, favorites: true }}
        heading={{ title: "Favourites" }}
        empty="Nothing here"
        link={(id) => ({ to: "/favorites/$slug/$assetId", params: { slug: "family", assetId: id } })}
      />
    ),
  });
  const asset = createRoute({ getParentRoute: () => favourites, path: "$assetId", component: () => <p>the viewer</p> });
  const router = createRouter({
    routeTree: root.addChildren([favourites.addChildren([asset])]),
    history: createMemoryHistory({ initialEntries: ["/favorites/family"] }),
    defaultPreload: false,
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
  Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      calls.push(path);
      const url = new URL(path, "http://x");
      if (url.pathname.endsWith("/assets/ids")) return new Response(JSON.stringify({ ids: ["a", "b", "c"] }));
      const page = pages[url.searchParams.get("after") ?? ""];
      return new Response(JSON.stringify(page ?? { error: "none" }), { status: page ? 200 : 404 });
    }),
  );
});
afterEach(() => {
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);

describe("the collection grid", () => {
  it("puts the dated photos under a heading per day and the undated ones under No date after them", async () => {
    pages = { "": { items: [entry("a", "2024-05-02T10:00:00"), entry("b", "2024-05-01T10:00:00"), entry("u")], more: false } };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "u"]));
    const headings = screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent);
    expect(headings).toHaveLength(3);
    expect(headings.at(-1)).toBe("No date");
    // The libraries aside (the toolbar names the one shown), the first read is the first page.
    expect(calls.find((call) => call !== "/api/v1/libraries")).toBe("/api/v1/libraries/family/assets?favorite=1&limit=240");
  });

  it("asks for the next page with the cursor the server gave once the end is near", async () => {
    pages = {
      "": { items: [entry("a", "2024-05-02T10:00:00")], more: true, next: "n 1" },
      "n 1": { items: [entry("b", "2024-05-01T10:00:00")], more: false },
    };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    expect(calls.filter((call) => call.includes("/assets?"))[1]).toBe("/api/v1/libraries/family/assets?favorite=1&limit=240&after=n%201");
  });

  it("keeps No date last when a page ends among the dated and the next begins among the undated", async () => {
    pages = {
      "": { items: [entry("a", "2024-05-02T10:00:00"), entry("b", "2024-05-01T10:00:00")], more: true, next: "n1" },
      n1: { items: [entry("u"), entry("v")], more: false },
    };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "u", "v"]));
    const headings = screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent);
    expect(headings).toHaveLength(3);
    expect(headings.at(-1)).toBe("No date");
  });

  it("gives a day that runs across two pages one heading", async () => {
    pages = {
      "": { items: [entry("a", "2024-05-02T12:00:00"), entry("b", "2024-05-02T10:00:00")], more: true, next: "n1" },
      n1: { items: [entry("c", "2024-05-02T08:00:00"), entry("u")], more: false },
    };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "c", "u"]));
    const headings = screen.getAllByRole("heading", { level: 2 });
    expect(headings).toHaveLength(2);
    expect(headings[0]!.querySelector("time")?.getAttribute("dateTime")).toBe("2024-05-02");
    expect(headings[1]!.textContent).toBe("No date");
  });

  it("selects every photo of the collection on Ctrl+A, asking for the ids of the filter", async () => {
    pages = { "": { items: [entry("a", "2024-05-02T10:00:00"), entry("b", "2024-05-01T10:00:00")], more: false } };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    const link = document.querySelector<HTMLElement>("[data-asset='a']")!;
    act(() => link.focus());
    fireEvent.keyDown(link, { key: "a", ctrlKey: true });
    await waitFor(() => expect(selection.ids().sort()).toEqual(["a", "b", "c"]));
    expect(calls.some((call) => call.includes("/assets/ids?favorite=1"))).toBe(true);
  });

  it("gives a reader no checks, and a click of the mouse opens the collection's viewer", async () => {
    pages = { "": { items: [entry("a", "2024-05-02T10:00:00")], more: false } };
    const router = start(false);
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    expect(within(document.body).queryAllByRole("button", { pressed: false })).toHaveLength(0);
    mouseClick(document.querySelector<HTMLElement>("[data-asset='a']")!);
    await waitFor(() => expect(router.state.location.pathname).toBe("/favorites/family/a"));
  });

  it("draws both hearts of a favourite below the strip of a day's heading, at the same place", async () => {
    pages = { "": { items: [{ ...entry("a", "2024-05-02T10:00:00"), favorite: true }], more: false } };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const wrapper = document.querySelector<HTMLElement>("[data-asset='a']")!.parentElement!;
    const top = within(wrapper).getByRole("img", { name: t("timeline.favourite") }).style.top;
    expect(top).toBe("52px");
    fireEvent.pointerMove(wrapper, { pointerType: "mouse" });
    expect(within(wrapper).getByRole("button", { name: /^Favourite / }).style.top).toBe(top);
  });

  it("picks a photo with a click of the mouse and opens the collection's viewer with a double-click, the selection as it was", async () => {
    pages = { "": { items: [entry("a", "2024-05-02T10:00:00"), entry("b", "2024-05-01T10:00:00")], more: false } };
    const router = start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    const tile = (id: string) => document.querySelector<HTMLElement>(`[data-asset='${id}']`)!;
    expect(mouseClick(tile("a"))).toBe(false);
    expect(selection.ids()).toEqual(["a"]);
    doubleClick(tile("b"));
    await waitFor(() => expect(router.state.location.pathname).toBe("/favorites/family/b"));
    expect(selection.ids()).toEqual(["a"]);
  });

  it("takes a photo moved to the trash with its tile's menu out of the collection at once: one asset.trash for that one id", async () => {
    pages = { "": { items: [entry("a", "2024-05-02T10:00:00"), entry("b", "2024-05-01T10:00:00")], more: false } };
    const posts: { op: string; args: Record<string, unknown> }[] = [];
    const ok = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (path, init) => {
      if (init?.method !== "POST") return ok(path);
      posts.push(JSON.parse(String(init.body)));
      return new Response(JSON.stringify({ seq: 1, op_id: "o", duplicate: false }));
    });
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    fireEvent.pointerMove(document.querySelector<HTMLElement>("[data-asset='b']")!.parentElement!, { pointerType: "mouse" });
    fireEvent.click(screen.getByRole("button", { name: /^More actions for / }));
    fireEvent.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: "Move to trash" }));
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    expect(posts).toMatchObject([{ op: "asset.trash", args: { assets: ["b"] } }]);
  });

  it("says what an empty collection says", async () => {
    pages = { "": { items: [], more: false } };
    start(true);
    expect(await screen.findByText("Nothing here")).toBeTruthy();
  });

  describe("the size of the photos", () => {
    // The window's scroll position is the test's: it changes at once, and the scroll event comes after, as in a browser.
    let y = 0;
    const moveTo = (to: number) => {
      const next = Math.max(0, to);
      if (next === y) return;
      y = next;
      queueMicrotask(() => window.dispatchEvent(new Event("scroll")));
    };
    beforeEach(() => {
      y = 0;
      vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
      vi.spyOn(window, "scrollTo").mockImplementation(((x: number | ScrollToOptions, to?: number) => {
        moveTo(typeof x === "number" ? (to ?? 0) : (x.top ?? y));
      }) as typeof window.scrollTo);
    });
    afterEach(async () => {
      // The size is one for the page: the next test starts from the usual one.
      const { setSize } = await import("../timeline/size");
      setSize(1);
      window.localStorage.clear();
    });

    /** Where a tile is from the top of the window, and how high. */
    const seen = (id: string) => {
      const tile = document.querySelector<HTMLElement>(`[data-asset="${id}"]`)!;
      const box = tile.closest<HTMLElement>("[style*='left']") ?? tile;
      const band = tile.closest<HTMLElement>("[style*='translateY']")!;
      const shift = Number(/translateY\((-?[\d.]+)px\)/.exec(band.style.transform)![1]);
      return { top: shift + Number.parseFloat(box.style.top) - window.scrollY, height: Number.parseFloat(box.style.height) };
    };

    it("keeps the same photo at the top through a drag of the slider, the same share of it under the toolbar, though photos of the row above flow into its row", async () => {
      pages = { "": { items: Array.from({ length: 120 }, (_, n) => entry(`n${n}`, "2024-05-01T10:00:00")), more: false } };
      start(false);
      await waitFor(() => expect(tiles()).toContain("n0"));
      // The first photo of the day's fourth row, 20 px of it under the toolbar: far enough down the page for it to be kept
      // at every size (the page cannot go above its top).
      const tops = [...new Set(tiles().map((id) => seen(id!).top))].sort((a, b) => a - b);
      const kept = tiles().find((id) => seen(id!).top === tops[3])!;
      act(() => moveTo(seen(kept).top + window.scrollY - BAR + 20));
      await waitFor(() => expect(seen(kept).top).toBe(BAR - 20));
      const hidden = () => (BAR - seen(kept).top) / seen(kept).height;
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

    it("gives the photo at the top its place back with the size it had, after a smaller one stopped the page at its top", async () => {
      pages = { "": { items: Array.from({ length: 120 }, (_, n) => entry(`n${n}`, "2024-05-01T10:00:00")), more: false } };
      start(false);
      await waitFor(() => expect(tiles()).toContain("n0"));
      // The first photo of the day's second row, 20 px of it under the toolbar: near the top of the page.
      const first = seen("n0").top;
      const kept = tiles().find((id) => id !== undefined && seen(id).top > first)!;
      act(() => moveTo(seen(kept).top + window.scrollY - BAR + 20));
      await waitFor(() => expect(seen(kept).top).toBe(BAR - 20));
      const slider = screen.getByRole("slider", { name: t("timeline.size") });
      act(() => {
        fireEvent.change(slider, { target: { value: "0.6" } });
      });
      await waitFor(() => expect(slider).toHaveProperty("value", "0.6"));
      // Its place would need the page above its top: the page stops there, the photo higher than it was.
      expect(y).toBe(0);
      expect(seen(kept).top).toBeLessThan(BAR - 20);
      act(() => {
        fireEvent.change(slider, { target: { value: "1" } });
      });
      await waitFor(() => expect(slider).toHaveProperty("value", "1"));
      expect(seen(kept).top).toBeCloseTo(BAR - 20, 6);
    });
  });
});
