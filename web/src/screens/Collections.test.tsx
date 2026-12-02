import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { selection } from "../organise/selection";
import { createAppRouter } from "../router";
import { Favourites } from "./Favourites";
import { Tag, tagSearch } from "./Tag";
import { Tags } from "./Tags";
import { Viewer } from "./Viewer";

const entry = (id: string, captured?: string) => ({ id, mime: "image/jpeg", version: "v1", thumb: true, ...(captured === undefined ? {} : { captured }) });
const TAG = "trips/2024";

let calls: string[] = [];
let client: QueryClient;
let tagItems: ReturnType<typeof entry>[] = [];
// The pages of the tag's photos by their cursor; "" is the first.
let tagPages: Record<string, { items: ReturnType<typeof entry>[]; more: boolean; next?: string }> = {};
let tagList: { name: string; count: number }[] = [];
let trashed: string[] = [];
let level = "owner";
let router: ReturnType<typeof makeRouter> | ReturnType<typeof createAppRouter>;

function makeRouter(at: string) {
  const root = createRootRoute({ component: Outlet });
  const favourites = createRoute({ getParentRoute: () => root, path: "/favorites/$slug", component: () => <Favourites slug="family" writer /> });
  const tags = createRoute({ getParentRoute: () => root, path: "/tags/$slug", component: () => <Tags slug="family" /> });
  const tag = createRoute({
    getParentRoute: () => root,
    path: "/tag/$slug",
    validateSearch: tagSearch,
    component: function Page() {
      const { name } = tag.useSearch();
      return <Tag slug="family" name={name} writer />;
    },
  });
  const photo = createRoute({
    getParentRoute: () => tag,
    path: "$assetId",
    component: function Page() {
      const { assetId } = photo.useParams();
      const { name } = photo.useSearch();
      const back = { to: "/tag/$slug", params: { slug: "family" }, search: { name } };
      return <Viewer slug="family" source={{ kind: "collection", filter: { tag: name }, back }} assetId={assetId} />;
    },
  });
  // The viewer of the tag without its grid under it, which would read ahead on its own.
  const alone = createRoute({
    getParentRoute: () => root,
    path: "/alone/$assetId",
    component: function Page() {
      const { assetId } = alone.useParams();
      const back = { to: "/tag/$slug", params: { slug: "family" }, search: { name: TAG } };
      return <Viewer slug="family" source={{ kind: "collection", filter: { tag: TAG }, back }} assetId={assetId} />;
    },
  });
  return createRouter({
    routeTree: root.addChildren([favourites, tags, tag.addChildren([photo]), alone]),
    history: createMemoryHistory({ initialEntries: [at] }),
    defaultPreload: false,
  });
}
function start(at: string) {
  router = makeRouter(at);
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  calls = [];
  trashed = [];
  level = "owner";
  client = createQueryClient();
  tagItems = [entry("t1", "2024-05-02T10:00:00"), entry("t2", "2024-05-01T10:00:00"), entry("t3")];
  tagPages = { "": { items: tagItems, more: false } };
  tagList = [{ name: TAG, count: 3 }, { name: "pets", count: 12 }];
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
      calls.push(path);
      const url = new URL(path, "http://x");
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as { op: string; args: { assets: string[] } };
        // The server's truth: a photo in the trash is in no collection.
        if (body.op === "asset.trash") trashed.push(...body.args.assets);
        if (body.op === "asset.restore") trashed = trashed.filter((id) => !body.args.assets.includes(id));
        return json({ seq: 1, op_id: "x", duplicate: false });
      }
      if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role: "member" } });
      if (url.pathname.endsWith("/libraries")) {
        return json({ libraries: [{ library_id: "l", slug: "family", name: "Family", level, uploads: false, dated: 2, undated: 1, trashed: 0 }] });
      }
      if (url.pathname.endsWith("/tags")) return json({ tags: tagList });
      if (url.pathname.endsWith("/assets")) {
        if (url.searchParams.get("favorite") === "1") return json({ items: [entry("f1", "2024-05-02T10:00:00")], more: false });
        if (url.searchParams.get("tag") === TAG) {
          const page = tagPages[url.searchParams.get("after") ?? ""];
          return page ? json({ ...page, items: page.items.filter((item) => !trashed.includes(item.id)) }) : json({ error: "none" }, 404);
        }
        if (tagList.some((tag) => tag.name === url.searchParams.get("tag"))) return json({ items: [entry("x1", "2024-05-02T10:00:00")], more: false });
        return json({ items: [], more: false });
      }
      const id = url.pathname.split("/").at(-1) ?? "";
      const known = tagItems.find((one) => one.id === id);
      return known ? json(known) : json({ error: "none" }, 404);
    }),
  );
});
afterEach(() => {
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tiles = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).map((el) => el.dataset["asset"]);

describe("the collection screens", () => {
  it("reads the favourites with favorite=1 and titles the page", async () => {
    start("/favorites/family");
    await waitFor(() => expect(tiles()).toEqual(["f1"]));
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Favourites");
    expect(calls.some((call) => call.includes("/assets?favorite=1"))).toBe(true);
  });

  it("lists the tags with their counts, each linking to its own address", async () => {
    start("/tags/family");
    const link = await screen.findByRole("link", { name: /pets/ });
    expect(link.getAttribute("href")).toBe("/tag/family?name=pets");
    expect(link.getAttribute("aria-label")).toBe("pets, 12");
  });

  it("carries a tag with a slash in it through the address and reads its photos", async () => {
    start("/tags/family");
    const link = await screen.findByRole("link", { name: new RegExp(TAG) });
    fireEvent.click(link);
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
    expect(router.state.location.search).toEqual({ name: TAG });
    expect(calls.some((call) => call.includes(`tag=${encodeURIComponent(TAG)}`))).toBe(true);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toContain(TAG);
  });

  it("steps the viewer opened from a tag through that tag's photos only, and Close returns to the tag", async () => {
    start(`/tag/family?name=${encodeURIComponent(TAG)}`);
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
    fireEvent.click(document.querySelector<HTMLElement>("[data-asset='t2']")!);
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t2"));
    expect(router.state.location.search).toEqual({ name: TAG });
    const next = await screen.findByRole("button", { name: "Next" });
    await waitFor(() => expect((next as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(next);
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t3"));
    await waitFor(() => expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family"));
    expect(router.state.location.search).toEqual({ name: TAG });
    // The tile of the photo last shown has the focus again.
    await waitFor(() => expect((document.activeElement as HTMLElement | null)?.dataset["asset"]).toBe("t3"));
  });

  it("keeps stepping from a photo that left the tag while shown", async () => {
    start(`/tag/family?name=${encodeURIComponent(TAG)}`);
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
    fireEvent.click(document.querySelector<HTMLElement>("[data-asset='t2']")!);
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t2"));
    await waitFor(() => expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(false));
    // Its tag removed (here: the server no longer lists it), the tag's photos are read again without it.
    trashed.push("t2");
    await act(() => client.invalidateQueries({ queryKey: ["collection", "family"] }));
    await waitFor(() => expect(tiles()).toEqual(["t1", "t3"]));
    expect((screen.getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t3"));
  });

  it("closes a viewer opened at its own address to the tag's grid, the tag kept", async () => {
    start(`/tag/family/t2?name=${encodeURIComponent(TAG)}`);
    fireEvent.click(await screen.findByRole("button", { name: "Close" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family"));
    expect(router.state.location.search).toEqual({ name: TAG });
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
  });

  it("reads the tag's next page when the viewer reaches the last photo loaded, and steps on into it", async () => {
    tagPages = {
      "": { items: [entry("t1", "2024-05-02T10:00:00"), entry("t2", "2024-05-01T10:00:00")], more: true, next: "p 2" },
      "p 2": { items: [entry("t3")], more: false },
    };
    start("/alone/t2");
    const next = await screen.findByRole("button", { name: "Next" });
    await waitFor(() => expect((next as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(next);
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t3"));
    expect(router.state.location.search).toEqual({ name: TAG });
    expect(calls.some((call) => call.includes(`tag=${encodeURIComponent(TAG)}`) && call.includes("after=p%202"))).toBe(true);
  });

  it("takes a photo moved to the trash from the viewer out of the tag's photos, and puts it back on undo", async () => {
    start(`/tag/family/t2?name=${encodeURIComponent(TAG)}`);
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
    const next = await screen.findByRole("button", { name: "Next" });
    await waitFor(() => expect((next as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(await screen.findByRole("button", { name: "Move to trash" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t3"));
    await waitFor(() => expect(tiles()).toEqual(["t1", "t3"]));
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t1"));
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family/t2"));
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
  });

  it("carries tags that look like numbers, words of JSON, or hold %, spaces and quotes through their link's address", async () => {
    const names = ["2024", "true", "-1", "100% off", "a b", 'say "hi"', "null"];
    tagList = names.map((name) => ({ name, count: 1 }));
    for (const name of names) {
      start("/tags/family");
      const link = await screen.findByRole("link", { name: `${name}, 1` });
      const href = link.getAttribute("href")!;
      cleanup();
      start(href);
      await waitFor(() => expect(tiles()).toEqual(["x1"]));
      expect(router.state.location.search).toEqual({ name });
      expect(screen.getByRole("heading", { level: 1 }).textContent).toContain(name);
      cleanup();
    }
  });

  it("reads a hand-typed tag that looks like a number as that tag", async () => {
    tagList = [{ name: "2024", count: 1 }];
    start("/tag/family?name=2024");
    await waitFor(() => expect(tiles()).toEqual(["x1"]));
    expect(screen.getByRole("heading", { level: 1 }).textContent).toContain("2024");
  });
});

describe("the collection addresses of the page", () => {
  const mount = (at: string) => {
    router = createAppRouter(createMemoryHistory({ initialEntries: [at] }));
    render(
      <QueryClientProvider client={client}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );
  };

  it("show the not-found page for a tag's address without a name", async () => {
    mount("/tag/family");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(calls.some((call) => call.includes("/assets?"))).toBe(false);
  });

  it("open a tag's photo at its address and close to the tag's grid with the name kept", async () => {
    mount(`/tag/family/t2?name=${encodeURIComponent(TAG)}`);
    fireEvent.click(await screen.findByRole("button", { name: "Close" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/tag/family"));
    expect(router.state.location.search).toEqual({ name: TAG });
    await waitFor(() => expect(tiles()).toEqual(["t1", "t2", "t3"]));
  });

  it("give a reader the favourites without checks, and a writer with them", async () => {
    level = "reader";
    mount("/favorites/family");
    await waitFor(() => expect(tiles()).toEqual(["f1"]));
    expect(screen.queryAllByRole("button", { pressed: false })).toHaveLength(0);
    cleanup();
    level = "owner";
    client = createQueryClient();
    mount("/favorites/family");
    await waitFor(() => expect(tiles()).toEqual(["f1"]));
    expect(screen.getAllByRole("button", { pressed: false }).length).toBeGreaterThan(0);
  });

  it("open a favourite at its address and close to the favourites' grid", async () => {
    mount("/favorites/family/f1");
    fireEvent.click(await screen.findByRole("button", { name: "Close" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/favorites/family"));
    await waitFor(() => expect(tiles()).toEqual(["f1"]));
  });
});
