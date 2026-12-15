import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { selection } from "../organise/selection";
import { createAppRouter } from "../router";

const entry = (id: string, captured?: string) => ({ id, mime: "image/jpeg", version: "v1", thumb: true, ...(captured === undefined ? {} : { captured }) });

let client: QueryClient;
let router: ReturnType<typeof createAppRouter>;
let libraryList: unknown[] = [];
let sharedList: { album_id: string; title: string; count: number; cover?: ReturnType<typeof entry> }[] = [];
let reads: string[] = [];
let sharedLibraries: { slug: string; name: string; level: string }[] = [];
let newIds: Set<string> = new Set();
let account = true;
let seenPosts = 0;

function start(at: string) {
  router = createAppRouter(createMemoryHistory({ initialEntries: [at] }));
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  reads = [];
  sharedLibraries = [];
  newIds = new Set();
  account = true;
  seenPosts = 0;
  libraryList = [];
  client = createQueryClient();
  sharedList = [
    { album_id: "A", title: "Holiday", count: 2, cover: entry("p1", "2024-05-02T10:00:00") },
    { album_id: "B", title: "Empty one", count: 0 },
  ];
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private callback: ResizeObserverCallback;
      constructor(callback: ResizeObserverCallback) {
        this.callback = callback;
      }
      observe(element: Element) {
        this.callback([{ target: element, contentRect: { width: 1000 } } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
      unobserve() {}
      disconnect() {}
    },
  );
  Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const url = new URL(path, "http://x");
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      reads.push(url.pathname + url.search);
      if (url.pathname === "/api/v1/shared/seen" && init?.method === "POST") {
        seenPosts += 1;
        newIds = new Set();
        return json({});
      }
      if (url.pathname === "/api/v1/session" && !account) return json({ setup: false, no_login: true });
      if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A", login: "anna", name: "Anna", role: "member" } });
      if (url.pathname === "/api/v1/libraries") return json({ libraries: libraryList });
      if (url.pathname.startsWith("/api/v1/libraries/")) return json({ error: "none" }, 404);
      if (url.pathname === "/api/v1/shared") return json({ albums: sharedList.map((album) => ({ ...album, new: newIds.has(album.album_id) })), libraries: sharedLibraries.map((library) => ({ ...library, new: newIds.has(library.slug) })) });
      const one = sharedList.find((album) => url.pathname === `/api/v1/albums/${album.album_id}`);
      if (one) return json({ ...one, shared: false, people: [] });
      if (url.pathname === "/api/v1/albums/A/assets") return json({ items: [entry("p1", "2024-05-02T10:00:00"), entry("p2", "2024-05-01T10:00:00")], more: false });
      const asset = /^\/api\/v1\/assets\/(p\d)$/.exec(url.pathname);
      if (asset) return json({ ...entry(asset[1]!, "2024-05-02T10:00:00"), favorite: false, tags: [], albums: ["A"], files: [] });
      return json({ error: "none" }, 404);
    }),
  );
});
afterEach(() => {
  cleanup();
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);

describe("the shared screens", () => {
  it("lists the albums shown to the account with cover, title and count", async () => {
    start("/shared");
    const link = await screen.findByRole("link", { name: /Holiday/ });
    expect(link.getAttribute("href")).toBe("/shared/A");
    expect(within(link).getByText("2 items")).toBeTruthy();
    expect(link.querySelector("img")?.getAttribute("src")).toBe("/t/p1/256?v=v1");
    expect(screen.getByRole("heading", { name: "Shared with me" })).toBeTruthy();
    expect(within(screen.getByRole("link", { name: /Empty one/ })).getByText("0 items")).toBeTruthy();
  });

  it("lists shared libraries and albums and marks what is new", async () => {
    sharedLibraries = [
      { slug: "anna", name: "Anna's photos", level: "writer" },
      { slug: "ben", name: "Ben's photos", level: "reader" },
    ];
    newIds = new Set(["ben", "A"]);
    start("/shared");
    const ben = (await screen.findByText("Ben's photos")).closest("li")!;
    expect(within(ben).getByText("Can view")).toBeTruthy();
    expect(within(ben).getByText("New")).toBeTruthy();
    expect(within(ben).getByRole("link", { name: "Open" }).getAttribute("href")).toBe("/photos/ben");
    const anna = screen.getByText("Anna's photos").closest("li")!;
    expect(within(anna).getByText("Can add and organise")).toBeTruthy();
    expect(within(anna).queryByText("New")).toBeNull();
    expect(within(screen.getByRole("link", { name: /Holiday/ })).getByText("New")).toBeTruthy();
    expect(within(screen.getByRole("link", { name: /Empty one/ })).queryByText("New")).toBeNull();
    expect(screen.getByRole("button", { name: "Leave Holiday" })).toBeTruthy();
  });

  it("leaves out a library the account owns", async () => {
    sharedLibraries = [
      { slug: "mine", name: "My own photos", level: "owner" },
      { slug: "ben", name: "Ben's photos", level: "reader" },
    ];
    start("/shared");
    await screen.findByText("Ben's photos");
    expect(screen.queryByText("My own photos")).toBeNull();
    expect(screen.getByRole("button", { name: "Leave Ben's photos" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Leave My own photos" })).toBeNull();
  });

  it("says nothing is shared when the only library listed is the account's own", async () => {
    sharedList = [];
    sharedLibraries = [{ slug: "mine", name: "My own photos", level: "owner" }];
    start("/shared");
    expect(await screen.findByText("Nothing is shared with you.")).toBeTruthy();
    expect(screen.queryByText("My own photos")).toBeNull();
  });

  it("says it has looked once, and keeps the marks while the screen is open", async () => {
    newIds = new Set(["A"]);
    start("/shared");
    await waitFor(() => expect(seenPosts).toBe(1));
    await waitFor(() => expect(reads.filter((url) => url === "/api/v1/shared").length).toBeGreaterThan(1));
    await waitFor(() => expect(within(screen.getByRole("link", { name: /Holiday/ })).getByText("New")).toBeTruthy());
    expect(seenPosts).toBe(1);
    cleanup();
    start("/shared");
    await screen.findByRole("link", { name: /Holiday/ });
    expect(within(screen.getByRole("link", { name: /Holiday/ })).queryByText("New")).toBeNull();
    expect(seenPosts).toBe(1);
  });

  it("does not say it has looked when nothing was new or there is no account", async () => {
    start("/shared");
    await screen.findByRole("link", { name: /Holiday/ });
    cleanup();
    newIds = new Set(["A"]);
    account = false;
    client = createQueryClient();
    start("/shared");
    await screen.findByRole("link", { name: /Holiday/ });
    expect(within(screen.getByRole("link", { name: /Holiday/ })).getByText("New")).toBeTruthy();
    expect(seenPosts).toBe(0);
  });

  it("says nothing is shared when the list is empty", async () => {
    sharedList = [];
    start("/shared");
    expect(await screen.findByText("Nothing is shared with you.")).toBeTruthy();
  });

  it("opens an album and a photo without a check and without asking about the library", async () => {
    start("/shared/A");
    await screen.findByRole("heading", { name: "Holiday" });
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    expect(screen.queryByRole("button", { name: /select/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Rename|Delete/ })).toBeNull();
    expect(screen.getAllByRole("link", { name: /Shared with me/ }).every((one) => one.getAttribute("href") === "/shared")).toBe(true);
    const tile = document.querySelector<HTMLElement>('[data-asset="p1"]')!;
    expect(tile.getAttribute("href")).toBe("/shared/A/p1");
    fireEvent.click(tile);
    await waitFor(() => expect(router.state.location.pathname).toBe("/shared/A/p1"));
    const viewer = await screen.findByRole("dialog", { hidden: true });
    expect(within(viewer).getByRole("link", { name: "Download", hidden: true }).getAttribute("href")).toBe("/o/p1");
    expect(within(viewer).queryByRole("button", { name: /trash|favourite|album/i, hidden: true })).toBeNull();
    fireEvent.click(within(viewer).getByRole("button", { name: "Next", hidden: true }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/shared/A/p2"));
    expect(reads.filter((url) => url.includes("/api/v1/libraries/"))).toEqual([]);
    expect(reads.filter((url) => url === "/api/v1/libraries")).toEqual(["/api/v1/libraries"].slice(0, reads.filter((url) => url === "/api/v1/libraries").length));
  });

  it("offers a download of a shared album that has photos, and none of an empty one", async () => {
    start("/shared/A");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    const link = screen.getByRole("link", { name: "Download album" });
    expect(link.getAttribute("href")).toBe("/api/v1/albums/A/archive");
    expect(link.hasAttribute("download")).toBe(true);
    cleanup();
    client = createQueryClient();
    start("/shared/B");
    await screen.findByRole("heading", { name: "Empty one" });
    expect(screen.queryByRole("link", { name: "Download album" })).toBeNull();
  });

  it("shows not found for an album the account may not see", async () => {
    start("/shared/Z");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
  });

  it("sends an account with no library but a shared album from the start to the shared list", async () => {
    start("/");
    await waitFor(() => expect(router.state.location.pathname).toBe("/shared"));
    await screen.findByRole("link", { name: /Holiday/ });
  });

  it("offers the entry in the navigation only when something is shared", async () => {
    sharedList = [];
    start("/more");
    await screen.findByRole("heading", { name: "More" });
    await waitFor(() => expect(reads).toContain("/api/v1/shared"));
    expect(screen.queryAllByRole("link", { name: "Shared with me" })).toEqual([]);
    cleanup();
    client = createQueryClient();
    sharedList = [{ album_id: "A", title: "Holiday", count: 2 }];
    start("/more");
    // More's entry, and the sidebar's, by the same name.
    expect((await screen.findAllByRole("link", { name: "Shared with me" })).length).toBeGreaterThan(0);
  });

  it("shows the no-library page when there is neither a library nor a shared album", async () => {
    sharedList = [];
    start("/");
    expect(await screen.findByText("There is no library yet.")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/");
  });
});
