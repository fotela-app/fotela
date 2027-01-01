import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { formatNumber } from "../i18n";
import { createAppRouter } from "../router";
import { setAlbumOrder, setFolded } from "./sections";

vi.mock("../screens/Timeline", () => ({ Timeline: () => <main>timeline</main> }));
vi.mock("../screens/Albums", async (original) => ({ ...(await original<object>()), Albums: () => <main>all the albums</main> }));
vi.mock("../screens/Album", () => ({ Album: () => <main>one album</main> }));

const lib = (level: string) => ({ library_id: "L1", slug: "family", name: "Family", level, uploads: true, dated: 12, undated: 5, trashed: 0 });
const album = (id: string, title: string, at?: string, cover?: boolean) => ({
  album_id: id,
  title,
  count: 1,
  shared: false,
  people: [],
  groups: [],
  ...(at === undefined ? {} : { changed: { by: "Anna", at } }),
  ...(cover ? { cover: { id: "h 1", mime: "image/jpeg", version: "v&1", thumb: true } } : {}),
});
const ALBUMS = [
  album("A1", "Winter", "2026-01-02T00:00:00Z"),
  album("A2", "Birthdays"),
  album("A3", "Summer", "2026-07-01T00:00:00Z", true),
  album("A4", "Ireland", "2025-05-05T00:00:00Z"),
];

type World = { level?: string; sharedNew?: boolean; similar?: unknown };

function open(path: string, { level = "owner", sharedNew, similar }: World = {}) {
  const calls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      calls.push(url);
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role: "member" } });
      if (url === "/api/v1/libraries") return json({ libraries: [lib(level)] });
      if (url === "/api/v1/libraries/family/albums") return json({ albums: ALBUMS });
      if (url === "/api/v1/libraries/family/similar/state" && similar !== undefined) return json(similar);
      if (url === "/api/v1/shared") return json({ albums: [], libraries: sharedNew === undefined ? [] : [{ slug: "aunt", name: "Aunt", level: "reader", new: sharedNew }] });
      return json({ error: "unknown" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { router, calls };
}

const sidebar = async () => (await screen.findAllByRole("navigation", { name: "Views" }))[0]!;
const heading = (nav: HTMLElement, name: string) => within(nav).getByRole("button", { name });
/** The names of the albums' rows, as they stand: the links between "All albums" and the next section. */
const rows = (nav: HTMLElement) =>
  Array.from(nav.querySelectorAll('a[href^="/albums/family/"]')).map((one) => one.getAttribute("aria-label"));
const openMenu = async () => {
  const button = within(await sidebar()).getByRole("button", { name: "Albums: more actions" });
  button.focus();
  fireEvent.click(button);
  return { button, menu: screen.getByRole("menu", { name: "Albums: more actions" }) };
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  act(() => {
    for (const id of ["collections", "albums", "sharing"]) setFolded(id, false);
    setAlbumOrder("changed");
  });
  window.localStorage.clear();
});

describe("folding the sidebar", () => {
  it("takes a folded section's rows from Tab and a screen reader, and gives them back", async () => {
    open("/photos/family");
    const nav = await sidebar();
    const button = await within(nav).findByRole("button", { name: "Collections" });
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(within(nav).queryByRole("link", { name: "Tags" })).toBeNull();
    const controlled = document.getElementById(button.getAttribute("aria-controls")!)!;
    expect((controlled.firstElementChild as HTMLElement).style.visibility).toBe("hidden");
    expect(within(nav).getByRole("link", { name: "Library" })).toBeTruthy();
    fireEvent.click(button);
    expect(within(nav).getByRole("link", { name: "Tags" })).toBeTruthy();
    // Nothing is said of visibility when open: a hidden sidebar hides the rows.
    expect((controlled.firstElementChild as HTMLElement).style.visibility).toBe("");
  });

  it("keeps what was folded for the next visit", async () => {
    open("/photos/family");
    const nav = await sidebar();
    fireEvent.click(await within(nav).findByRole("button", { name: "Albums" }));
    expect(window.localStorage.getItem("fotela.sidebar.folded")).toBe('["albums"]');
    vi.resetModules();
    const next = await import("./sections");
    expect(renderHook(() => next.useFolded("albums")).result.current).toBe(true);
    expect(renderHook(() => next.useFolded("collections")).result.current).toBe(false);
  });

  it("leaves a section folded though the current page's row is in it", async () => {
    act(() => setFolded("albums", true));
    open("/albums/family/A1");
    await screen.findByText("one album");
    const nav = await sidebar();
    expect(heading(nav, "Albums").getAttribute("aria-expanded")).toBe("false");
  });

  it("reads anything but a list of ids as nothing folded", async () => {
    window.localStorage.setItem("fotela.sidebar.folded", '{"albums":true}');
    vi.resetModules();
    const next = await import("./sections");
    expect(renderHook(() => next.useFolded("albums")).result.current).toBe(false);
  });

  it("is all open and still folds where storage is refused", async () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("refused");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("refused");
    });
    vi.resetModules();
    const next = await import("./sections");
    const hook = renderHook(() => [next.useFolded("albums"), next.useAlbumOrder()]);
    expect(hook.result.current).toEqual([false, "changed"]);
    act(() => next.setFolded("albums", true));
    expect(hook.result.current).toEqual([true, "changed"]);
    open("/photos/family");
    const button = await within(await sidebar()).findByRole("button", { name: "Collections" });
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("false");
  });

  it("moves the dot and what it says to the Sharing heading while Sharing is folded", async () => {
    open("/photos/family", { sharedNew: true });
    const nav = await sidebar();
    await within(nav).findByRole("link", { name: "Shared with me", description: "Something new" });
    expect(within(nav).queryByRole("button", { name: "Sharing", description: "Something new" })).toBeNull();
    fireEvent.click(heading(nav, "Sharing"));
    expect(within(nav).getByRole("button", { name: "Sharing", description: "Something new" })).toBeTruthy();
    expect(within(nav).queryByRole("link", { name: "Shared with me" })).toBeNull();
  });
});

describe("the albums in the sidebar", () => {
  it("lists them last changed first, those never changed last, and by name when asked, which is kept", async () => {
    open("/photos/family");
    const nav = await sidebar();
    await waitFor(() => expect(rows(nav)).toEqual(["Summer", "Winter", "Ireland", "Birthdays"]));
    const { button, menu } = await openMenu();
    expect(within(menu).getByRole("menuitemradio", { name: "Recently changed" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "By name" }));
    expect(rows(nav)).toEqual(["Birthdays", "Ireland", "Summer", "Winter"]);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(button);
    expect(window.localStorage.getItem("fotela.albums.order")).toBe("name");
  });

  it("shows each album's cover, encoded, and its title untranslated", async () => {
    open("/photos/family");
    const row = await within(await sidebar()).findByRole("link", { name: "Summer" });
    expect(row.querySelector("img")!.getAttribute("src")).toBe("/t/h%201/256?v=v%261");
    expect(row.querySelector("img")!.getAttribute("loading")).toBe("lazy");
    expect(row.getAttribute("translate")).toBe("no");
    expect(within(await sidebar()).getByRole("link", { name: "Winter" }).querySelector("svg")).toBeTruthy();
  });

  it("marks an album's row as current on its page, and All albums only on its own", async () => {
    const { router } = open("/albums/family/A1");
    const nav = await sidebar();
    expect((await within(nav).findByRole("link", { name: "Winter" })).getAttribute("aria-current")).toBe("page");
    expect(within(nav).getByRole("link", { name: "All albums" }).getAttribute("aria-current")).toBeNull();
    await act(() => router.navigate({ to: "/albums/$slug", params: { slug: "family" } }));
    await waitFor(() => expect(within(nav).getByRole("link", { name: "All albums" }).getAttribute("aria-current")).toBe("page"));
    expect(within(nav).getByRole("link", { name: "Winter" }).getAttribute("aria-current")).toBeNull();
  });

  it("offers a writer a new album, asking the albums' page for its dialog", async () => {
    const { router } = open("/photos/family", { level: "writer" });
    await within(await sidebar()).findByRole("button", { name: "Albums: more actions" });
    const { menu } = await openMenu();
    const item = within(menu).getByRole("menuitem", { name: "New album…" });
    expect(item.getAttribute("href")).toBe("/albums/family");
    fireEvent.click(item);
    await screen.findByText("all the albums");
    expect(router.state.location.state.newAlbum).toBe(true);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("offers a reader the order only, with no New album", async () => {
    open("/photos/family", { level: "reader" });
    await within(await sidebar()).findByRole("button", { name: "Albums: more actions" });
    const { menu } = await openMenu();
    expect(within(menu).queryByRole("menuitem", { name: "New album…" })).toBeNull();
    expect(within(menu).getAllByRole("menuitemradio")).toHaveLength(2);
    expect(document.activeElement).toBe(within(menu).getByRole("menuitemradio", { name: "Recently changed" }));
  });

  it("moves through the menu by the keys, and gives the focus back to its button on Escape and Tab", async () => {
    open("/photos/family");
    await within(await sidebar()).findByRole("button", { name: "Albums: more actions" });
    const first = await openMenu();
    const named = (name: string) => screen.getByRole(name === "New album…" ? "menuitem" : "menuitemradio", { name });
    expect(document.activeElement).toBe(named("New album…"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(named("Recently changed"));
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    expect(document.activeElement).toBe(named("By name"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(named("New album…"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    fireEvent.keyDown(document.activeElement!, { key: "Home" });
    expect(document.activeElement).toBe(named("New album…"));
    // Escape is the menu's: what listens at the window (the sidebar, open over the page) finds it taken.
    expect(fireEvent.keyDown(document.activeElement!, { key: "Escape" })).toBe(false);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(first.button);
    const second = await openMenu();
    fireEvent.keyDown(document.activeElement!, { key: "Tab" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(second.button);
  });
});

describe("Duplicates in the sidebar", () => {
  const found = (copies: number, state = "done") => ({ state, kept: 0, found: { copies, shots: 0, raw_pairs: 0, bytes: 0 } });
  const STATE = "/api/v1/libraries/family/similar/state";
  /** Long enough for an answer to reach the screen, or for a request that should not be made to be made. */
  const beat = () => act(() => new Promise<void>((done) => setTimeout(done, 20)));
  const moreRows = async () => within((await screen.findByRole("heading", { name: "More" })).closest("main")!);

  it("a writer has Duplicates with the number that waits", async () => {
    open("/photos/family", { level: "writer", similar: found(3) });
    const link = await within(await sidebar()).findByRole("link", { name: "Duplicates" });
    expect(link.getAttribute("href")).toBe("/duplicates/family");
    await waitFor(() => expect(link.textContent).toContain(formatNumber(3)));
  });

  it("a reader has no Duplicates and nothing is asked for them", async () => {
    const { calls } = open("/photos/family", { level: "reader", similar: found(3) });
    const nav = await sidebar();
    await within(nav).findByRole("link", { name: "No date" });
    await waitFor(() => expect(calls).toContain("/api/v1/libraries/family/albums"));
    await beat();
    expect(within(nav).queryByRole("link", { name: "Duplicates" })).toBeNull();
    expect(calls.filter((url) => url.includes("/similar"))).toEqual([]);
  });

  it("without a number the row is there alone", async () => {
    // Off, even with groups counted; none waiting; an error.
    for (const similar of [found(3, "off"), found(0), undefined]) {
      const { calls } = open("/photos/family", { level: "writer", similar });
      const link = await within(await sidebar()).findByRole("link", { name: "Duplicates" });
      await waitFor(() => expect(calls).toContain(STATE));
      await beat();
      expect(link.textContent).toBe("Duplicates");
      cleanup();
    }
  });

  it("the row is the current one on the kept groups too", async () => {
    open("/duplicates/family/kept", { level: "writer", similar: found(3) });
    const link = await within(await sidebar()).findByRole("link", { name: "Duplicates" });
    expect(link.getAttribute("aria-current")).toBe("page");
  });

  it("More shows the same row, with the number, for a writer and not for a reader", async () => {
    open("/more", { level: "writer", similar: found(3) });
    const link = await (await moreRows()).findByRole("link", { name: /Duplicates/ });
    expect(link.getAttribute("href")).toBe("/duplicates/family");
    await waitFor(() => expect(link.textContent).toContain(formatNumber(3)));
    const hrefs = (await moreRows()).getAllByRole("link").map((one) => one.getAttribute("href"));
    const at = hrefs.indexOf("/duplicates/family");
    expect(hrefs.slice(at - 1, at + 2)).toEqual(["/no-date/family", "/duplicates/family", "/trash/family"]);
    cleanup();
    const { calls } = open("/more", { level: "reader", similar: found(3) });
    const reader = await moreRows();
    await reader.findByRole("link", { name: /No date/ });
    await waitFor(() => expect(calls).toContain("/api/v1/shared"));
    await beat();
    expect(reader.queryByRole("link", { name: /Duplicates/ })).toBeNull();
    expect(calls.filter((url) => url.includes("/similar"))).toEqual([]);
  });

  it("More shows the row alone where there is no number", async () => {
    for (const similar of [found(3, "off"), found(0), undefined]) {
      const { calls } = open("/more", { level: "writer", similar });
      const link = await (await moreRows()).findByRole("link", { name: /Duplicates/ });
      await waitFor(() => expect(calls).toContain(STATE));
      await beat();
      expect(link.textContent).toBe("Duplicates");
      cleanup();
    }
  });
});
