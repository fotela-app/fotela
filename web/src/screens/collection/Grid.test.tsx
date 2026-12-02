import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { selection } from "../../organise/selection";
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
        title={<h1>Favourites</h1>}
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
}

beforeEach(() => {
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
    expect(calls[0]).toBe("/api/v1/libraries/family/assets?favorite=1&limit=240");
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

  it("gives a reader no checks", async () => {
    pages = { "": { items: [entry("a", "2024-05-02T10:00:00")], more: false } };
    start(false);
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    expect(within(document.body).queryAllByRole("button", { pressed: false })).toHaveLength(0);
  });

  it("says what an empty collection says", async () => {
    pages = { "": { items: [], more: false } };
    start(true);
    expect(await screen.findByText("Nothing here")).toBeTruthy();
  });
});
