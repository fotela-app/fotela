import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { Trash } from "./Trash";

const entry = (id: string, over: Record<string, unknown> = {}) => ({
  id,
  mime: "image/jpeg",
  version: "v1",
  thumb: true,
  name: `${id}.jpg`,
  trashed_at: "2026-11-01T10:00:00Z",
  kept_until: "2026-12-01T10:00:00Z",
  ...over,
});

let watches: { callback: IntersectionObserverCallback; elements: Set<Element>; live: boolean }[] = [];
let pages: Record<string, { body?: unknown; status?: number }> = {};
let calls: { url: string; body?: string }[] = [];
let restoreStatus = 200;
let client: QueryClient;

function serve() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      calls.push({ url: path, ...(init?.body ? { body: String(init.body) } : {}) });
      if (path.endsWith("/ops")) {
        if (restoreStatus === 200) {
          const gone: string[] = JSON.parse(String(init?.body)).args.assets;
          for (const page of Object.values(pages)) {
            const body = page.body as { items: { id: string }[] } | undefined;
            if (body) page.body = { ...body, items: body.items.filter((item) => !gone.includes(item.id)) };
          }
        }
        return restoreStatus === 200
          ? new Response(JSON.stringify({ seq: 1, op_id: "x", duplicate: false }), { status: 200 })
          : new Response(JSON.stringify({ error: "no" }), { status: restoreStatus });
      }
      const after = new URL(path, "http://x").searchParams.get("after") ?? "";
      const page = pages[after] ?? { status: 404, body: { error: "none" } };
      return new Response(JSON.stringify(page.body ?? {}), { status: page.status ?? 200 });
    }),
  );
}

function start(writer = true, at = "/trash/family") {
  const root = createRootRoute({ component: Outlet });
  const trash = createRoute({ getParentRoute: () => root, path: "/trash/$slug", component: () => <Trash slug="family" writer={writer} /> });
  const one = createRoute({ getParentRoute: () => trash, path: "$assetId", component: () => null });
  const router = createRouter({
    routeTree: root.addChildren([trash.addChildren([one])]),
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
  calls = [];
  pages = {};
  restoreStatus = 200;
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

const restoreCalls = () => calls.filter((call) => call.url.endsWith("/ops"));

describe("the trash screen", () => {
  it("shows the heading, the rule, the pictures and until when each is kept", async () => {
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    start();
    await screen.findByRole("heading", { name: "Trash" });
    await screen.findAllByText(/Kept until/);
    expect(screen.getByText(/stay here for at least 30 days/)).toBeTruthy();
    const images = document.querySelectorAll("img");
    expect(Array.from(images).map((img) => img.getAttribute("src"))).toEqual(["/t/A/256?trash=1&v=v1", "/t/B/256?trash=1&v=v1"]);
    expect(screen.getAllByText(/Kept until/)).toHaveLength(2);
    expect(document.querySelectorAll("time")).toHaveLength(2);
  });

  it("says that the trash is empty", async () => {
    pages[""] = { body: { items: [], more: false } };
    start();
    expect(await screen.findByText("The trash is empty.")).toBeTruthy();
  });

  it("restores from the grid, drops the tile and says so", async () => {
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Restore A.jpg" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Restore A.jpg" })).toBeNull());
    expect(screen.getByRole("button", { name: "Restore B.jpg" })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Restored.");
    const sent = JSON.parse(restoreCalls()[0]?.body ?? "{}");
    expect(sent.op).toBe("asset.restore");
    expect(sent.args).toEqual({ assets: ["A"] });
  });

  it("shows again what was trashed again somewhere else", async () => {
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Restore A.jpg" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Restore A.jpg" })).toBeNull());
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    await act(() => client.refetchQueries({ queryKey: ["trash", "family"] }));
    expect(await screen.findByRole("button", { name: "Restore A.jpg" })).toBeTruthy();
  });

  it("shows a failed restore at the tile and keeps the tile", async () => {
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    restoreStatus = 500;
    start();
    fireEvent.click(await screen.findByRole("button", { name: "Restore A.jpg" }));
    await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "Restore A.jpg" })).toBeTruthy();
  });

  it("offers no Restore to a reader", async () => {
    pages[""] = { body: { items: [entry("A")], more: false } };
    start(false);
    await screen.findByText(/Kept until/);
    expect(screen.queryByRole("button", { name: /Restore/ })).toBeNull();
  });

  it("opens one in a dialog with its larger picture and both dates, restores there, and has no link to the original", async () => {
    pages[""] = { body: { items: [entry("A", { mime: "video/mp4" }), entry("B")], more: false } };
    const router = start(true, "/trash/family/A");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    expect(dialog.querySelector("img")?.getAttribute("src")).toBe("/t/A/1440?trash=1&v=v1");
    expect(dialog.querySelector("video")).toBeNull();
    expect(dialog.querySelector("a")).toBeNull();
    expect(within(dialog).getByText(/Moved to the trash/)).toBeTruthy();
    expect(within(dialog).getByText(/Kept until/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Restore" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/trash/family"));
    await waitFor(() => expect(screen.queryByRole("dialog", { hidden: true })).toBeNull());
    expect(screen.getByRole("status").textContent).toBe("Restored.");
  });

  it("closes the dialog with Escape", async () => {
    pages[""] = { body: { items: [entry("A")], more: false } };
    const router = start(true, "/trash/family/A");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/trash/family"));
  });

  it("gives the focus to the heading when the restored tile had it", async () => {
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    start();
    const button = await screen.findByRole("button", { name: "Restore A.jpg" });
    button.focus();
    fireEvent.click(button);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Trash" })));
  });

  it("gives the focus to the tile when a dialog opened by its address is closed", async () => {
    pages[""] = { body: { items: [entry("A"), entry("B")], more: false } };
    start(true, "/trash/family/B");
    fireEvent(await screen.findByRole("dialog"), new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(document.activeElement?.getAttribute("data-asset")).toBe("B"));
  });

  it("ignores a second press while the first is under way", async () => {
    pages[""] = { body: { items: [entry("A")], more: false } };
    let release = () => {};
    const gate = new Promise<void>((resolve) => (release = resolve));
    const inner = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) => {
      if (path.endsWith("/ops")) {
        calls.push({ url: path, body: String(init?.body) });
        await gate;
        return new Response(JSON.stringify({ seq: 1, op_id: "x", duplicate: false }), { status: 200 });
      }
      return inner(path, init);
    }));
    start();
    const button = await screen.findByRole("button", { name: "Restore A.jpg" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect((button as HTMLButtonElement).disabled).toBe(false);
    await act(async () => release());
    expect(restoreCalls()).toHaveLength(1);
  });

  it("keeps the tiles when a re-read fails", async () => {
    pages[""] = { body: { items: [entry("A")], more: false } };
    start();
    await screen.findByText(/Kept until/);
    pages[""] = { status: 500, body: { error: "x" } };
    await act(async () => {
      await client.invalidateQueries({ queryKey: ["trash", "family"] });
    });
    expect(screen.getByRole("button", { name: "Restore A.jpg" })).toBeTruthy();
  });

  it("asks for a second page when the end comes in reach", async () => {
    pages[""] = { body: { items: [entry("A")], more: true, next: "n1" } };
    pages["n1"] = { body: { items: [entry("B")], more: false } };
    start();
    await screen.findByRole("button", { name: "Restore A.jpg" });
    await waitFor(() => expect(watches.some((w) => w.live && w.elements.size > 0)).toBe(true));
    act(() => {
      for (const watch of watches.filter((w) => w.live && w.elements.size)) {
        watch.callback([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver);
      }
    });
    await screen.findByRole("button", { name: "Restore B.jpg" });
    expect(calls.filter((c) => c.url.includes("after=n1"))).toHaveLength(1);
  });
});
