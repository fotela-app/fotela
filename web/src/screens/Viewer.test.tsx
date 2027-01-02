import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { swipeStep, Viewer } from "./Viewer";
import "./timeline/Tile";

type Entry = { id: string; mime?: string; captured?: string; name?: string; thumb?: boolean; duration_ms?: number; live_video?: boolean; aspect?: number };
const entry = (e: Entry) => ({ mime: "image/jpeg", version: "v1", thumb: true, captured: "2024-03-02T10:30:00", ...e });
// An asset the no-date list shows: nothing says when it was taken.
const bare = (e: Entry) => {
  const { captured: _taken, ...rest } = entry(e);
  return rest;
};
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
// The months of a dated timeline, when a test sets them; else they are made from `pages[""]`.
let calendar: { months: { month: string; count: number }[]; items: Record<string, unknown[]> } | null = null;
let level = "admin";
let posts: { path: string; body: { op_id: string; op: string; args: { assets: string[] } } }[] = [];
let opAnswer: { status: number; body: unknown } = { status: 200, body: { seq: 1, op_id: "x", duplicate: false } };
// Answers for the next posts, one each, before `opAnswer`; and what a post changes before it is answered.
let opAnswers: { status: number; body: unknown }[] = [];
let onPost: ((body: { op: string; args: Record<string, unknown> }) => void) | null = null;
let albumList: { album_id: string; title: string; count: number }[] = [];
// Assets whose read is never answered.
let held: string[] = [];
const listed = (): { id: string; captured?: string }[] =>
  (calendar ? Object.values(calendar.items).flat() : (pages[""]?.items ?? [])) as { id: string; captured?: string }[];
const monthOf = (one: { captured?: string }) => (one.captured ?? "").slice(0, 7);
function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      calls.push(path);
      const url = new URL(path, "http://x");
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body));
        posts.push({ path: url.pathname, body });
        const answer = opAnswers.shift() ?? opAnswer;
        if (answer.status < 300) onPost?.(body);
        return new Response(JSON.stringify(answer.body), { status: answer.status });
      }
      if (url.pathname.endsWith("/albums")) return new Response(JSON.stringify({ albums: albumList }));
      if (url.pathname.endsWith("/tags")) return new Response(JSON.stringify({ tags: [] }));
      if (url.pathname.endsWith("/timeline")) {
        const page = pages[url.searchParams.get("after") ?? ""];
        return new Response(JSON.stringify(page ?? { error: "none" }), { status: page ? 200 : 404 });
      }
      if (url.pathname.endsWith("/libraries")) {
        return new Response(JSON.stringify({ libraries: [{ library_id: "l", slug: "family", name: "Family", level, uploads: false, dated: 1, undated: 0, trashed: 0 }] }));
      }
      if (url.pathname.endsWith("/months")) {
        const made: { month: string; count: number }[] = [];
        for (const one of listed()) {
          const last = made.at(-1);
          if (last?.month === monthOf(one)) last.count += 1;
          else made.push({ month: monthOf(one), count: 1 });
        }
        return new Response(JSON.stringify({ months: calendar?.months ?? made }));
      }
      const inMonth = /\/months\/([^/]+)$/.exec(url.pathname);
      if (inMonth) {
        const list = calendar ? (calendar.items[inMonth[1]!] ?? []) : listed().filter((one) => monthOf(one) === inMonth[1]);
        return new Response(JSON.stringify({ items: list, more: false }));
      }
      const id = url.pathname.split("/").at(-1) ?? "";
      if (held.includes(id)) return new Promise<Response>(() => {});
      const known = listed().find((one) => one.id === id);
      const found = assets[id] ?? (known ? { body: fullAsset(known as Entry) } : undefined);
      if (!found) return new Response(JSON.stringify({ error: "no such asset" }), { status: 404 });
      return new Response(JSON.stringify(found.body), { status: found.status ?? 200 });
    }),
  );
}

let client: QueryClient;
function start(at: string, state?: { fromTimeline: true }, strict = false, undated = false) {
  const root = createRootRoute({ component: Outlet });
  const photos = createRoute({ getParentRoute: () => root, path: undated ? "/no-date/$slug" : "/photos/$slug", component: () => (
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
      return <Viewer slug="family" source={{ kind: undated ? "undated" : "dated" }} assetId={assetId} />;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([photos.addChildren([photo])]),
    history: createMemoryHistory({ initialEntries: state ? [undated ? "/no-date/family" : "/photos/family", at] : [at], ...(state ? { initialIndex: 1 } : {}) }),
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
// The arrows wait for the month the photo is in.
const ready = (name: "Next" | "Previous") =>
  waitFor(() => expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(false));
const videoOf = () => dialog().querySelector("video");
const card = () => screen.getByRole("complementary", { name: "Info" });
const info = () => fireEvent.click(screen.getByRole("button", { name: "Info" }));
// What the card's lists name, in order.
const terms = () => Array.from(card().querySelectorAll("dt")).map((dt) => dt.textContent);
/** Chooses `name` in the toolbar's menu of more actions. */
const fromMenu = async (name: string, role: "menuitem" | "menuitemcheckbox" = "menuitem") => {
  fireEvent.click(await screen.findByRole("button", { name: "More actions" }));
  fireEvent.click(within(screen.getByRole("menu", { name: "More actions" })).getByRole(role, { name }));
};

beforeEach(() => {
  // A window wider than a phone's but without room for the card beside the photo, and no choice kept: the card is
  // closed at first.
  window.sessionStorage.clear();
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(min-width: 600px)", media: query, addEventListener() {}, removeEventListener() {} }));
  calls = [];
  posts = [];
  level = "admin";
  opAnswer = { status: 200, body: { seq: 1, op_id: "x", duplicate: false } };
  opAnswers = [];
  onPost = null;
  albumList = [];
  held = [];
  pages = {};
  calendar = null;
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
const loaded = () => client.setQueryData(["timeline", "family", "month", "2024-03"], pages[""]!.items);

describe("the viewer shows each kind of asset", () => {
  it("shows a picture as its 1440 thumbnail named by its file, never the original, with its original to download", async () => {
    one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
    start("/photos/family/a");
    const img = await screen.findByRole("img", { name: "beach.jpg" });
    expect(img.getAttribute("src")).toBe("/t/a/1440?v=v1");
    expect(dialog().querySelector('[src^="/o/"]')).toBeNull();
    // One download, straight to the original: a JPEG has no copy to choose.
    const link = screen.getByRole("link", { name: "Download" });
    expect(link.getAttribute("href")).toBe("/o/a");
    expect(link.getAttribute("download")).toBe("beach.jpg");
    expect(screen.queryByRole("button", { name: "Play live photo" })).toBeNull();
    // The day and the time on one line, as the mockup's toolbar has them.
    expect(screen.getByText("2 March 2024 at 10:30").tagName).toBe("TIME");
    // With no title of its own, the photo is titled by its file's name.
    const title = screen.getByRole("heading", { level: 1 });
    expect(title.textContent).toBe("beach.jpg");
    expect(title.getAttribute("translate")).toBe("no");
  });

  it("says there is no date for an asset without one", async () => {
    pages = { "": { items: [bare({ id: "a" })], more: false } };
    start("/no-date/family/a", undefined, false, true);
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
    info();
    expect(await within(card()).findByText("1:05")).toBeTruthy();
    expect(within(card()).getByText("MP4").getAttribute("translate")).toBe("no");
    info();
  });

  it("says to try later when a photo has no picture yet and its storage is away", async () => {
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    const picture = await screen.findByRole("img", { name: "a.jpg" });
    const usual = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) =>
      path.startsWith("/t/a/1440") ? new Response("{}", { status: 503, headers: { "Fotela-Code": "storage_away" } }) : usual(path, init)));
    fireEvent.error(picture);
    expect(await screen.findByText(/^This photo can’t be shown right now/)).toBeTruthy();
    expect(screen.queryByText(/This build cannot show this type/)).toBeNull();
  });

  it("says to try later when a video's storage is away, and plays it once that is back", async () => {
    one({ id: "v", mime: "video/mp4", name: "clip.mp4" });
    start("/photos/family/v");
    await waitFor(() => expect(videoOf()).not.toBeNull());
    const usual = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) =>
      path === "/o/v" ? new Response("{}", { status: 503, headers: { "Fotela-Code": "storage_away" } }) : usual(path, init)));
    fireEvent.error(videoOf()!);
    expect(await screen.findByText(/^This video can’t be fetched right now/)).toBeTruthy();
    expect(screen.queryByText("This browser cannot play this video.")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(videoOf()?.getAttribute("src")).toBe("/o/v");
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
    expect(screen.getByRole("link", { name: "Download" }).getAttribute("href")).toBe("/o/a");
  });

  it("has one download for a HEIC with a thumbnail, a menu of the original first and then a JPEG copy", async () => {
    one({ id: "h", mime: "image/heic", name: "h.heic" });
    start("/photos/family/h");
    await screen.findByRole("img", { name: "h.heic" });
    expect(screen.queryAllByRole("link").filter((l) => l.getAttribute("href")?.startsWith("/o/") || l.getAttribute("href")?.endsWith("/jpeg"))).toEqual([]);
    const button = screen.getByRole("button", { name: "Download" });
    expect(button.getAttribute("aria-haspopup")).toBe("menu");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    const entries = within(screen.getByRole("menu", { name: "Download" })).getAllByRole("menuitem");
    expect(entries.map((e) => [e.textContent, e.getAttribute("href"), e.getAttribute("download")])).toEqual([
      ["Original (HEIC)", "/o/h", "h.heic"],
      ["JPEG copy", "/api/v1/assets/h/jpeg", ""],
    ]);
    expect(document.activeElement).toBe(entries[0]);
    fireEvent.keyDown(entries[0]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(entries[1]);
    fireEvent.keyDown(entries[1]!, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(button);
    expect((dialog() as HTMLDialogElement).open).toBe(true);
  });

  it("has one toolbar at every width: back, the title, then info, favourite, download, trash and more, whose menus open downwards", async () => {
    one({ id: "h", mime: "image/heic", name: "h.heic" });
    start("/photos/family/h");
    await screen.findByRole("img", { name: "h.heic" });
    await screen.findByRole("button", { name: "Move to trash" });
    const header = dialog().querySelector("header")!;
    expect([...header.querySelectorAll("button, a")].map((el) => el.getAttribute("title") ?? el.getAttribute("aria-label"))).toEqual([
      "Back",
      "Info",
      "Favourite",
      "Download",
      "Move to trash",
      "More actions",
    ]);
    fireEvent.click(within(header).getByRole("button", { name: "Download" }));
    expect(screen.getByRole("menu").className).toContain("top-full");
    fireEvent.click(within(header).getByRole("button", { name: "More actions" }));
    expect(within(screen.getByRole("menu", { name: "More actions" })).getAllByRole("menuitem").map((one) => one.textContent)).toEqual(["Add to album", "Add a tag"]);
  });

  it("closes the download menu on a press outside it", async () => {
    one({ id: "h", mime: "image/heic", name: "h.heic" });
    start("/photos/family/h");
    await screen.findByRole("img", { name: "h.heic" });
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    expect(screen.getByRole("menu")).toBeTruthy();
    fireEvent.pointerDown(screen.getByRole("img", { name: "h.heic" }));
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it.each([
    ["a JPEG", { id: "j", name: "j.jpg" }],
    ["a video", { id: "v", mime: "video/mp4", name: "v.mp4" }],
    ["a HEIC without a thumbnail", { id: "h", mime: "image/heic", thumb: false, name: "h.heic" }],
  ])("offers no JPEG copy for %s, only the original", async (_kind, asset) => {
    one(asset);
    start(`/photos/family/${asset.id}`);
    expect((await screen.findByRole("link", { name: "Download" })).getAttribute("href")).toBe(`/o/${asset.id}`);
    expect(screen.queryByRole("button", { name: "Download" })).toBeNull();
    expect(screen.queryByRole("link", { name: "JPEG copy" })).toBeNull();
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
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query.includes("reduced-motion"), addEventListener() {}, removeEventListener() {} }));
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
    expect(dialog().querySelector("[data-stage] img")).toBeNull();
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
    await ready("Next");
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
    await ready("Next");
    fireEvent.keyDown(dialog(), { key: "ArrowRight" });
    await screen.findByRole("img", { name: "c.jpg" });
    expect(path(router)).toBe("/photos/family/c");
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    await screen.findByRole("img", { name: "b.jpg" });
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    await screen.findByRole("img", { name: "a.jpg" });
    expect(router.history.length).toBe(length);
  });

  it("steps with a finger swiped sideways across the photo, and not with a short or mostly upright one", async () => {
    three();
    const router = start("/photos/family/b");
    await screen.findByRole("img", { name: "b.jpg" });
    await ready("Next");
    const stage = dialog().querySelector("[data-stage]")!.parentElement!;
    const swipe = (dx: number, dy: number) => {
      fireEvent.pointerDown(stage, { pointerType: "touch", clientX: 200, clientY: 300 });
      fireEvent.pointerUp(stage, { pointerType: "touch", clientX: 200 + dx, clientY: 300 + dy });
    };
    swipe(-30, 0);
    swipe(-80, 90);
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/b");
    swipe(-120, 10);
    await screen.findByRole("img", { name: "c.jpg" });
    swipe(120, -10);
    await screen.findByRole("img", { name: "b.jpg" });
    // A mouse dragged across does not step.
    fireEvent.pointerDown(stage, { pointerType: "mouse", clientX: 200, clientY: 300 });
    fireEvent.pointerUp(stage, { pointerType: "mouse", clientX: 50, clientY: 300 });
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/b");
  });

  it("reads a swipe as a step only when it is long enough and mostly sideways", () => {
    expect(swipeStep(-48, 0)).toBe(1);
    expect(swipeStep(48, 0)).toBe(-1);
    expect(swipeStep(-47, 0)).toBe(0);
    expect(swipeStep(-90, 61)).toBe(0);
    expect(swipeStep(-90, 59)).toBe(1);
  });

  it("names the day in short on a phone, with no time, beside where the photo is", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }));
    one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
    start("/photos/family/a");
    await screen.findByRole("img", { name: "beach.jpg" });
    expect(screen.getByText("2 Mar 2024").tagName).toBe("TIME");
    expect(screen.queryByText(/10:30/)).toBeNull();
    // Four actions in the bar, as the mockup's phone: Download is the first item of the menu of more.
    expect(screen.queryByRole("link", { name: "Download" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    const original = screen.getByRole("menuitem", { name: "Download the original" });
    expect(original.getAttribute("href")).toBe("/o/a");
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
    await ready("Next");
    expect(previous.disabled).toBe(true);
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
    const router = start("/no-date/family/a", undefined, false, true);
    await screen.findByRole("img", { name: "a.jpg" });
    const next = screen.getByRole("button", { name: "Next" }) as HTMLButtonElement;
    await waitFor(() => expect(next.disabled).toBe(false));
    fireEvent.click(next);
    expect(path(router)).toBe("/no-date/family/a");
    release();
    await screen.findByRole("img", { name: "b.jpg" });
    expect(path(router)).toBe("/no-date/family/b");
    expect(calls.filter((call) => call.includes("after=n1"))).toHaveLength(1);
  });

  it("steps the undated viewer through the pages as before, reading no month", async () => {
    pages = { "": { items: [bare({ id: "a", name: "a.jpg" }), bare({ id: "b", name: "b.jpg" })], more: false } };
    const router = start("/no-date/family/a", undefined, false, true);
    await screen.findByRole("img", { name: "a.jpg" });
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "b.jpg" });
    expect(path(router)).toBe("/no-date/family/b");
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    await screen.findByRole("img", { name: "a.jpg" });
    expect(calls.some((call) => call.includes("/months"))).toBe(false);
  });

  it("asks for the next page when within twelve items of the end", async () => {
    const many = Array.from({ length: 14 }, (_, i) => entry({ id: `i${i}` }));
    pages = { "": { items: many, more: true, next: "n1" }, n1: { items: [entry({ id: "z" })], more: false } };
    start("/no-date/family/i0", undefined, false, true);
    await waitFor(() => expect(dialog().querySelector("img")).not.toBeNull());
    await act(async () => {});
    expect(calls.some((call) => call.includes("after=n1"))).toBe(false);
    start("/no-date/family/i2", undefined, false, true);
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

  it("shows an item of the loaded pages at once, titled by its file, while its asset is still being read", async () => {
    one({ id: "a", name: "a.jpg" });
    loaded();
    held = ["a"];
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("a.jpg");
    expect(calls).toContain("/api/v1/assets/a");
  });

  it("is titled by the photo's own title once its asset is read", async () => {
    one({ id: "a", name: "a.jpg" });
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }, { title: "Low tide" }) } };
    start("/photos/family/a");
    await waitFor(() => expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Low tide"));
  });
});

describe("next and previous across months", () => {
  // March has two photos, February none, January two; newest first within each month.
  const year = () => {
    calendar = {
      months: [
        { month: "2024-03", count: 2 },
        { month: "2024-02", count: 0 },
        { month: "2024-01", count: 2 },
      ],
      items: {
        "2024-03": [entry({ id: "m1", name: "m1.jpg", captured: "2024-03-10T10:00:00" }), entry({ id: "m2", name: "m2.jpg", captured: "2024-03-01T10:00:00" })],
        "2024-02": [],
        "2024-01": [entry({ id: "j1", name: "j1.jpg", captured: "2024-01-20T10:00:00" }), entry({ id: "j2", name: "j2.jpg", captured: "2024-01-05T10:00:00" })],
      },
    };
  };
  const monthCalls = (month: string) => calls.filter((call) => call.includes(`/months/${month}`));
  // Holds every read of one month until released, counting the reads asked for.
  const hold = (month: string) => {
    let release = () => {};
    const gate = new Promise<void>((done) => (release = done));
    const first = globalThis.fetch;
    let asked = 0;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (path.includes(`/months/${month}`)) {
        asked += 1;
        await gate;
      }
      return first(path, init);
    });
    return { release, asked: () => asked };
  };

  it("shows the newest photo of the next older month that has any from the oldest of a month, reading that month first when it was not loaded", async () => {
    year();
    let release = () => {};
    const gate = new Promise<void>((done) => (release = done));
    const first = globalThis.fetch;
    client.setQueryData(["timeline", "family", "month", "2024-03"], calendar!.items["2024-03"]);
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (path.includes("/months/2024-01")) await gate;
      return first(path, init);
    });
    const router = start("/photos/family/m2");
    await screen.findByRole("img", { name: "m2.jpg" });
    const next = screen.getByRole("button", { name: "Next" }) as HTMLButtonElement;
    await waitFor(() => expect(next.disabled).toBe(false));
    fireEvent.click(next);
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/m2");
    release();
    await screen.findByRole("img", { name: "j1.jpg" });
    expect(path(router)).toBe("/photos/family/j1");
    expect(monthCalls("2024-02")).toHaveLength(0);
  });

  it("shows the last photo of the newer month from the newest photo of a month", async () => {
    year();
    const router = start("/photos/family/j1");
    await screen.findByRole("img", { name: "j1.jpg" });
    await ready("Previous");
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    await screen.findByRole("img", { name: "m2.jpg" });
    expect(path(router)).toBe("/photos/family/m2");
  });

  it("reads the adjacent month ahead when the photo is near the end of its own", async () => {
    year();
    start("/photos/family/m2");
    await screen.findByRole("img", { name: "m2.jpg" });
    await waitFor(() => expect(monthCalls("2024-01").length).toBeGreaterThan(0));
    expect(monthCalls("2024-02")).toHaveLength(0);
  });

  it("opens a link to a photo whose month is not loaded and steps from it in both directions", async () => {
    year();
    const router = start("/photos/family/j1");
    expect((await screen.findByRole("img", { name: "j1.jpg" })).getAttribute("src")).toBe("/t/j1/1440?v=v1");
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "j2.jpg" });
    expect(path(router)).toBe("/photos/family/j2");
    await ready("Previous");
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    await screen.findByRole("img", { name: "j1.jpg" });
    await ready("Previous");
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    await screen.findByRole("img", { name: "m2.jpg" });
    expect(path(router)).toBe("/photos/family/m2");
  });

  it("steps inside a month whose name the list of months does not have", async () => {
    year();
    calendar!.months = calendar!.months.filter((one) => one.month !== "2024-01");
    const router = start("/photos/family/j1");
    await screen.findByRole("img", { name: "j1.jpg" });
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "j2.jpg" });
    expect(path(router)).toBe("/photos/family/j2");
  });

  it("reads the month ahead only near the end it is near, not from the middle of a long month", async () => {
    year();
    const long = Array.from({ length: 30 }, (_, i) =>
      entry({ id: `f${i}`, name: `f${i}.jpg`, captured: `2024-02-${String(29 - (i % 28)).padStart(2, "0")}T10:00:00` }),
    );
    calendar!.months[1]!.count = long.length;
    calendar!.items["2024-02"] = long;
    start("/photos/family/f15");
    await screen.findByRole("img", { name: "f15.jpg" });
    await ready("Next");
    await act(async () => {});
    expect(monthCalls("2024-03")).toHaveLength(0);
    expect(monthCalls("2024-01")).toHaveLength(0);
    start("/photos/family/f25");
    await screen.findByRole("img", { name: "f25.jpg" });
    await waitFor(() => expect(monthCalls("2024-01").length).toBeGreaterThan(0));
    await act(async () => {});
    expect(monthCalls("2024-03")).toHaveLength(0);
  });

  it("reads a month that is not loaded once, however often next is pressed while it comes", async () => {
    year();
    const held = hold("2024-01");
    const router = start("/photos/family/m2");
    await screen.findByRole("img", { name: "m2.jpg" });
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/m2");
    held.release();
    await screen.findByRole("img", { name: "j1.jpg" });
    expect(path(router)).toBe("/photos/family/j1");
    expect(held.asked()).toBe(1);
  });

  it("stays where the person went when the month next was waiting for arrives later", async () => {
    year();
    const held = hold("2024-01");
    const router = start("/photos/family/m2");
    await screen.findByRole("img", { name: "m2.jpg" });
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    await screen.findByRole("img", { name: "m1.jpg" });
    held.release();
    await waitFor(() => expect(held.asked()).toBeGreaterThan(0));
    await act(async () => {});
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/m1");
  });

  it("says where the photo is among all, counted from the newest across the months", async () => {
    year();
    start("/photos/family/j1");
    await screen.findByRole("img", { name: "j1.jpg" });
    await waitFor(() => expect(screen.getByText("3 of 4")).toBeTruthy());
  });

  it("has a filmstrip that runs across the loaded months, opens the photo pressed in another month, and rings the one shown", async () => {
    year();
    client.setQueryData(["timeline", "family", "month", "2024-03"], calendar!.items["2024-03"]);
    client.setQueryData(["timeline", "family", "month", "2024-01"], calendar!.items["2024-01"]);
    const router = start("/photos/family/m2");
    await screen.findByRole("img", { name: "m2.jpg" });
    const strip = screen.getByRole("navigation", { name: "Photos in this view" });
    const films = () => within(strip).getAllByRole("button");
    await waitFor(() => expect(films().map((one) => one.getAttribute("aria-label"))).toEqual(["m1.jpg", "m2.jpg", "j1.jpg", "j2.jpg"]));
    expect(films().map((one) => one.getAttribute("aria-current"))).toEqual([null, "true", null, null]);
    expect(within(strip).getByRole("button", { name: "j1.jpg" }).querySelector("img")?.getAttribute("src")).toBe("/t/j1/256?v=v1");
    fireEvent.click(within(strip).getByRole("button", { name: "j1.jpg" }));
    await waitFor(() => expect(path(router)).toBe("/photos/family/j1"));
    await screen.findByRole("img", { name: "j1.jpg" });
    expect(films().map((one) => one.getAttribute("aria-current"))).toEqual([null, null, "true", null]);
    // The arrows step across the same boundary: back to the last of March.
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    await waitFor(() => expect(path(router)).toBe("/photos/family/m2"));
    expect(within(strip).getByRole("button", { name: "m2.jpg" }).getAttribute("aria-current")).toBe("true");
  });

  it("scrolls the filmstrip smoothly to another photo, and at once when months come in around the same one", async () => {
    year();
    client.setQueryData(["timeline", "family", "month", "2024-01"], calendar!.items["2024-01"]);
    hold("2024-03");
    const scrolls: (ScrollBehavior | undefined)[] = [];
    const own = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollTo");
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { configurable: true, value: (options: ScrollToOptions) => void scrolls.push(options.behavior) });
    try {
      const router = start("/photos/family/j1");
      await screen.findByRole("img", { name: "j1.jpg" });
      const strip = screen.getByRole("navigation", { name: "Photos in this view" });
      const films = () => within(strip).getAllByRole("button").map((one) => one.getAttribute("aria-label"));
      await waitFor(() => expect(films()).toEqual(["j1.jpg", "j2.jpg"]));
      // March arrives ahead of the photo shown: the strip moves under it without sliding.
      act(() => {
        client.setQueryData(["timeline", "family", "month", "2024-03"], calendar!.items["2024-03"]);
      });
      await waitFor(() => expect(films()).toEqual(["m1.jpg", "m2.jpg", "j1.jpg", "j2.jpg"]));
      expect(scrolls.length).toBeGreaterThan(1);
      expect(new Set(scrolls)).toEqual(new Set(["instant"]));
      fireEvent.keyDown(dialog(), { key: "ArrowRight" });
      await waitFor(() => expect(path(router)).toBe("/photos/family/j2"));
      expect(scrolls.at(-1)).toBe("smooth");
    } finally {
      if (own === undefined) delete (HTMLElement.prototype as { scrollTo?: unknown }).scrollTo;
      else Object.defineProperty(HTMLElement.prototype, "scrollTo", own);
    }
  });

  it("leaves a film blank when its thumbnail fails to load", async () => {
    year();
    client.setQueryData(["timeline", "family", "month", "2024-03"], calendar!.items["2024-03"]);
    start("/photos/family/m1");
    await screen.findByRole("img", { name: "m1.jpg" });
    const film = within(screen.getByRole("navigation", { name: "Photos in this view" })).getByRole("button", { name: "m2.jpg" });
    fireEvent.error(film.querySelector("img")!);
    expect(film.querySelector("img")).toBeNull();
  });

  it("does not open anything when the month next was waiting for arrives after the viewer closed", async () => {
    year();
    const held = hold("2024-01");
    const router = start("/photos/family/m2");
    await screen.findByRole("img", { name: "m2.jpg" });
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await gone();
    held.release();
    await act(async () => {});
    await act(async () => {});
    expect(path(router)).toBe("/photos/family");
  });

  it("reads the older month to move on to after trashing the last of a month when that month was not loaded", async () => {
    year();
    const held = hold("2024-01");
    const router = start("/photos/family/m2");
    await screen.findByRole("button", { name: "Move to trash" });
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Move to trash" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/m2");
    held.release();
    await waitFor(() => expect(path(router)).toBe("/photos/family/j1"));
  });

  it("moves on to the next photo in the older month after trashing the last of a month", async () => {
    year();
    const router = start("/photos/family/m2");
    await screen.findByRole("button", { name: "Move to trash" });
    await ready("Next");
    await waitFor(() => expect(monthCalls("2024-01").length).toBeGreaterThan(0));
    await act(async () => {});
    fireEvent.click(screen.getByRole("button", { name: "Move to trash" }));
    await waitFor(() => expect(path(router)).toBe("/photos/family/j1"));
  });
});

describe("what is not there, and what fails", () => {
  it("says there is nothing at the address, with a back button, on a 404", async () => {
    pages = { "": { items: [], more: false } };
    start("/photos/family/nope");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Back" })).toBeTruthy();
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
  describe("beside the sidebar", () => {
    const room = { matches: true, tell: () => {} };
    beforeEach(() => {
      room.matches = true;
      vi.stubGlobal("matchMedia", (query: string) => ({
        get matches() {
          return query === "(min-width: 600px)" || (query === "(min-width: 900px)" && room.matches);
        },
        media: query,
        addEventListener(_: string, listener: () => void) {
          if (query === "(min-width: 900px)") room.tell = listener;
        },
        removeEventListener() {},
      }));
      vi.spyOn(HTMLDialogElement.prototype, "showModal");
      vi.spyOn(HTMLDialogElement.prototype, "show");
    });

    it("is no modal dialog, so that the sidebar can be used, and Escape closes it wherever the focus is", async () => {
      one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
      const router = start("/photos/family/a");
      await screen.findByRole("img", { name: "beach.jpg" });
      expect(HTMLDialogElement.prototype.show).toHaveBeenCalled();
      expect(HTMLDialogElement.prototype.showModal).not.toHaveBeenCalled();
      expect(document.activeElement?.getAttribute("aria-label")).toBe("Back");
      fireEvent.keyDown(document.body, { key: "Escape" });
      await gone();
      expect(path(router)).toBe("/photos/family");
    });

    it("leaves Escape to a dialog and to a menu open over the photo", async () => {
      one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
      const router = start("/photos/family/a");
      await fromMenu("Add to album");
      const chooser = await screen.findByRole("dialog", { name: "Add to album", hidden: true });
      fireEvent.keyDown(chooser, { key: "Escape" });
      expect(path(router)).toBe("/photos/family/a");
      fireEvent(chooser, new Event("cancel", { cancelable: true }));
      fireEvent.click(screen.getByRole("button", { name: "More actions" }));
      fireEvent.keyDown(screen.getAllByRole("menuitem")[0]!, { key: "Escape" });
      expect(screen.queryByRole("menu")).toBeNull();
      expect(path(router)).toBe("/photos/family/a");
    });

    it.each([
      ["beside the sidebar", true],
      ["over the window", false],
    ])("leaves the field, not the photo, on Escape in a field (%s), and the next Escape closes it", async (_, beside) => {
      room.matches = beside;
      one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
      const router = start("/photos/family/a");
      fireEvent.click(await screen.findByRole("button", { name: "Info" }));
      fireEvent.click(await screen.findByRole("button", { name: "Add a title or caption" }));
      const field = screen.getByRole("textbox", { name: "Title" });
      field.focus();
      // Prevented: the browser sends a modal dialog no `cancel` for it.
      expect(fireEvent.keyDown(field, { key: "Escape" })).toBe(false);
      expect(document.activeElement).not.toBe(field);
      expect(path(router)).toBe("/photos/family/a");
      // The next one: the window listens for it beside the sidebar, and a modal dialog gets the browser's `cancel`.
      if (beside) fireEvent.keyDown(document.body, { key: "Escape" });
      else fireEvent(screen.getByRole("dialog", { name: "Photo", hidden: true }), new Event("cancel", { cancelable: true }));
      await gone();
      expect(path(router)).toBe("/photos/family");
    });

    it.each([
      ["no longer has", true],
      ["now has", false],
    ])("opens a dialog over the photo again, after the photo, when the window %s room for the sidebar", async (_, before) => {
      room.matches = before;
      one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
      start("/photos/family/a");
      await fromMenu("Add to album");
      const chooser = await screen.findByRole("dialog", { name: "Add to album", hidden: true });
      const viewer = screen.getByRole("dialog", { name: "Photo", hidden: true });
      const focused = document.activeElement;
      const shows = vi.mocked(HTMLDialogElement.prototype.show);
      const modals = vi.mocked(HTMLDialogElement.prototype.showModal);
      shows.mockClear();
      modals.mockClear();
      room.matches = !before;
      act(() => room.tell());
      expect(modals.mock.contexts).toEqual(before ? [viewer, chooser] : [chooser]);
      expect(shows.mock.contexts).toEqual(before ? [] : [viewer]);
      expect(document.activeElement).toBe(focused);
    });

    it("becomes modal when the window has no room for the sidebar, the focus staying where it was", async () => {
      one({ id: "a", name: "beach.jpg", captured: "2024-03-02T10:30:00" });
      start("/photos/family/a");
      const trash = await screen.findByRole("button", { name: "Move to trash" });
      trash.focus();
      room.matches = false;
      act(() => room.tell());
      expect(HTMLDialogElement.prototype.showModal).toHaveBeenCalledTimes(1);
      expect(document.activeElement).toBe(trash);
    });
  });

  describe("where the browser has view transitions", () => {
    const transition = vi.fn((update: () => Promise<void>) => {
      void update();
      return { ready: Promise.resolve(), finished: Promise.resolve() };
    });
    beforeEach(() => {
      transition.mockClear();
      Object.defineProperty(document, "startViewTransition", { configurable: true, value: transition });
    });
    afterEach(() => {
      delete (document as { startViewTransition?: unknown }).startViewTransition;
    });

    it("shrinks the photo on the way out", async () => {
      one({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" });
      start("/photos/family/a");
      await screen.findByRole("img", { name: "a.jpg" });
      fireEvent.click(screen.getByRole("button", { name: "Back" }));
      await gone();
      expect(transition).toHaveBeenCalledTimes(1);
    });

    it("waits for no tile when the photo just trashed was the last one there was", async () => {
      one({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" });
      start("/photos/family/a");
      await screen.findByRole("img", { name: "a.jpg" });
      fireEvent.click(await screen.findByRole("button", { name: "Move to trash" }));
      await gone();
      expect(transition).not.toHaveBeenCalled();
    });

    it("waits for no tile when the photo is not in the list it was opened in", async () => {
      pages = { "": { items: [bare({ id: "b" })], more: false } };
      assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }) } };
      start("/no-date/family/a", undefined, false, true);
      await screen.findByRole("img", { name: "a.jpg" });
      fireEvent.click(screen.getByRole("button", { name: "Back" }));
      await gone();
      expect(transition).not.toHaveBeenCalled();
    });
  });

  it("holds the place of a picture smaller than the thumbnail's size at its own size until it is read", async () => {
    one({ id: "a", name: "a.jpg", aspect: 1.5 });
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg", aspect: 1.5 }, { width: 900, height: 600 }) } };
    start("/photos/family/a");
    const img = await screen.findByRole("img", { name: "a.jpg" });
    await waitFor(() => expect(img.getAttribute("style")).toContain("900px"));
    fireEvent.load(img);
    expect(img.getAttribute("style") ?? "").not.toContain("900px");
  });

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
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "b.jpg" });
    expect(router.state.location.state.fromTimeline).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await gone();
    expect(path(router)).toBe("/photos/family");
  });
});

describe("the information card", () => {
  it("is open at first where there is room beside the photo, and a choice made is kept for the session", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(min-width: 1060px)", media: query, addEventListener() {}, removeEventListener() {} }));
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    expect(await screen.findByRole("complementary", { name: "Info" })).toBeTruthy();
    info();
    expect(screen.queryByRole("complementary", { name: "Info" })).toBeNull();
    expect(window.sessionStorage.getItem("fotela.viewer.info")).toBe("closed");
    cleanup();
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    expect(screen.queryByRole("complementary", { name: "Info" })).toBeNull();
  });
  it("is closed at first, opens with Info, shows only what is known, and stays open for the next asset", async () => {
    pages = { "": { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" })], more: false } };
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
    expect(screen.queryByRole("complementary")).toBeNull();
    const toggle = screen.getByRole("button", { name: "Info" });
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-pressed")).toBe("true");
    await waitFor(() => expect(terms()).toContain("Taken"));
    await waitFor(() => expect(terms()).toContain("Library"));
    expect(terms()).toEqual(["Taken", "File", "Other files", "Camera", "Type", "Size", "Place", "Tags", "Library", "Favourite"]);
    const shown = card();
    expect(within(shown).getByText("UTC+2")).toBeTruthy();
    expect(within(shown).getByText("Fuji X100")).toBeTruthy();
    expect(within(shown).getByText("JPEG").getAttribute("translate")).toBe("no");
    expect(within(shown).getByText("12 MP")).toBeTruthy();
    expect(within(shown).getByText("4,000 × 3,000")).toBeTruthy();
    expect(within(shown).getByText("a.mov")).toBeTruthy();
    expect(within(shown).getByText("beach").getAttribute("translate")).toBe("no");
    expect(within(shown).getByText("Family")).toBeTruthy();
    // Nothing of the exposure is known: no strip.
    expect(terms()).not.toContain("Exposure");
    await ready("Next");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await screen.findByRole("img", { name: "b.jpg" });
    expect(screen.getByRole("button", { name: "Info" }).getAttribute("aria-pressed")).toBe("true");
    expect(card()).toBeTruthy();
    // Remembered for the session: closed by hand for the following tests.
    fireEvent.click(within(card()).getByRole("button", { name: "Close info" }));
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(screen.getByRole("button", { name: "Info" }).getAttribute("aria-pressed")).toBe("false");
  });

  it("leaves out a line for what is absent", async () => {
    // A writer is shown the tags row to add to; a reader sees only what is there.
    level = "reader";
    pages = { "": { items: [bare({ id: "a", name: "a.jpg" })], more: false } };
    assets = { a: { body: { ...fullAsset({ id: "a", name: "a.jpg" }), captured: undefined } } };
    start("/no-date/family/a", undefined, false, true);
    await screen.findByRole("img", { name: "a.jpg" });
    info();
    await waitFor(() => expect(terms()).toContain("File"));
    for (const absent of ["Taken", "Place", "Description", "Title", "Favourite", "Other files", "Lens", "Exposure"]) expect(terms()).not.toContain(absent);
    expect(terms()).not.toContain("Camera");
    expect(terms()).not.toContain("Tags");
    // A reader sees no stars for a photo that is not rated, and no way to add a caption.
    expect(within(card()).queryByText("Rating")).toBeNull();
    expect(within(card()).queryByRole("button", { name: "Add a title or caption" })).toBeNull();
    info();
  });

  it("shows the exposure as the file gives it: ISO, the 35 mm focal length, a third of a stop, the aperture and the shutter", async () => {
    one({ id: "a", name: "a.jpg" });
    assets = {
      a: {
        body: fullAsset(
          { id: "a", name: "a.jpg" },
          { camera_make: "Apple", camera_model: "iPhone 15", focal_length_mm: 4.25, focal_length_35mm: 26, f_number: 1.78, exposure_time: "747943/1000000000", iso: 64, exposure_bias_ev: -0.33 },
        ),
      },
    };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    info();
    await waitFor(() => expect(terms()).toContain("Exposure"));
    const cells = Array.from(card().querySelectorAll("dd > ul > li")).map((li) => li.textContent);
    expect(cells).toEqual(["ISO 64", "26 mm", "−⅓ ev", "ƒ/1.78", "1/1337 s"]);
    // No lens named: the lens line is the focal length and the aperture.
    expect(within(card()).getByText("26 mm · ƒ/1.78")).toBeTruthy();
    info();
  });

  it("names the lens when the file does, and gives the physical focal length when there is no 35 mm one", async () => {
    one({ id: "a", name: "a.jpg" });
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }, { lens_model: "XF23mmF2 R WR", focal_length_mm: 23 }) } };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    info();
    const lens = await within(card()).findByText("XF23mmF2 R WR");
    expect(lens.getAttribute("translate")).toBe("no");
    expect(Array.from(card().querySelectorAll("dd > ul > li")).map((li) => li.textContent)).toEqual(["23 mm"]);
    info();
  });

  it("opens and closes with the I key, and not while a field has the focus", async () => {
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await waitFor(() => expect(calls.some((c) => c.endsWith("/libraries"))).toBe(true));
    fireEvent.keyDown(dialog(), { key: "i" });
    expect(card()).toBeTruthy();
    const field = await within(card()).findByLabelText("Add a tag");
    fireEvent.keyDown(field, { key: "i" });
    expect(screen.queryByRole("complementary")).not.toBeNull();
    fireEvent.keyDown(dialog(), { key: "I" });
    expect(screen.queryByRole("complementary")).toBeNull();
  });

  it("opens with its tag field in the focus when Add a tag is chosen from the menu", async () => {
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await fromMenu("Add a tag");
    await waitFor(() => expect(document.activeElement).toBe(within(card()).getByLabelText("Add a tag")));
    info();
  });

  it("shows where a photo was taken in words, and its position when asked", async () => {
    one({ id: "a", name: "a.jpg" });
    loaded();
    assets = {
      a: {
        body: fullAsset(
          { id: "a", name: "a.jpg" },
          {
            gps: { lat: 1.5, lon: 2.25 },
            place: { landmark: { name: "Königspark", en: "King's Park" }, town: { name: "Hafen", en: "Harbour" }, region: { name: "Upper Westland", en: "Upper Westland" }, country: { name: "Westland", en: "Westland" } },
          },
        ),
      },
    };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    info();
    await waitFor(() => expect(terms()).toContain("Place"));
    const name = within(card()).getByText("King's Park");
    expect(name.closest("[translate]")?.getAttribute("translate")).toBe("no");
    expect(within(card()).getByText("Harbour, Westland")).toBeTruthy();
    const more = name.closest("details");
    expect(more?.textContent).toContain("King's Park, Harbour, Upper Westland, Westland");
    expect(more?.textContent).toContain("1.5, 2.25");
    expect(more?.open).toBe(false);
    fireEvent.click(name);
    expect(more?.open).toBe(true);
  });

  it("shows the position in numbers when there are no names", async () => {
    one({ id: "a", name: "a.jpg" });
    loaded();
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }, { gps: { lat: 1.5, lon: 2.25 } }) } };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    info();
    await waitFor(() => expect(terms()).toContain("Place"));
    expect(within(card()).getByText("1.5, 2.25")).toBeTruthy();
    expect(within(card()).getByText("Position").closest("details")).toBeNull();
  });

  it("shows no place for a photo without a position, even if names came with it", async () => {
    one({ id: "a", name: "a.jpg" });
    loaded();
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }, { place: { town: { name: "Hafen", en: "Harbour" } } }) } };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    info();
    await waitFor(() => expect(terms()).toContain("Type"));
    expect(terms()).not.toContain("Place");
    expect(within(card()).queryByText("Harbour")).toBeNull();
  });
});

describe("the rating", () => {
  const rated = async (rating?: number) => {
    one({ id: "a", name: "a.jpg" });
    loaded();
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }, rating === undefined ? {} : { rating }) } };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await waitFor(() => expect(calls.some((c) => c.endsWith("/libraries"))).toBe(true));
    info();
    await waitFor(() => expect(terms()).toContain("File"));
  };
  const star = (name: string) => within(card()).getByRole("button", { name });
  const lit = () => within(card()).queryAllByRole("button", { pressed: true }).map((one) => one.getAttribute("aria-label"));

  it("is set by a writer with field.set, and the star is lit before the server has answered", async () => {
    await rated();
    expect(lit()).toEqual([]);
    // The asset read again after the change is not answered: what is lit is what was pressed.
    held = ["a"];
    let release = () => {};
    const gate = new Promise<void>((done) => (release = done));
    const first = globalThis.fetch;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (init?.method === "POST") await gate;
      return first(path, init);
    });
    fireEvent.click(star("3 stars"));
    await waitFor(() => expect(lit()).toEqual(["3 stars"]));
    expect(posts).toHaveLength(0);
    release();
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("field.set");
    expect(posts[0]!.body.args).toEqual({ asset: "a", name: "rating", value: 3 });
    info();
  });

  it("keeps the star pressed when a read of the asset that began before the press answers with the old rating", async () => {
    await rated();
    // A read of the asset on its way (as after the favourite), and the change itself, each held until released.
    let answerRead = () => {};
    let answerChange = () => {};
    const read = new Promise<void>((done) => (answerRead = done));
    const change = new Promise<void>((done) => (answerChange = done));
    const first = globalThis.fetch;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (init?.method === "POST") await change;
      else if (path.endsWith("/assets/a")) await read;
      return first(path, init);
    });
    act(() => {
      void client.invalidateQueries({ queryKey: ["asset", "a"] });
    });
    await waitFor(() => expect(client.getQueryState(["asset", "a"])?.fetchStatus).toBe("fetching"));
    fireEvent.click(star("3 stars"));
    await waitFor(() => expect(lit()).toEqual(["3 stars"]));
    // The old read answers, unrated: what was pressed stays.
    answerRead();
    for (let turn = 0; turn < 5; turn++) await act(async () => {});
    expect(lit()).toEqual(["3 stars"]);
    held = ["a"];
    answerChange();
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(lit()).toEqual(["3 stars"]);
    info();
  });

  it("is cleared with field.clear when the lit star is pressed again", async () => {
    await rated(4);
    await waitFor(() => expect(lit()).toEqual(["4 stars"]));
    held = ["a"];
    fireEvent.click(star("4 stars"));
    await waitFor(() => expect(lit()).toEqual([]));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("field.clear");
    expect(posts[0]!.body.args).toEqual({ asset: "a", name: "rating" });
    info();
  });

  it("goes back to what the server holds when setting it fails, and says why", async () => {
    await rated(2);
    opAnswer = { status: 403, body: { error: "not allowed" } };
    fireEvent.click(star("5 stars"));
    expect((await within(card()).findByRole("alert")).textContent).toContain("not allowed");
    await waitFor(() => expect(lit()).toEqual(["2 stars"]));
    info();
  });

  it("is one stop of Tab, whose arrows move between the stars and do not step to another photo", async () => {
    pages = { "": { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" })], more: false } };
    loaded();
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg" }, { rating: 2 }) } };
    const router = start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await ready("Next");
    info();
    await waitFor(() => expect(lit()).toEqual(["2 stars"]));
    const stars = ["1 star", "2 stars", "3 stars", "4 stars", "5 stars"].map(star);
    expect(stars.map((one) => one.tabIndex)).toEqual([-1, 0, -1, -1, -1]);
    stars[1]!.focus();
    fireEvent.keyDown(stars[1]!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(stars[2]);
    fireEvent.keyDown(stars[2]!, { key: "End" });
    expect(document.activeElement).toBe(stars[4]);
    fireEvent.keyDown(stars[4]!, { key: "ArrowLeft" });
    expect(document.activeElement).toBe(stars[3]);
    await act(async () => {});
    expect(path(router)).toBe("/photos/family/a");
    expect(posts).toHaveLength(0);
    info();
  });

  it("is shown to a reader as stars that cannot be pressed", async () => {
    level = "reader";
    await rated(4);
    await within(card()).findByText("Rated 4 of 5");
    expect(within(card()).queryAllByRole("button", { name: /star/ })).toHaveLength(0);
    info();
  });

  it("is not shown to a reader when the photo has none", async () => {
    level = "reader";
    await rated();
    await waitFor(() => expect(terms()).toContain("Library"));
    expect(within(card()).queryByText("Rating")).toBeNull();
    info();
  });
});

describe("the keys", () => {
  it("make a photo a favourite with F, for a writer", async () => {
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    await screen.findByRole("button", { name: "Favourite" });
    fireEvent.keyDown(dialog(), { key: "f" });
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("favorite.set");
    expect(posts[0]!.body.args).toEqual({ assets: ["a"], value: true });
  });

  it("do nothing with F for a reader", async () => {
    level = "reader";
    one({ id: "a", name: "a.jpg" });
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await waitFor(() => expect(calls.some((c) => c.endsWith("/libraries"))).toBe(true));
    fireEvent.keyDown(dialog(), { key: "f" });
    await act(async () => {});
    expect(posts).toHaveLength(0);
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
    await screen.findByRole("button", { name: "Info" });
    await waitFor(() => expect(calls.some((c) => c.endsWith("/libraries"))).toBe(true));
    expect(screen.queryByRole("button", { name: "Move to trash" })).toBeNull();
  });

  it("sends one asset.trash with a ULID and goes on to the next picture", async () => {
    three();
    const router = start("/photos/family/b");
    await screen.findByRole("button", { name: "Move to trash" });
    await ready("Next");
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
    await ready("Previous");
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
    await ready("Next");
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

describe("the viewer changes one photo", () => {
  const args = (index: number) => posts[index]!.body.args as Record<string, unknown>;
  const open = async (more: Record<string, unknown> = {}) => {
    one({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" });
    loaded();
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" }, more) } };
    start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await waitFor(() => expect(calls.some((c) => c.endsWith("/libraries"))).toBe(true));
  };
  const details = async () => {
    info();
    await waitFor(() => expect(terms()).toContain("File"));
  };
  const closeDetails = info;

  it("sends favorite.set with true from a writer's toggle and then shows it pressed once the asset is read again", async () => {
    await open();
    const toggle = await screen.findByRole("button", { name: "Favourite" });
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(toggle);
    assets = { a: { body: fullAsset({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" }, { favorite: true }) } };
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("favorite.set");
    expect(args(0)).toEqual({ assets: ["a"], value: true });
    const pressed = await screen.findByRole("button", { name: "Remove from favourites" });
    expect(pressed.getAttribute("aria-pressed")).toBe("true");
  });

  it("shows a reader no favourite, add to album, tag remove or edit", async () => {
    level = "reader";
    await open({ tags: ["beach"] });
    await details();
    await screen.findByText("beach");
    // The library's name is shown once /libraries has answered: the level is known.
    await screen.findByText("Family");
    expect(screen.queryByRole("button", { name: "Favourite" })).toBeNull();
    expect(screen.queryByRole("button", { name: "More actions" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Add to album" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove tag beach" })).toBeNull();
    expect(screen.queryAllByRole("button", { name: /^Edit/ })).toHaveLength(0);
    expect(screen.queryByRole("button", { name: "Add a title or caption" })).toBeNull();
    expect(screen.queryByLabelText("Add a tag")).toBeNull();
    closeDetails();
  });

  it("sends tag.remove with the tag that was removed", async () => {
    await open({ tags: ["beach"] });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Remove tag beach" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("tag.remove");
    expect(args(0)).toEqual({ tag: "beach", assets: ["a"] });
    closeDetails();
  });

  it("sends tag.add with the tag trimmed", async () => {
    await open();
    await details();
    fireEvent.change(await screen.findByLabelText("Add a tag"), { target: { value: "  holiday " } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("tag.add");
    expect(args(0)).toEqual({ tag: "holiday", assets: ["a"] });
    closeDetails();
  });

  it("sends one field.set for the title only when only the title changed", async () => {
    await open({ title: "Old", description: "Same" });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the title and caption" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "New" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("field.set");
    expect(args(0)).toEqual({ asset: "a", name: "title", value: "New" });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
    expect(posts).toHaveLength(1);
    closeDetails();
  });

  it("sends field.clear for an emptied description", async () => {
    await open({ description: "Words" });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the title and caption" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Description" }), { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("field.clear");
    expect(args(0)).toEqual({ asset: "a", name: "description" });
    closeDetails();
  });

  it("sends field.set for a new capture time with the asset's offset kept", async () => {
    await open({ captured_offset_min: 120 });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the date and time" }));
    expect(screen.getByText("UTC+2")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Taken"), { target: { value: "2024-03-03T08:15:00" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(args(0)).toEqual({ asset: "a", name: "captured", value: { local: "2024-03-03T08:15:00", offset_min: 120 } });
    closeDetails();
  });

  it("sends field.set for a new capture time with no offset when the asset has none", async () => {
    await open();
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the date and time" }));
    expect(screen.getByText("Time zone not known")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Taken"), { target: { value: "2024-03-03T08:15" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(args(0)).toEqual({ asset: "a", name: "captured", value: { local: "2024-03-03T08:15:00" } });
    closeDetails();
  });

  it("leaves the capture time unchanged when its field is emptied", async () => {
    await open({ title: "Old" });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the date and time" }));
    fireEvent.change(screen.getByLabelText("Taken"), { target: { value: "" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "New" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
    expect(posts.map((post) => args(posts.indexOf(post)).name)).toEqual(["title"]);
    closeDetails();
  });

  it("does not resend a field that was not touched even when it has spaces around it", async () => {
    await open({ title: " Old ", description: "Words" });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the title and caption" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Description" }), { target: { value: "Other words" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
    expect(posts).toHaveLength(1);
    expect(args(0)).toEqual({ asset: "a", name: "description", value: "Other words" });
    closeDetails();
  });

  it("keeps what saved before an error and sends only the rest, with the same op_id, when saved again", async () => {
    await open({ title: "Old", description: "Words" });
    opAnswers = [{ status: 200, body: { seq: 1, op_id: "x", duplicate: false } }, { status: 500, body: { error: "broke" } }];
    onPost = (body) => {
      if (body.args.name === "title") {
        assets = { a: { body: fullAsset({ id: "a", name: "a.jpg", captured: "2024-03-02T10:30:00" }, { title: "New", description: "Words" }) } };
      }
    };
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the title and caption" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "New" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Description" }), { target: { value: "Other words" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByRole("alert");
    expect(posts.map((post) => post.body.op)).toEqual(["field.set", "field.set"]);
    expect((screen.getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement).value).toBe("Other words");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
    expect(posts).toHaveLength(3);
    expect(args(2)).toEqual({ asset: "a", name: "description", value: "Other words" });
    expect(posts[2]!.body.op_id).toBe(posts[1]!.body.op_id);
    expect(posts[2]!.body.op_id).not.toBe(posts[0]!.body.op_id);
    closeDetails();
  });

  it("sends no tag longer than 256 bytes and says why", async () => {
    await open();
    await details();
    fireEvent.change(await screen.findByLabelText("Add a tag"), { target: { value: "é".repeat(129) } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByText("A tag can be at most 256 bytes.")).toBeTruthy();
    expect(posts).toHaveLength(0);
    closeDetails();
  });

  it("adds to the album the photo the dialog was opened on, and the arrows do not step while it is open", async () => {
    albumList = [{ album_id: "al", title: "Trip", count: 1 }];
    pages = { "": { items: [entry({ id: "a", name: "a.jpg" }), entry({ id: "b", name: "b.jpg" })], more: false } };
    loaded();
    const router = start("/photos/family/a");
    await screen.findByRole("img", { name: "a.jpg" });
    await ready("Next");
    await fromMenu("Add to album");
    const trip = await screen.findByRole("button", { name: /Trip/ });
    fireEvent.keyDown(trip, { key: "ArrowRight" });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(path(router)).toBe("/photos/family/a");
    fireEvent.click(trip);
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.op).toBe("album.add");
    expect(args(0)).toEqual({ album_id: "al", assets: ["a"] });
    expect(screen.queryByRole("button", { name: /Trip/ })).toBeNull();
  });

  it("closes only the album dialog on Escape, not the viewer", async () => {
    await open();
    await fromMenu("Add to album");
    const chooser = await screen.findByRole("dialog", { name: "Add to album" });
    fireEvent(chooser, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add to album" })).toBeNull());
    expect(document.querySelector('dialog[aria-label="Photo"]')).not.toBeNull();
    expect(posts).toHaveLength(0);
  });

  it("shows the error and keeps the form when a save fails", async () => {
    opAnswer = { status: 403, body: { error: "not allowed" } };
    await open({ title: "Old" });
    await details();
    fireEvent.click(await screen.findByRole("button", { name: "Edit the title and caption" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "New" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect((await screen.findByRole("alert")).textContent).toContain("not allowed");
    expect((screen.getByRole("textbox", { name: "Title" }) as HTMLInputElement).value).toBe("New");
    closeDetails();
  });
});
