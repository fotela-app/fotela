import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient, useSimilarGroups } from "../api/queries";
import type { Library } from "../api/shapes";
import { formatInstant } from "../i18n";
import { KeptGroups } from "./KeptGroups";

const library: Library = {
  library_id: "L1",
  slug: "family",
  name: "Family",
  level: "admin",
  uploads: false,
  dated: 0,
  undated: 0,
  trashed: 0,
};

const photo = (id: string, over: Record<string, unknown> = {}) => ({ asset_id: id, v: "v1", ...over });

const group = (ids: string[], over: Record<string, unknown> = {}) => ({
  distinct_ids: ids,
  at: "2026-11-01T10:00:00Z",
  by: { account_id: "a1", name: "Ana" },
  photos: ids.map((id) => photo(id)),
  ...over,
});

let kept: ReturnType<typeof group>[];
let pages: Record<string, { body?: unknown; status?: number }> = {};
let calls: { method: string; url: string; body?: string }[] = [];
let clearStatus = 200;
let groupReads = 0;
let client: QueryClient;

const clearPath = "/api/v1/libraries/family/similar/kept/clear";

/** A made-up server that remembers: clearing takes the groups out of the kept list. */
function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      calls.push({ method: init?.method ?? "GET", url: path, ...(init?.body ? { body: String(init.body) } : {}) });
      if (path.startsWith("/api/v1/libraries/family/similar?")) {
        groupReads += 1;
        return new Response(JSON.stringify({ groups: [], total: 0, less_certain: { lined_up: 0, same_second: 0, kept_before: 0, raw_pair: 0, not_measured: 0 }, external: false }), {
          status: 200,
        });
      }
      if (path === clearPath) {
        if (clearStatus !== 200) return new Response(JSON.stringify({ error: "Not now." }), { status: clearStatus });
        const body = JSON.parse(String(init?.body)) as { ids?: string[]; all?: true };
        const before = kept.length;
        kept = body.all === true ? [] : kept.filter((one) => !one.distinct_ids.some((id) => body.ids?.includes(id)));
        return new Response(JSON.stringify({ cleared: before - kept.length }), { status: 200 });
      }
      const after = new URL(path, "http://x").searchParams.get("after") ?? "";
      if (after === "" && pages[""] === undefined) {
        return new Response(JSON.stringify({ kept, total: kept.length }), { status: 200 });
      }
      const page = pages[after] ?? { status: 404, body: { error: "none" } };
      return new Response(JSON.stringify(page.body ?? {}), { status: page.status ?? 200 });
    }),
  );
}

let watches: { callback: IntersectionObserverCallback; elements: Set<Element>; live: boolean }[] = [];

function Groups() {
  useSimilarGroups("family", "copies");
  return null;
}

function start() {
  const root = createRootRoute({ component: Outlet });
  const duplicates = createRoute({ getParentRoute: () => root, path: "/duplicates/$slug", component: () => null });
  const kept = createRoute({ getParentRoute: () => root, path: "/duplicates/$slug/kept", component: () => <KeptGroups library={library} /> });
  const router = createRouter({
    routeTree: root.addChildren([duplicates, kept]),
    history: createMemoryHistory({ initialEntries: ["/duplicates/family/kept"] }),
    defaultPreload: false,
  });
  render(
    <QueryClientProvider client={client}>
      <Groups />
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

const clears = () => calls.filter((call) => call.url === clearPath);

beforeEach(() => {
  kept = [];
  pages = {};
  calls = [];
  clearStatus = 200;
  groupReads = 0;
  watches = [];
  client = createQueryClient();
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      private watch: (typeof watches)[number];
      constructor(callback: IntersectionObserverCallback) {
        this.watch = { callback, elements: new Set(), live: true };
        watches.push(this.watch);
      }
      observe(element: Element) {
        this.watch.elements.add(element);
      }
      disconnect() {
        this.watch.live = false;
      }
      unobserve() {}
    },
  );
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  serve();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the kept groups screen", () => {
  it("lists each kept group with its photos, when and by whom", async () => {
    kept = [group(["A", "B"]), group(["C", "D", "E"], { by: { account_id: "a2", name: "Ben" }, at: "2026-10-02T08:00:00Z" })];
    start();
    const ben = (await screen.findByText("Ben")).closest("li") as HTMLElement;
    expect(within(ben).getByText("3 photos")).toBeTruthy();
    expect(ben.textContent).toContain(`Kept by Ben on ${formatInstant("2026-10-02T08:00:00Z")}`);
    const ana = screen.getByText("Ana").closest("li") as HTMLElement;
    expect(within(ana).getByText("2 photos")).toBeTruthy();
    expect(ana.textContent).toContain(`Kept by Ana on ${formatInstant("2026-11-01T10:00:00Z")}`);
    const images = Array.from(document.querySelectorAll("img")).map((img) => img.getAttribute("src"));
    expect(images).toEqual(["/t/A/256?v=v1", "/t/B/256?v=v1", "/t/C/256?v=v1", "/t/D/256?v=v1", "/t/E/256?v=v1"]);
  });

  it("says only when a kept group that nobody is named for was kept", async () => {
    kept = [group(["A", "B"], { by: undefined })];
    start();
    expect(await screen.findByText(`Kept on ${formatInstant("2026-11-01T10:00:00Z")}`)).toBeTruthy();
    expect(screen.queryByText(/Kept by/)).toBeNull();
  });

  it("shows a photo in the trash from the trash and counts it", async () => {
    kept = [group(["A", "B"], { photos: [photo("A"), photo("B", { trashed: true })] })];
    start();
    await screen.findByText("1 of them is in the trash.");
    const images = Array.from(document.querySelectorAll("img")).map((img) => img.getAttribute("src"));
    expect(images).toEqual(["/t/A/256?v=v1", "/t/B/256?trash=1&v=v1"]);
  });

  it("clears a group by sending every id it stands for", async () => {
    // A group stands for its decisions, which are neither its photos nor as many.
    kept = [group(["A", "B"], { distinct_ids: ["d1", "d2", "d3"] }), group(["C", "D", "E"])];
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Clear this group of 2 photos" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Clear this group of 2 photos" })).toBeNull());
    expect(clears()).toHaveLength(1);
    expect(JSON.parse(clears()[0]?.body ?? "{}")).toEqual({ ids: ["d1", "d2", "d3"] });
  });

  it("clears all only after asking, and says how many it will clear", async () => {
    kept = [group(["A", "B"]), group(["C", "D"])];
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Clear all…" }));
    const dialog = screen.getByRole("dialog", { name: "Clear all 2 kept groups?" });
    expect(within(dialog).getByText("They are listed as duplicates again. No photo is changed or removed.")).toBeTruthy();
    expect(clears()).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Clear 2 groups" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Clear all…" })).toBeNull());
    expect(JSON.parse(clears()[0]?.body ?? "{}")).toEqual({ all: true });
  });

  it("cancelling the clear of all sends nothing", async () => {
    kept = [group(["A", "B"])];
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Clear all…" }));
    const dialog = screen.getByRole("dialog", { name: "Clear 1 kept group?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(clears()).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Clear this group of 2 photos" })).toBeTruthy();
  });

  it("reads the list again after a clearing and says how many were cleared", async () => {
    kept = [group(["A", "B"]), group(["C", "D"])];
    start();
    const [first] = await screen.findAllByRole("button", { name: "Clear this group of 2 photos" });
    fireEvent.click(first as HTMLElement);
    expect(await screen.findByText("1 group is listed as duplicates again.")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Clear this group of 2 photos" })).toHaveLength(1);
  });

  it("reads the next page when the end of the list comes into reach", async () => {
    kept = [group(["A", "B"])];
    pages[""] = { body: { kept: [group(["A", "B"])], total: 2, next: "n1" } };
    pages["n1"] = { body: { kept: [group(["C", "D"])], total: 2 } };
    start();
    await screen.findByRole("button", { name: "Clear this group of 2 photos" });
    await waitFor(() => expect(watches.some((w) => w.live && w.elements.size > 0)).toBe(true));
    act(() => {
      for (const watch of watches.filter((w) => w.live && w.elements.size)) {
        watch.callback([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver);
      }
    });
    await waitFor(() => expect(calls.some((call) => call.url.includes("after=n1"))).toBe(true));
    expect(await screen.findAllByRole("button", { name: "Clear this group of 2 photos" })).toHaveLength(2);
  });

  it("has no button to clear all when no group is kept", async () => {
    start();
    expect(await screen.findByText("No group was kept.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Clear all…" })).toBeNull();
  });

  it("says a refusal and keeps the group listed", async () => {
    kept = [group(["A", "B"])];
    clearStatus = 409;
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Clear this group of 2 photos" }));
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByText("Not now.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Clear this group of 2 photos" })).toBeTruthy();
  });

  it("asks the duplicates page for its groups again after a group is cleared", async () => {
    kept = [group(["A", "B"])];
    start();
    await waitFor(() => expect(groupReads).toBeGreaterThan(0));
    const before = groupReads;
    fireEvent.click(await screen.findByRole("button", { name: "Clear this group of 2 photos" }));
    await waitFor(() => expect(groupReads).toBeGreaterThan(before));
  });

  it("sends a group once when Clear is pressed twice before the page has drawn again", async () => {
    kept = [group(["A", "B"])];
    start();
    const button = await screen.findByRole("button", { name: "Clear this group of 2 photos" });
    act(() => {
      button.click();
      button.click();
    });
    await screen.findByText("No group was kept.");
    expect(clears()).toHaveLength(1);
  });

  it("sends the clear of all once when it is pressed twice before the page has drawn again", async () => {
    kept = [group(["A", "B"])];
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Clear all…" }));
    const button = within(screen.getByRole("dialog")).getByRole("button", { name: "Clear 1 group" });
    act(() => {
      button.click();
      button.click();
    });
    await screen.findByText("No group was kept.");
    expect(clears()).toHaveLength(1);
  });

  it("gives the heading the focus when the row that had it is gone", async () => {
    kept = [group(["A", "B"]), group(["C", "D", "E"])];
    start();
    const button = await screen.findByRole("button", { name: "Clear this group of 2 photos" });
    button.focus();
    fireEvent.click(button);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Kept groups" })));
    expect(screen.queryByRole("button", { name: "Clear this group of 2 photos" })).toBeNull();
  });

  it("gives the heading the focus after all were cleared, as the button that asked is gone", async () => {
    kept = [group(["A", "B"])];
    start();
    const opener = await screen.findByRole("button", { name: "Clear all…" });
    opener.focus();
    fireEvent.click(opener);
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Clear 1 group" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Kept groups" })));
  });

  it("says a refusal of the clear of all in the dialog, and not again when it is asked anew", async () => {
    kept = [group(["A", "B"])];
    clearStatus = 409;
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Clear all…" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Clear 1 group" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("Not now.");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear all…" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  it("shows five pictures of a larger group and says how many photos it has", async () => {
    kept = [group(["A", "B", "C", "D", "E", "F"])];
    start();
    expect(await screen.findByText("6 photos")).toBeTruthy();
    expect(document.querySelectorAll("img")).toHaveLength(5);
  });

  it("keeps a person's name from being translated and leaves the words and the date to the language", async () => {
    kept = [group(["A", "B"])];
    start();
    const name = await screen.findByText("Ana");
    expect(name.getAttribute("translate")).toBe("no");
    const sentence = name.parentElement as HTMLElement;
    expect(sentence.hasAttribute("data-format")).toBe(true);
    expect(sentence.closest("[translate]")).toBeNull();
    expect(sentence.textContent).toBe(`Kept by Ana on ${formatInstant("2026-11-01T10:00:00Z")}`);
  });
});
