import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { mismatch, searchPage, searchState } from "../api/shapes";
import { SearchBox } from "./SearchBox";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const photo = (id: string, captured?: string) => ({ id, mime: "image/jpeg", version: "v1", thumb: true, ...(captured === undefined ? {} : { captured }) });
const ready = { ready: true, model: "eg2", speed: "low", progress: { done: 10, total: 12, passed_over: 0, running: true } };

type Answer = { status?: number; body: unknown };

/** The search box of `family` on a server whose answers `answer` gives by path and query; the paths asked, in order. */
function open(answer: (url: URL) => Answer | undefined) {
  const asked: URL[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      const url = new URL(path, "http://x");
      asked.push(url);
      const fallback: Record<string, unknown> = {
        "/api/v1/libraries": { libraries: [{ library_id: "Lfamily", slug: "family", name: "Family", level: "owner", uploads: true, dated: 12, undated: 0, trashed: 0 }] },
        "/api/v1/libraries/family/search/state": ready,
        "/api/v1/libraries/family/faces": { enabled: false, model: "sface", models: [], progress: { done: 0, total: 0, running: false }, counts: { people: 0, suggestions: 0, groups: 0, few: 0, skipped: 0, unmatched: 0 } },
      };
      const given = answer(url) ?? (url.pathname in fallback ? { body: fallback[url.pathname] } : { status: 404, body: { error: "none" } });
      return new Response(JSON.stringify(given.body), { status: given.status ?? 200 });
    }),
  );
  const root = createRootRoute({ component: Outlet });
  const photos = createRoute({ getParentRoute: () => root, path: "/photos/$slug", component: () => <SearchBox slug="family" /> });
  const viewer = createRoute({ getParentRoute: () => root, path: "/photos/$slug/$assetId", component: () => <p>the viewer</p> });
  const undated = createRoute({ getParentRoute: () => root, path: "/no-date/$slug/$assetId", component: () => <p>the undated viewer</p> });
  const router = createRouter({
    routeTree: root.addChildren([photos, viewer, undated]),
    history: createMemoryHistory({ initialEntries: ["/photos/family"] }),
    defaultPreload: false,
  });
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  const searches = () => asked.filter((url) => url.pathname === "/api/v1/libraries/family/search");
  return { asked, searches, router };
}

const field = () => screen.findByRole("searchbox", { name: "Search photos in Family" });
async function search(words: string) {
  const input = await field();
  fireEvent.change(input, { target: { value: words } });
  fireEvent.submit(input.closest("form")!);
}

describe("the search box", () => {
  it("is held to the shapes the server answers", () => {
    expect(mismatch(searchState, ready)).toBeNull();
    expect(mismatch(searchPage, { items: [photo("a", "2024-05-01T10:00:00")], more: true, next: "3f800000.a", searched: 12, waiting: 2 })).toBeNull();
    expect(mismatch(searchPage, { items: [], more: false, searched: 12, waiting: 0, likely: 0 })).toBeNull();
  });

  it("finds photos by their description, nearest first, each opening in the viewer, and says how many are not searched", async () => {
    const { searches, router } = open((url) =>
      url.pathname.endsWith("/search") ? { body: { items: [photo("p1", "2024-05-01T10:00:00"), { ...photo("p2"), thumb: false }], more: false, searched: 10, waiting: 2 } } : undefined,
    );
    await search("海边日落");
    expect(await screen.findByText("2 photos")).toBeTruthy();
    expect(screen.getByText("2 photos are not searched: search has not looked at them yet, or could not read them.")).toBeTruthy();
    const [asked] = searches();
    expect(asked?.searchParams.get("q")).toBe("海边日落");
    expect(asked?.searchParams.get("size")).toBe("60");
    const links = within(screen.getByRole("list")).getAllByRole("link");
    expect(links.map((link) => link.getAttribute("href"))).toEqual(["/photos/family/p1", "/no-date/family/p2"]);
    expect((links[0]!.querySelector("img") as HTMLImageElement).getAttribute("src")).toBe("/t/p1/256?v=v1");
    // Named as the timeline names its tiles; one with no thumbnail asks for none.
    expect(links[0]!.getAttribute("aria-label")).toBe("JPEG, 1 May 2024 at 10:00");
    expect(links[1]!.querySelector("img")).toBeNull();
    fireEvent.click(links[0]!);
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family/p1"));
  });

  it("asks once the words rest, not at each key", async () => {
    const { searches } = open((url) => (url.pathname.endsWith("/search") ? { body: { items: [], more: false, searched: 12, waiting: 0 } } : undefined));
    const input = await field();
    for (const words of ["a", "a d", "a dog"]) fireEvent.change(input, { target: { value: words } });
    expect(await screen.findByText("No photos match.", {}, { timeout: 2000 })).toBeTruthy();
    expect(searches().map((url) => url.searchParams.get("q"))).toEqual(["a dog"]);
  });

  it("shows more on request, from where the last page ended", async () => {
    const { searches } = open((url) => {
      if (!url.pathname.endsWith("/search")) return undefined;
      return url.searchParams.get("after") === null
        ? { body: { items: [photo("p1", "2024-05-01T10:00:00")], more: true, next: "3f000000.p1", searched: 12, waiting: 0 } }
        : { body: { items: [photo("p2", "2024-04-01T10:00:00")], more: false, searched: 12, waiting: 0 } };
    });
    await search("a dog");
    fireEvent.click(await screen.findByRole("button", { name: "Show more" }));
    expect(await screen.findByText("2 photos")).toBeTruthy();
    expect(searches().map((url) => url.searchParams.get("after"))).toEqual([null, "3f000000.p1"]);
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  });

  it("shows the likely matches first, and the less likely ones under their heading once asked for", async () => {
    const { searches } = open((url) => {
      if (!url.pathname.endsWith("/search")) return undefined;
      return url.searchParams.get("after") === null
        ? { body: { items: [photo("p1"), photo("p2"), photo("p3")], more: true, next: "3f000000.p3", searched: 120, waiting: 0, likely: 2 } }
        : { body: { items: [photo("p4")], more: false, searched: 120, waiting: 0, likely: 2 } };
    });
    await search("a birthday cake");
    expect(await screen.findByText("2 photos")).toBeTruthy();
    expect(screen.getAllByRole("link").map((link) => link.getAttribute("href"))).toEqual(["/no-date/family/p1", "/no-date/family/p2"]);
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show less likely matches" }));
    expect(await screen.findByText("3 photos")).toBeTruthy();
    const less = screen.getByRole("heading", { name: "Less likely matches" });
    expect(less).toBeTruthy();
    expect(screen.getAllByRole("list")).toHaveLength(2);
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByText("4 photos")).toBeTruthy();
    expect(searches().map((url) => url.searchParams.get("after"))).toEqual([null, "3f000000.p3"]);
    expect(screen.queryByRole("button", { name: /Show/ })).toBeNull();
  });

  it("goes on to the next page while likely matches are still to come, and offers the rest only after them", async () => {
    open((url) => {
      if (!url.pathname.endsWith("/search")) return undefined;
      return url.searchParams.get("after") === null
        ? { body: { items: [photo("p1"), photo("p2")], more: true, next: "3f000000.p2", searched: 120, waiting: 0, likely: 3 } }
        : { body: { items: [photo("p3"), photo("p4")], more: false, searched: 120, waiting: 0, likely: 3 } };
    });
    await search("mountains");
    fireEvent.click(await screen.findByRole("button", { name: "Show more" }));
    expect(await screen.findByText("3 photos")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show less likely matches" }));
    expect(await screen.findByText("4 photos")).toBeTruthy();
  });

  it("says there are no close matches when none is likely, and offers the rest", async () => {
    open((url) => (url.pathname.endsWith("/search") ? { body: { items: [photo("p1")], more: false, searched: 120, waiting: 0, likely: 0 } } : undefined));
    await search("a unicorn");
    expect(await screen.findByText("No close matches.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show less likely matches" }));
    expect(await screen.findByText("1 photo")).toBeTruthy();
  });

  it("starts with the likely matches again for other words", async () => {
    open((url) =>
      url.pathname.endsWith("/search") ? { body: { items: [photo("p1"), photo("p2")], more: false, searched: 120, waiting: 0, likely: 1 } } : undefined,
    );
    await search("a dog");
    fireEvent.click(await screen.findByRole("button", { name: "Show less likely matches" }));
    expect(await screen.findByText("2 photos")).toBeTruthy();
    await search("a cat");
    expect(await screen.findByText("1 photo")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show less likely matches" })).toBeTruthy();
  });

  it("keeps to the days and favourites chosen, and asks nothing for days the wrong way round", async () => {
    const { searches } = open((url) => (url.pathname.endsWith("/search") ? { body: { items: [], more: false, searched: 3, waiting: 0 } } : undefined));
    const input = await field();
    fireEvent.change(input, { target: { value: "a dog" } });
    fireEvent.click(screen.getByText("Filters"));
    fireEvent.change(screen.getByLabelText("From"), { target: { value: "2024-06-01" } });
    fireEvent.change(screen.getByLabelText("To"), { target: { value: "2024-01-01" } });
    await search("a dog");
    expect(await screen.findByText("“From” must be before “To”.")).toBeTruthy();
    expect(searches()).toEqual([]);
    fireEvent.change(screen.getByLabelText("To"), { target: { value: "2024-12-31" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Favourites only" }));
    await waitFor(() => expect(searches().length).toBeGreaterThan(0));
    const last = searches().at(-1)!;
    expect([last.searchParams.get("from"), last.searchParams.get("to"), last.searchParams.get("favorite")]).toEqual(["2024-06-01", "2024-12-31", "1"]);
  });

  it("says why search cannot be used, and asks nothing", async () => {
    const { searches } = open((url) =>
      url.pathname.endsWith("/state") ? { body: { ...ready, ready: false, reason: "No search model is installed." } } : undefined,
    );
    await search("a dog");
    expect(await screen.findByText("No search model is installed.")).toBeTruthy();
    expect(searches()).toEqual([]);
  });

  it("asks again from the start when search moved to another model meanwhile", async () => {
    let moved = false;
    const { searches } = open((url) => {
      if (!url.pathname.endsWith("/search")) return undefined;
      if (url.searchParams.get("after") === null) return { body: { items: [photo("p1", "2024-05-01T10:00:00")], more: true, next: "old.p1", searched: 2, waiting: 0 } };
      moved = true;
      return { status: 410, body: { error: "search moved to another model", code: "start_over" } };
    });
    await search("a dog");
    fireEvent.click(await screen.findByRole("button", { name: "Show more" }));
    await waitFor(() => expect(moved).toBe(true));
    await waitFor(() => expect(searches().filter((url) => url.searchParams.get("after") === null).length).toBe(2));
    expect(await screen.findByText("1 photo")).toBeTruthy();
  });

  it("takes as many characters as the server's helper does, and asks how many only once someone searches", async () => {
    const { asked } = open((url) => (url.pathname.endsWith("/state") ? { body: { ...ready, max_characters: 100 } } : undefined));
    const input = (await field()) as HTMLInputElement;
    expect(input.maxLength).toBe(1000);
    expect(asked.some((url) => url.pathname.endsWith("/search/state"))).toBe(false);
    fireEvent.change(input, { target: { value: "a dog" } });
    await waitFor(() => expect(((screen.getByRole("searchbox", { name: "Search photos in Family" })) as HTMLInputElement).maxLength).toBe(100));
  });

  it("opens with / and closes with Escape", async () => {
    open(() => undefined);
    const input = await field();
    fireEvent.focus(input);
    expect(screen.queryByText(/Describe what is in the photo/)).toBeNull();
    fireEvent.keyDown(document.body, { key: "/" });
    await waitFor(() => expect(document.activeElement).toBe(input));
    fireEvent.change(input, { target: { value: "a" } });
    expect(await screen.findByText(/Describe what is in the photo/)).toBeTruthy();
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => expect(screen.queryByText(/Describe what is in the photo/)).toBeNull());
  });
});
