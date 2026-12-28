import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { selection } from "../organise/selection";
import { createAppRouter } from "../router";

const entry = (id: string, captured?: string) => ({ id, mime: "image/jpeg", version: "v1", thumb: true, ...(captured === undefined ? {} : { captured }) });
const ULID = /^[0-9A-HJKMNP-TV-Z]{26}$/;

let client: QueryClient;
let router: ReturnType<typeof createAppRouter>;
let level = "owner";
let albumList: { album_id: string; title: string; count: number; cover?: ReturnType<typeof entry>; shared?: boolean; people?: { account_id: string; name: string }[]; changed?: { by: string; at: string } }[] = [];
let ops: { op: string; args: Record<string, string> }[] = [];
let reads: string[] = [];
let refuse = false;

function start(at: string) {
  router = createAppRouter(createMemoryHistory({ initialEntries: [at] }));
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  ops = [];
  reads = [];
  refuse = false;
  level = "owner";
  client = createQueryClient();
  albumList = [
    { album_id: "A1", title: "Holiday", count: 2, cover: entry("p1", "2024-05-02T10:00:00") },
    { album_id: "A2", title: "Empty one", count: 0 },
    { album_id: "A4", title: "No preview", count: 1, cover: { ...entry("p9"), thumb: false } },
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
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as { op: string; args: Record<string, string> };
        ops.push({ op: body.op, args: body.args });
        if (refuse) return json({ error: "refused" }, 500);
        if (body.op === "album.create") albumList.push({ album_id: body.args["album_id"]!, title: body.args["title"]!, count: 0 });
        if (body.op === "album.rename") albumList = albumList.map((one) => (one.album_id === body.args["album_id"] ? { ...one, title: body.args["title"]! } : one));
        if (body.op === "album.delete") albumList = albumList.filter((one) => one.album_id !== body.args["album_id"]);
        return json({ seq: 1, op_id: "x", duplicate: false });
      }
      reads.push(url.pathname + url.search);
      if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A", login: "anna", name: "Anna", role: "member" } });
      if (url.pathname.endsWith("/libraries")) {
        return json({ libraries: [{ library_id: "l", slug: "family", name: "Family", level, uploads: false, dated: 2, undated: 0, trashed: 0 }] });
      }
      if (url.pathname.endsWith("/albums")) return json({ albums: albumList });
      const waitingOf = /\/albums\/([^/]+)\/waiting$/.exec(url.pathname)?.[1];
      if (waitingOf !== undefined) return albumList.some((one) => one.album_id === waitingOf) ? json({ assets: [] }) : json({ error: "none" }, 404);
      if (url.pathname.endsWith("/assets")) {
        const id = url.searchParams.get("album");
        if (!albumList.some((one) => one.album_id === id)) return json({ error: "none" }, 404);
        return json({ items: id === "A1" ? [entry("p1", "2024-05-02T10:00:00"), entry("p2", "2024-05-01T10:00:00")] : [], more: false });
      }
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

/** Whether the not-found page was ever in the document while `run` went on. */
async function notFoundShownDuring(run: () => Promise<void>): Promise<boolean> {
  let seen = false;
  const look = () => {
    if (document.body.textContent?.includes("There is nothing at this address.")) seen = true;
  };
  const observer = new MutationObserver(look);
  observer.observe(document.body, { childList: true, subtree: true, characterData: true });
  try {
    await run();
  } finally {
    look();
    observer.disconnect();
  }
  return seen;
}

// The sidebar names the albums too: what is asked of the page is asked of its `main`.
const inPage = () => within(screen.getByRole("main"));
const card = (name: RegExp) => waitFor(() => inPage().getByRole("link", { name }));
const listed = (title: string) => waitFor(() => inPage().getByText(title));

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);

/** Opens the album's menu and chooses `name` in it: Rename and Delete are there. */
async function chooseFromMenu(name: string) {
  fireEvent.click(await screen.findByRole("button", { name: "Album actions" }));
  fireEvent.click(await screen.findByRole("menuitem", { name }));
}

describe("the albums screens", () => {
  it("lists the albums with their titles, counts and the thumbnail address of the cover", async () => {
    start("/albums/family");
    const link = await card(/Holiday/);
    expect(link.getAttribute("href")).toBe("/albums/family/A1");
    expect(within(link).getByText("2 items")).toBeTruthy();
    expect(link.querySelector("img")?.getAttribute("src")).toBe("/t/p1/256?v=v1");
    const other = inPage().getByRole("link", { name: /Empty one/ });
    expect(within(other).getByText("0 items")).toBeTruthy();
    expect(other.querySelector("img")).toBeNull();
    expect(inPage().getByRole("link", { name: /No preview/ }).querySelector("img")).toBeNull();
  });

  it("makes an album with a ULID id and then shows that album", async () => {
    start("/albums/family");
    fireEvent.click(await screen.findByRole("button", { name: "New album" }));
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.change(within(dialog).getByLabelText("Title"), { target: { value: "  Winter  " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/albums\/family\/[0-9A-Z]{26}$/));
    expect(ops).toHaveLength(1);
    expect(ops[0]!.op).toBe("album.create");
    expect(ops[0]!.args["album_id"]).toMatch(ULID);
    expect(ops[0]!.args["title"]).toBe("Winter");
    expect((await screen.findByRole("heading", { level: 1 })).textContent).toBe("Winter");
  });

  it("opens the dialog for a new album once when the history state asks for it, on arriving and when already there", async () => {
    const ask = () => act(() => router.navigate({ to: "/albums/$slug", params: { slug: "family" }, state: { newAlbum: true } }));
    start("/tags/family");
    await screen.findByRole("heading", { level: 1, name: "Tags" });
    for (const round of ["arriving", "there"]) {
      await ask();
      const dialog = await screen.findByRole("dialog", { hidden: true });
      expect(within(dialog).getByLabelText("Title"), round).toBeTruthy();
      await waitFor(() => expect(router.state.location.state.newAlbum).not.toBe(true));
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(screen.queryByRole("dialog", { hidden: true })).toBeNull());
    }
    await act(async () => router.history.back());
    await act(async () => router.history.forward());
    await card(/Holiday/);
    expect(router.state.location.pathname).toBe("/albums/family");
    expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
    expect(ops).toEqual([]);
  });

  it("opens no dialog for a reader whom the history state asks for a new album", async () => {
    level = "reader";
    start("/albums/family");
    await card(/Holiday/);
    await act(() => router.navigate({ to: "/albums/$slug", params: { slug: "family" }, state: { newAlbum: true } }));
    await waitFor(() => expect(router.state.location.state.newAlbum).toBe(false));
    expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
  });

  it("renames an album with the title as typed, trimmed", async () => {
    start("/albums/family/A1");
    await chooseFromMenu("Rename");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    const field = within(dialog).getByLabelText("Title") as HTMLInputElement;
    expect(field.value).toBe("Holiday");
    fireEvent.change(field, { target: { value: " Summer " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(ops).toEqual([{ op: "album.rename", args: { album_id: "A1", title: "Summer" } }]));
    await waitFor(() => expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Summer"));
  });

  it("asks before deleting and sends album.delete only after Delete is pressed, then shows the list", async () => {
    start("/albums/family/A1");
    await chooseFromMenu("Delete");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    expect(within(dialog).getByText("Delete the album Holiday? The photos stay in the library.")).toBeTruthy();
    expect(ops).toEqual([]);
    const shown = await notFoundShownDuring(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
      await waitFor(() => expect(ops).toEqual([{ op: "album.delete", args: { album_id: "A1" } }]));
      await waitFor(() => expect(router.state.location.pathname).toBe("/albums/family"));
      expect(await listed("Empty one")).toBeTruthy();
    });
    expect(screen.queryByText("Holiday")).toBeNull();
    expect(shown).toBe(false);
  });

  it("does not read the photos of an album again once it is deleted", async () => {
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    await chooseFromMenu("Delete");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    const before = reads.length;
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/albums/family"));
    await listed("Empty one");
    expect(reads.slice(before).filter((read) => read.includes("album=A1"))).toEqual([]);
  });

  it("does not read the files waiting for an album again once its deletion is asked for", async () => {
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    await waitFor(() => expect(reads).toContain("/api/v1/albums/A1/waiting"));
    await chooseFromMenu("Delete");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    const before = reads.length;
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/albums/family"));
    await listed("Empty one");
    expect(reads.slice(before).filter((read) => read.endsWith("/waiting"))).toEqual([]);
  });

  it("shows an album that a list of albums read before it was made does not have, once the list is read again", async () => {
    albumList.push({ album_id: "A3", title: "Made elsewhere", count: 0 });
    client.setQueryData(["albums", "family"], { albums: albumList.filter((one) => one.album_id !== "A3") });
    const shown = await notFoundShownDuring(async () => {
      start("/albums/family/A3");
      expect((await screen.findByRole("heading", { level: 1, name: "Made elsewhere" })).textContent).toBe("Made elsewhere");
    });
    expect(shown).toBe(false);
  });

  it("keeps the album and its photos when deleting it fails", async () => {
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    refuse = true;
    await chooseFromMenu("Delete");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(ops).toEqual([{ op: "album.delete", args: { album_id: "A1" } }]));
    expect(await within(dialog).findByRole("alert")).toBeTruthy();
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    expect(router.state.location.pathname).toBe("/albums/family/A1");
  });

  it("does not delete when the question is cancelled", async () => {
    start("/albums/family/A1");
    await chooseFromMenu("Delete");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(ops).toEqual([]);
  });

  it("gives the selection bar of an album Remove from album, over a scope with the album", async () => {
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    await waitFor(() => expect(selection.scope()?.album).toEqual({ id: "A1", title: "Holiday" }));
    expect(screen.getAllByRole("button", { name: /^Select / })).toHaveLength(2);
    expect(selection.scope()?.all).toEqual({ album: "A1" });
    fireEvent.click(screen.getAllByRole("button", { pressed: false })[0]!);
    expect(await screen.findByRole("button", { name: "Remove from album" })).toBeTruthy();
  });

  it("offers a download of the whole album, to a reader too, when the album has photos", async () => {
    level = "reader";
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    const link = screen.getByRole("link", { name: "Download album" });
    expect(link.getAttribute("href")).toBe("/api/v1/albums/A1/archive");
    expect(link.hasAttribute("download")).toBe(true);
  });

  it("offers no download of an album that has no photos", async () => {
    start("/albums/family/A2");
    await screen.findByRole("heading", { name: "Empty one" });
    expect(screen.queryByRole("link", { name: "Download album" })).toBeNull();
  });

  it("links the tiles of an album to its own addresses", async () => {
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    fireEvent.click(document.querySelector<HTMLElement>("[data-asset='p2']")!);
    await waitFor(() => expect(router.state.location.pathname).toBe("/albums/family/A1/p2"));
  });

  it("shows the not-found page for an album the library does not have", async () => {
    start("/albums/family/NOPE");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
  });

  it("gives a reader neither New album, Rename nor Delete", async () => {
    level = "reader";
    start("/albums/family");
    await card(/Holiday/);
    expect(screen.queryByRole("button", { name: "New album" })).toBeNull();
    cleanup();
    client = createQueryClient();
    start("/albums/family/A1");
    await waitFor(() => expect(tiles()).toEqual(["p1", "p2"]));
    expect(screen.queryByRole("button", { name: "Album actions" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "Rename" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "Delete" })).toBeNull();
    expect(screen.queryAllByRole("button", { name: /^Select / })).toEqual([]);
  });

  it("shows a writer Share, and a reader neither Share nor a way to change sharing", async () => {
    start("/albums/family/A1");
    expect(await screen.findByRole("button", { name: "Share" })).toBeTruthy();
    cleanup();
    level = "reader";
    client = createQueryClient();
    start("/albums/family/A1");
    await screen.findByRole("heading", { name: "Holiday" });
    expect(screen.queryByRole("button", { name: "Share" })).toBeNull();
  });

  it("says in the header whom an album is shared with, that sharing is off, and who changed it", async () => {
    albumList[0] = { ...albumList[0]!, shared: true, people: [{ account_id: "B", name: "Ben" }, { account_id: "C", name: "Cleo" }], changed: { by: "Anna", at: "2024-05-02T10:00:00Z" } };
    albumList[1] = { ...albumList[1]!, shared: false, people: [{ account_id: "B", name: "Ben" }] };
    start("/albums/family/A1");
    expect(await screen.findByText("Shared with Ben and Cleo")).toBeTruthy();
    expect(screen.getByText(/^Changed by Anna, /)).toBeTruthy();
    cleanup();
    client = createQueryClient();
    start("/albums/family/A2");
    expect(await screen.findByText("Sharing is off")).toBeTruthy();
    expect(screen.queryByText(/^Changed by/)).toBeNull();
  });

  it("marks a shared album on its card in the list", async () => {
    albumList[0] = { ...albumList[0]!, shared: true, people: [] };
    start("/albums/family");
    const link = await card(/Holiday/);
    expect(link.textContent).toContain("Shared");
    expect((await card(/Empty one/)).textContent).not.toContain("Shared");
  });
});
