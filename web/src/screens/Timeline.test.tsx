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
import { createQueryClient, listenForFocus } from "../api/queries";
import { formatMoment } from "../i18n";
import { Timeline } from "./Timeline";

type Entry = { id: string; mime?: string; captured?: string; name?: string; thumb?: boolean; duration_ms?: number; live_video?: boolean };
const entry = (e: Entry) => ({ mime: "image/jpeg", version: "v1", thumb: true, ...e });

// ---- the observer: a test says when the element is in reach ----------------
type Watch = { callback: IntersectionObserverCallback; elements: Set<Element>; live: boolean };
let watches: Watch[] = [];
let tall = false; // a window so tall that the end stays in reach: a watched element is reported at once
function inReach() {
  for (const watch of watches.filter((w) => w.live && w.elements.size)) {
    watch.callback([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver);
  }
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
function start(undated = false, at = undated ? "/no-date/family" : "/photos/family") {
  const root = createRootRoute({ component: Outlet });
  const photos = createRoute({
    getParentRoute: () => root,
    path: "/photos/$slug",
    component: () => <Timeline slug="family" undated={false} />,
  });
  const photo = createRoute({ getParentRoute: () => photos, path: "$assetId", component: () => <p>the viewer</p> });
  const noDate = createRoute({
    getParentRoute: () => root,
    path: "/no-date/$slug",
    component: () => <Timeline slug="family" undated />,
  });
  const router = createRouter({
    routeTree: root.addChildren([photos.addChildren([photo]), noDate]),
    history: createMemoryHistory({ initialEntries: [at] }),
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
  watches = [];
  tall = false;
  calls = [];
  pages = {};
  client = createQueryClient();
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      private watch: Watch;
      constructor(callback: IntersectionObserverCallback) {
        this.watch = { callback, elements: new Set(), live: true };
        watches.push(this.watch);
      }
      observe(element: Element) {
        this.watch.elements.add(element);
        if (tall) {
          const watch = this.watch;
          queueMicrotask(() => {
            if (watch.live) watch.callback([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver);
          });
        }
      }
      unobserve(element: Element) {
        this.watch.elements.delete(element);
      }
      disconnect() {
        this.watch.live = false;
      }
    },
  );
  Element.prototype.scrollIntoView = vi.fn();
  serve();
});
afterEach(() => vi.unstubAllGlobals());

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);

describe("the timeline", () => {
  it("asks for the second page with the cursor the server gave and appends it, and asks for nothing after the last", async () => {
    pages = {
      "": { body: { items: [entry({ id: "a", captured: "2024-03-02T10:00:00" })], more: true, next: "n 1" } },
      "n 1": { body: { items: [entry({ id: "b", captured: "2024-03-01T10:00:00" })], more: false } },
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    expect(timelineCalls()).toEqual(["/api/v1/libraries/family/timeline?undated=0&limit=240"]);
    expect(screen.getByRole("status").textContent).toBe("");
    act(() => inReach());
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    expect(timelineCalls()[1]).toBe("/api/v1/libraries/family/timeline?undated=0&limit=240&after=n%201");
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("2 shown: that is all of them."));
    act(() => inReach());
    await new Promise((done) => setTimeout(done, 20));
    expect(timelineCalls()).toHaveLength(2);
  });

  it("loads again after a page arrives while the end is still in reach, until the last page", async () => {
    pages = {
      "": { body: { items: [entry({ id: "a" })], more: true, next: "n1" } },
      n1: { body: { items: [entry({ id: "b" })], more: true, next: "n2" } },
      n2: { body: { items: [entry({ id: "c" })], more: false } },
    };
    tall = true;
    start(true);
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
    act(() => inReach());
    const retry = await screen.findByRole("button", { name: "Try again" });
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(tiles()).toEqual(["a"]);
    const asked = timelineCalls().length;
    act(() => inReach());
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
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["v", "l"]));
    const video = document.querySelector<HTMLElement>("[data-asset=v]")!;
    expect(video.querySelector("img")).toBeNull();
    expect(video.querySelector("b")?.textContent).toBe("Video");
    expect(video.textContent).toContain("1:05");
    expect(document.querySelector("[data-asset=l]")?.textContent).toContain("LIVE");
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
    expect(a.getAttribute("href")).toBe("/photos/family/a");
    const b = screen.getByRole("link", { name: "JPEG, IMG_0001.jpg" });
    expect(b.getAttribute("href")).toBe("/photos/family/b");
  });

  it("links the tiles of the undated timeline to the undated viewer, with no month headings", async () => {
    pages = { "": { body: { items: [entry({ id: "a", name: "x.jpg" })], more: false } } };
    start(true);
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    expect(screen.getByRole("link", { name: "JPEG, x.jpg" }).getAttribute("href")).toBe("/no-date/family/a");
    expect(screen.queryAllByRole("heading", { level: 2 })).toHaveLength(0);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("No date");
  });

  it("puts a month heading above its tiles, and Unknown above those without a time", async () => {
    pages = {
      "": {
        body: {
          items: [entry({ id: "a", captured: "2024-03-02T10:30:00" }), entry({ id: "b" })],
          more: false,
        },
      },
    };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(headings).toEqual(["March 2024", "Unknown"]);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Photos");
  });

  it("says that there is nothing yet, and that every photo has a date", async () => {
    pages = { "": { body: { items: [], more: false } } };
    start();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Nothing here yet."));
    document.body.replaceChildren();
    start(true);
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

  it("keeps the tiles in the document when a new month arrives above them", async () => {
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

  it("keeps the photo at the top of the view where it was when something arrived above it", async () => {
    listenForFocus();
    pages = { "": { body: { items: [entry({ id: "a" }), entry({ id: "b" }), entry({ id: "c" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b", "c"]));
    vi.spyOn(window, "scrollY", "get").mockReturnValue(150);
    const scrollBy = vi.fn();
    vi.spyOn(window, "scrollBy").mockImplementation(scrollBy);
    // Every tile is 100 px high, the page is scrolled by 150 px.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const at = Array.from(document.querySelectorAll("[data-asset]")).indexOf(this);
      const top = at < 0 ? 0 : at * 100 - 150;
      return { top, bottom: top + 100, left: 0, right: 100, width: 100, height: 100, x: 0, y: top, toJSON() {} };
    });
    pages[""] = {
      body: { items: [entry({ id: "x" }), entry({ id: "y" }), entry({ id: "a" }), entry({ id: "b" }), entry({ id: "c" })], more: false },
    };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(tiles()).toEqual(["x", "y", "a", "b", "c"]));
    // b was at -50 and is now at 150.
    expect(scrollBy).toHaveBeenCalledWith(0, 200);
  });

  it("does not scroll at the very top, so that new photos appear", async () => {
    listenForFocus();
    pages = { "": { body: { items: [entry({ id: "a" })], more: false } } };
    start();
    await waitFor(() => expect(tiles()).toEqual(["a"]));
    const scrollBy = vi.spyOn(window, "scrollBy").mockImplementation(() => {});
    pages[""] = { body: { items: [entry({ id: "x" }), entry({ id: "a" })], more: false } };
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(tiles()).toEqual(["x", "a"]));
    expect(scrollBy).not.toHaveBeenCalled();
  });

  it("makes the timeline inert while the viewer is open, and focuses the tile when it closes", async () => {
    pages = { "": { body: { items: [entry({ id: "a" }), entry({ id: "b" })], more: false } } };
    const router = start();
    await waitFor(() => expect(tiles()).toEqual(["a", "b"]));
    await act(() => router.navigate({ to: "/photos/$slug/$assetId", params: { slug: "family", assetId: "b" } }));
    await screen.findByText("the viewer");
    expect(document.querySelector("[data-asset=b]")?.closest("[inert]")).not.toBeNull();
    expect(tiles()).toEqual(["a", "b"]);
    await act(() => router.navigate({ to: "/photos/$slug", params: { slug: "family" } }));
    await waitFor(() => expect(screen.queryByText("the viewer")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-asset=b]")));
    expect(document.querySelector("[inert]")).toBeNull();
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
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
});
