import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { Viewer } from "./Viewer";
import "./timeline/Tile";

type Entry = { id: string; mime?: string; captured?: string; name?: string; thumb?: boolean; duration_ms?: number; live_video?: boolean };
const entry = (e: Entry) => ({ mime: "image/jpeg", version: "v1", thumb: true, ...e });
const fullAsset = (e: Entry, more: Record<string, unknown> = {}) => ({
  ...entry(e),
  sort_ts: 1,
  imported_at: "2024-01-01T00:00:00Z",
  favorite: false,
  tags: [],
  albums: [],
  files: [{ role: "primary", mime: e.mime ?? "image/jpeg", content_hash: `h-${e.id}`, size: 2500, name: e.name }],
  ...more,
});

let pages: Record<string, { items: unknown[]; more: boolean; next?: string }> = {};
let assets: Record<string, { status?: number; body: unknown }> = {};
let calls: string[] = [];
let level = "admin";
let posts: { path: string; body: { op_id: string; op: string; args: { assets: string[] } } }[] = [];
let opAnswer: { status: number; body: unknown } = { status: 200, body: { seq: 1, op_id: "x", duplicate: false } };
function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      calls.push(path);
      const url = new URL(path, "http://x");
      if (init?.method === "POST") {
        posts.push({ path: url.pathname, body: JSON.parse(String(init.body)) });
        return new Response(JSON.stringify(opAnswer.body), { status: opAnswer.status });
      }
      if (url.pathname.endsWith("/timeline")) {
        const page = pages[url.searchParams.get("after") ?? ""];
        return new Response(JSON.stringify(page ?? { error: "none" }), { status: page ? 200 : 404 });
      }
      if (url.pathname.endsWith("/libraries")) {
        return new Response(JSON.stringify({ libraries: [{ library_id: "l", slug: "family", name: "Family", level, uploads: false, dated: 1, undated: 0, trashed: 0 }] }));
      }
      const id = url.pathname.split("/").at(-1) ?? "";
      const found = assets[id];
      if (!found) return new Response(JSON.stringify({ error: "no such asset" }), { status: 404 });
      return new Response(JSON.stringify(found.body), { status: found.status ?? 200 });
    }),
  );
}

let client: QueryClient;
function start(at: string, state?: { fromTimeline: true }, strict = false) {
  const root = createRootRoute({ component: Outlet });
  const photos = createRoute({ getParentRoute: () => root, path: "/photos/$slug", component: () => (
      <>
        <p>the timeline</p>
        <Outlet />
      </>
    ),
  });
  const photo = createRoute({
    getParentRoute: () => photos,
    path: "$assetId",
    component: function Page() {
      const { assetId } = photo.useParams();
      return <Viewer slug="family" undated={false} assetId={assetId} />;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([photos.addChildren([photo])]),
    history: createMemoryHistory({ initialEntries: state ? ["/photos/family", at] : [at], ...(state ? { initialIndex: 1 } : {}) }),
    defaultPreload: false,
  });
  if (state) void router.navigate({ to: at, state, replace: true });
  const tree = (
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>
  );
  render(strict ? <StrictMode>{tree}</StrictMode> : tree);
  return router;
}
const path = (router: ReturnType<typeof start>) => router.state.location.pathname;
const dialog = () => screen.getByRole("dialog", { name: "Photo" });
const gone = () => waitFor(() => expect(screen.queryByRole("dialog", { hidden: true })).toBeNull());
const videoOf = () => dialog().querySelector("video");

beforeEach(() => {
  calls = [];
  posts = [];
  level = "admin";
  opAnswer = { status: 200, body: { seq: 1, op_id: "x", duplicate: false } };
  pages = {};
  assets = {};
  client = createQueryClient();
  serve();
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const one = (e: Entry) => {
  pages = { "": { items: [entry(e)], more: false } };
};
// What the timeline had read before the viewer was opened from it.
const loaded = () => client.setQueryData(["timeline", "family", false], { pages: [pages[""]], pageParams: [undefined] });

describe("the viewer shows each kind of asset", () => {
  it("shows a picture as its 1440 thumbnail named by its file, never the original, with its original to download", async () => {
    one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
    start("/photos/family/a");
    const img = await screen.findByRole("img", { name: "beach.jpg" });
    expect(img.getAttribute("src")).toBe("/t/a/1440?v=v1");
    expect(dialog().querySelector('[src^="/o/"]')).toBeNull();
    const link = screen.getByRole("link", { name: "Original" });
    expect(link.getAttribute("href")).toBe("/o/a");
    expect(link.getAttribute("download")).toBe("beach.jpg");
    expect(screen.queryByRole("button", { name: "Play live photo" })).toBeNull();
    expect(screen.getByText("Saturday, 2 March 2024").tagName).toBe("TIME");
    expect(screen.getByText("10:30").tagName).toBe("TIME");
    expect(dialog().querySelector("p [translate=no]")?.textContent).toBe("beach.jpg");
  });

  it("says there is no date for an asset without one", async () => {
    one({ id: "a" });
    start("/photos/family/a");
    expect(await screen.findByText("No date")).toBeTruthy();
  });

  it("shows a video as a player with its poster, which does not start by itself, reading the original", async () => {
    one({ id: "v", mime: "video/mp4", name: "clip.mp4", duration_ms: 65000 });
    start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    const video = videoOf()!;
    expect(video.getAttribute("src")).toBe("/o/v");
    expect(video.getAttribute("poster")).toBe("/t/v/1440?v=v1");
    expect(video.controls).toBe(true);
    expect(video.getAttribute("preload")).toBe("metadata");
    expect(video.autoplay).toBe(false);
    expect(video.getAttribute("aria-label")).toBe("clip.mp4");
    expect(screen.getByText("1:05")).toBeTruthy();
  });

  it("shows the still frame, a sentence and a download link when a video cannot be played", async () => {
    one({ id: "v", mime: "video/mp4", name: "clip.mp4" });
    start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    fireEvent.error(videoOf()!);
    expect(await screen.findByText("This browser cannot play this video.")).toBeTruthy();
    expect(videoOf()).toBeNull();
    expect(screen.getByRole("img", { name: "clip.mp4" }).getAttribute("src")).toBe("/t/v/1440?v=v1");
    expect(screen.getByRole("link", { name: "Download the original" }).getAttribute("href")).toBe("/o/v");
  });

  it("shows the placeholder, and still the original link, for an asset without a thumbnail", async () => {
    one({ id: "a", mime: "image/heic", thumb: false, name: "x.heic" });
    start("/photos/family/a");
    expect(await screen.findByText("This build cannot show this type yet. The original is safe on disk.")).toBeTruthy();
    expect(screen.getAllByText("HEIC").map((el) => el.tagName)).toContain("B");
    expect(dialog().querySelector("img")).toBeNull();
    expect(screen.getByRole("link", { name: "Original" }).getAttribute("href")).toBe("/o/a");
  });

  it("shows a GIF as its original, which moves, and its still thumbnail when that fails", async () => {
    one({ id: "g", mime: "image/gif", name: "party.gif" });
    start("/photos/family/g");
    const img = await screen.findByRole("img", { name: "party.gif" });
    expect(img.getAttribute("src")).toBe("/o/g");
    fireEvent.error(img);
    expect(screen.getByRole("img", { name: "party.gif" }).getAttribute("src")).toBe("/t/g/1440?v=v1");
  });

  it("shows a GIF as its still thumbnail to a person who wants less motion", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query.includes("reduced-motion") }));
    one({ id: "g", mime: "image/gif", name: "party.gif" });
    start("/photos/family/g");
    expect((await screen.findByRole("img", { name: "party.gif" })).getAttribute("src")).toBe("/t/g/1440?v=v1");
  });

  it("shows the placeholder when the thumbnail fails to load", async () => {
    one({ id: "a", name: "beach.jpg" });
    start("/photos/family/a");
    fireEvent.error(await screen.findByRole("img", { name: "beach.jpg" }));
    expect(await screen.findByText("This build cannot show this type yet. The original is safe on disk.")).toBeTruthy();
  });

  it("shows a video without a thumbnail with no poster", async () => {
    one({ id: "v", mime: "video/mp4", thumb: false });
    start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    expect(videoOf()!.hasAttribute("poster")).toBe(false);
    expect(videoOf()!.getAttribute("aria-label")).toBe("Video");
  });

  it("works when effects run twice, as under StrictMode", async () => {
    one({ id: "v", mime: "video/mp4" });
    start("/photos/family/v", undefined, true);
    await waitFor(() => expect(videoOf()).not.toBeNull());
    expect(videoOf()!.getAttribute("src")).toBe("/o/v");
  });
});

describe("a Live Photo", () => {
  const live = () => one({ id: "p", name: "p.heic", live_video: true });

  it("plays its video in place of the picture from a button, and brings the picture and button back when it ends", async () => {
    live();
    start("/photos/family/p");
    await screen.findByRole("img", { name: "p.heic" });
    fireEvent.click(screen.getByRole("button", { name: "Play live photo" }));
    const video = videoOf()!;
    expect(video.getAttribute("src")).toBe("/o/p?role=live_video");
    expect(video.controls).toBe(false);
    expect(video.getAttribute("preload")).toBe("auto");
    expect(video.muted).toBe(false);
    expect(dialog().querySelector("img")).toBeNull();
    expect(screen.queryByRole("button", { name: "Play live photo" })).toBeNull();
    fireEvent.ended(video);
    expect(await screen.findByRole("img", { name: "p.heic" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Play live photo" })).toBeTruthy();
    expect(videoOf()).toBeNull();
  });

  it("brings the picture back without the button when its video fails", async () => {
    live();
    start("/photos/family/p");
    await screen.findByRole("img", { name: "p.heic" });
    fireEvent.click(screen.getByRole("button", { name: "Play live photo" }));
    fireEvent.error(videoOf()!);
    expect(await screen.findByRole("img", { name: "p.heic" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Play live photo" })).toBeNull();
  });

  it("ignores a play that is refused", async () => {
    live();
    vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.reject(new Error("no")));
    start("/photos/family/p");
    await screen.findByRole("img", { name: "p.heic" });
    fireEvent.click(screen.getByRole("button", { name: "Play live photo" }));
    await act(async () => {});
    expect(videoOf()).not.toBeNull();
  });
});

describe("leaving a video", () => {
  it("removes the listeners first, then pauses, removes the source and loads, and shows no fallback", async () => {
    pages = { "": { items: [entry({ id: "v", mime: "video/mp4" }), entry({ id: "b", name: "b.jpg" })], more: false } };
    const router = start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    const video = videoOf()!;
    const order: string[] = [];
    const abort = AbortController.prototype.abort;
    vi.spyOn(AbortController.prototype, "abort").mockImplementation(function (this: AbortController) {
      order.push("listeners");
      return abort.call(this);
    });
    // A browser can raise an error when the source goes; it must find nobody listening.
    vi.spyOn(video, "pause").mockImplementation(() => {
      order.push("pause");
      fireEvent.error(video);
    });
    const remove = video.removeAttribute.bind(video);
    vi.spyOn(video, "removeAttribute").mockImplementation((name: string) => {
      order.push(`remove ${name}`);
      remove(name);
    });
    vi.spyOn(video, "load").mockImplementation(() => {
      order.push("load");
    });
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "b.jpg" });
    expect(path(router)).toBe("/photos/family/b");
    expect(order.slice(-4)).toEqual(["listeners", "pause", "remove src", "load"]);
    expect(video.hasAttribute("src")).toBe(false);
    expect(screen.queryByText("This browser cannot play this video.")).toBeNull();
  });

  it("stops the video when the viewer is closed", async () => {
    one({ id: "v", mime: "video/mp4" });
    const router = start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    const video = videoOf()!;
    const load = vi.spyOn(video, "load");
    fireEvent(dialog(), new Event("cancel", { cancelable: true }));
    await gone();
    expect(load).toHaveBeenCalled();
    expect(video.hasAttribute("src")).toBe(false);
    expect(path(router)).toBe("/photos/family");
  });
});

describe("next and previous", () => {
  const three = () => {
    pages = { "": { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" }), entry({ id: "c", name: "c.jpg" })], more: false } };
  };

  it("steps with the arrow keys and replaces the address, so that history does not grow", async () => {
    three();
    const router = start("/photos/family/b");
    await screen.findByRole("img", { name: "b.jpg" });
    const length = router.history.length;
    fireEvent.keyDown(dialog(), { key: "ArrowRight" });
    await screen.findByRole("img", { name: "c.jpg" });
    expect(path(router)).toBe("/photos/family/c");
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    await screen.findByRole("img", { name: "b.jpg" });
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    await screen.findByRole("img", { name: "a.jpg" });
    expect(router.history.length).toBe(length);
  });

  it("does not step with the arrow keys from inside a video, or from a field", async () => {
    pages = { "": { items: [entry({ id: "v", mime: "video/mp4" }), entry({ id: "b", name: "b.jpg" })], more: false } };
    const router = start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    fireEvent.keyDown(videoOf()!, { key: "ArrowRight" });
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/v");
    const field = document.createElement("input");
    dialog().append(field);
    fireEvent.keyDown(field, { key: "ArrowRight" });
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/v");
    fireEvent.keyDown(dialog(), { key: "ArrowRight" });
    await screen.findByRole("img", { name: "b.jpg" });
  });

  it("disables previous at the first item and next at the last when there is no more", async () => {
    three();
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    const previous = screen.getByRole("button", { name: "Previous" }) as HTMLButtonElement;
    const next = screen.getByRole("button", { name: "Next" }) as HTMLButtonElement;
    expect(previous.disabled).toBe(true);
    expect(next.disabled).toBe(false);
    fireEvent.click(next);
    fireEvent.click(await screen.findByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "c.jpg" });
    expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("fetches the next page at the end of the loaded items and then steps to its first item", async () => {
    pages = {
      "": { items: [entry({ id: "a", name: "a.jpg" })], more: true, next: "n1" },
      n1: { items: [entry({ id: "b", name: "b.jpg" })], more: false },
    };
    // Held back, to see that the step waits for the page.
    let release = () => {};
    const gate = new Promise<void>((done) => (release = done));
    const first = globalThis.fetch;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (path.includes("after=")) await gate;
      return first(path, init);
    });
    const router = start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    const next = screen.getByRole("button", { name: "Next" }) as HTMLButtonElement;
    await waitFor(() => expect(next.disabled).toBe(false));
    fireEvent.click(next);
    expect(path(router)).toBe("/photos/family/a");
    release();
    await screen.findByRole("img", { name: "b.jpg" });
    expect(path(router)).toBe("/photos/family/b");
    expect(calls.filter((call) => call.includes("after=n1"))).toHaveLength(1);
  });

  it("asks for the next page when within twelve items of the end", async () => {
    const many = Array.from({ length: 14 }, (_, i) => entry({ id: `i${i}` }));
    pages = { "": { items: many, more: true, next: "n1" }, n1: { items: [entry({ id: "z" })], more: false } };
    start("/photos/family/i0");
    await waitFor(() => expect(dialog().querySelector("img")).not.toBeNull());
    await act(async () => {});
    expect(calls.some((call) => call.includes("after=n1"))).toBe(false);
    start("/photos/family/i2");
    await waitFor(() => expect(calls.some((call) => call.includes("after=n1"))).toBe(true));
  });

  it("reads the asset for an address opened directly, with neither previous nor next", async () => {
    pages = { "": { items: [entry({ id: "a" })], more: false } };
    assets = { x: { body: fullAsset({ id: "x", name: "x.jpg" }) } };
    start("/photos/family/x");
    expect((await screen.findByRole("img", { name: "x.jpg" })).getAttribute("src")).toBe("/t/x/1440?v=v1");
    expect(calls).toContain("/api/v1/assets/x");
    expect((screen.getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows an item of the loaded pages at once, without reading the asset", async () => {
    one({ id: "a", name: "a.jpg" });
    loaded();
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    expect(calls.some((call) => call.includes("/assets/"))).toBe(false);
  });
});

describe("what is not there, and what fails", () => {
  it("says there is nothing at the address, with a close button, on a 404", async () => {
    pages = { "": { items: [], more: false } };
    start("/photos/family/nope");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy();
  });

  it("shows the error and a way to try again on another failure, and loading before", async () => {
    pages = { "": { items: [], more: false } };
    assets = { x: { status: 500, body: {} } };
    start("/photos/family/x");
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("says it is loading while neither the list nor the asset has answered", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    start("/photos/family/x");
    expect(await screen.findByText("Loading")).toBeTruthy();
  });

  it("keeps the picture when reading the list again fails", async () => {
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    vi.stubGlobal("fetch", async () => new Response("{}", { status: 500 }));
    await act(async () => {
      await client.refetchQueries({ queryKey: ["timeline"] });
    });
    expect(screen.getByRole("img", { name: "a.jpg" })).toBeTruthy();
  });

  it("does not throw when the queries are reset", async () => {
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await act(async () => {
      client.getQueryCache().getAll().forEach((query) => query.reset());
    });
    expect(dialog()).toBeTruthy();
  });
});

describe("closing", () => {
  it("replaces the address with the timeline when Escape is pressed and the address was not reached from it", async () => {
    one({ id: "a", name: "a.jpg" });
    const router = start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    const length = router.history.length;
    fireEvent(dialog(), new Event("cancel", { cancelable: true }));
    await gone();
    expect(path(router)).toBe("/photos/family");
    expect(router.history.length).toBe(length);
  });

  it("goes back in history when the address was reached from the timeline, also after steps", async () => {
    pages = { "": { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" })], more: false } };
    const router = start("/photos/family/a", { fromTimeline: true });
    await screen.findByRole("img", { name: "a.jpg" });
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "b.jpg" });
    expect(router.state.location.state.fromTimeline).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await gone();
    expect(path(router)).toBe("/photos/family");
  });
});

describe("the details", () => {
  it("are closed at first, read when opened, and show only what is known, and stay open for the next asset", async () => {
    one({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" });
    loaded();
    assets = {
      a: {
        body: fullAsset(
          { id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" },
          { width: 4000, height: 3000, camera_make: "Fuji", camera_model: "X100", tags: ["beach"], gps: { lat: 1.5, lon: 2.25 }, captured_offset_min: 120, favorite: true,
            files: [
              { role: "primary", mime: "image/jpeg", content_hash: "h1", size: 2500, name: "a.jpg" },
              { role: "live_video", mime: "video/quicktime", content_hash: "h2", size: 9000, name: "a.mov" },
            ] },
        ),
      },
    };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    expect(calls.some((call) => call.includes("/assets/"))).toBe(false);
    const toggle = screen.getByRole("button", { name: "Details" });
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-pressed")).toBe("true");
    const list = await waitFor(() => {
      const found = dialog().querySelector("dl");
      expect(found).not.toBeNull();
      return found!;
    });
    const terms = Array.from(list.querySelectorAll("dt")).map((dt) => dt.textContent);
    expect(terms).toEqual(["Taken", "Camera", "File", "Type", "Library", "Place", "Tags", "Favourite", "Other files"]);
    expect(within(list).getByText("UTC+2")).toBeTruthy();
    expect(within(list).getByText("4,000 × 3,000")).toBeTruthy();
    expect(within(list).getByText("a.mov")).toBeTruthy();
    expect(within(list).getByText("beach").getAttribute("translate")).toBe("no");
    await waitFor(() => expect(within(list).getByText("Family")).toBeTruthy());
    // Remembered for the session: closed by hand for the following tests.
    fireEvent.click(toggle);
    expect(dialog().querySelector("dl")).toBeNull();
  });

  it("leave out a line for what is absent", async () => {
    one({ id: "a", name: "a.jpg" });
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }) } };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    fireEvent.click(screen.getByRole("button", { name: "Details" }));
    await waitFor(() => expect(dialog().querySelector("dl")).not.toBeNull());
    const terms = Array.from(dialog().querySelectorAll("dt")).map((dt) => dt.textContent);
    expect(terms).toContain("File");
    for (const absent of ["Taken", "Place", "Description", "Title", "Favourite", "Other files"]) expect(terms).not.toContain(absent);
    expect(terms).not.toContain("Camera");
    expect(terms).not.toContain("Tags");
    fireEvent.click(screen.getByRole("button", { name: "Details" }));
  });
});

describe("the viewer moves a picture to the trash", () => {
  const three = () => {
    pages = { "": { items: [entry({ id: "a" }), entry({ id: "b" }), entry({ id: "c" })], more: false } };
  };
  const press = () => fireEvent.click(screen.getByRole("button", { name: "Move to trash" }));

  it("has no button for a reader", async () => {
    level = "reader";
    three();
    start("/photos/family/b");
    await screen.findByRole("button", { name: "Details" });
    await waitFor(() => expect(calls.some((c) => c.endsWith("/libraries"))).toBe(true));
    expect(screen.queryByRole("button", { name: "Move to trash" })).toBeNull();
  });

  it("sends one asset.trash with a ULID and goes on to the next picture", async () => {
    three();
    const router = start("/photos/family/b");
    await screen.findByRole("button", { name: "Move to trash" });
    press();
    await waitFor(() => expect(path(router)).toBe("/photos/family/c"));
    expect(posts).toHaveLength(1);
    expect(posts[0]!.path).toBe("/api/v1/libraries/family/ops");
    expect(posts[0]!.body.op).toBe("asset.trash");
    expect(posts[0]!.body.args).toEqual({ assets: ["b"] });
    expect(posts[0]!.body.op_id).toMatch(/^[0-7][0-9A-HJKMNP-TV-Z]{25}$/);
    expect(await screen.findByText("Moved to the trash.")).toBeTruthy();
  });

  it("goes to the previous picture from the last one", async () => {
    three();
    const router = start("/photos/family/c");
    await screen.findByRole("button", { name: "Move to trash" });
    press();
    await waitFor(() => expect(path(router)).toBe("/photos/family/b"));
  });

  it("closes the viewer when the only picture was moved", async () => {
    one({ id: "a" });
    const router = start("/photos/family/a");
    await screen.findByRole("button", { name: "Move to trash" });
    press();
    await waitFor(() => expect(path(router)).toBe("/photos/family"));
  });

  it("undoes with asset.restore and shows that picture again", async () => {
    three();
    const router = start("/photos/family/b");
    await screen.findByRole("button", { name: "Move to trash" });
    press();
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.op).toBe("asset.restore");
    expect(posts[1]!.body.args).toEqual({ assets: ["b"] });
    await waitFor(() => expect(path(router)).toBe("/photos/family/b"));
    await waitFor(() => expect(screen.queryByText("Moved to the trash.")).toBeNull());
  });

  it("stays on the picture and says so when the press fails", async () => {
    three();
    opAnswer = { status: 403, body: { error: "not allowed" } };
    const router = start("/photos/family/b");
    await screen.findByRole("button", { name: "Move to trash" });
    press();
    expect((await screen.findByRole("alert")).textContent).toContain("not allowed");
    expect(path(router)).toBe("/photos/family/b");
    expect(screen.queryByText("Moved to the trash.")).toBeNull();
  });
});
