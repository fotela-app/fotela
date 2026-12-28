import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { createAppRouter } from "../router";
import { selection } from "./selection";
import { Waiting } from "./Waiting";

type File = { id: string; version: string; guest_name: string; added: string };

let client: QueryClient;
let waiting: File[];
let level = "owner";
let posts: { path: string; body: { assets: string[] } }[];

const file = (id: string, guest: string): File => ({ id, version: "v1", guest_name: guest, added: "2026-12-06T10:00:00Z" });

beforeEach(() => {
  posts = [];
  level = "owner";
  client = createQueryClient();
  waiting = [file("w1", "Rose"), file("w2", "Tom"), file("w3", "Rose"), file("w4", "Rose")];
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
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
        const body = JSON.parse(String(init.body)) as { assets: string[] };
        posts.push({ path: url.pathname, body });
        waiting = waiting.filter((one) => !body.assets.includes(one.id));
        return json({ assets: body.assets });
      }
      if (url.pathname.endsWith("/waiting")) return json({ assets: waiting });
      if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A", login: "anna", name: "Anna", role: "member" } });
      if (url.pathname.endsWith("/libraries")) return json({ libraries: [{ library_id: "l", slug: "family", name: "Family", level, uploads: false, dated: 2, undated: 0, trashed: 0 }] });
      if (url.pathname.endsWith("/albums")) return json({ albums: [{ album_id: "A1", title: "Party", count: 64 }] });
      if (url.pathname.endsWith("/assets")) return json({ items: [], more: false });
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

function open() {
  render(
    <QueryClientProvider client={client}>
      <Waiting slug="family" albumId="A1" />
    </QueryClientProvider>,
  );
}

describe("the album's waiting box", () => {
  it("groups the waiting photos by guest and lets all of one guest's in", async () => {
    open();
    expect(await screen.findByText(/3 photos from/)).toBeTruthy();
    expect(screen.getByText(/1 photo from/)).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Add all" })[0]!);
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]).toEqual({ path: "/api/v1/albums/A1/waiting/let-in", body: { assets: ["w1", "w3", "w4"] } });
  });

  it("lets in and leaves out the chosen photos", async () => {
    open();
    await screen.findByText(/3 photos from/);
    fireEvent.click(screen.getAllByRole("button", { name: "Look" })[0]!);
    fireEvent.click(screen.getByRole("checkbox", { name: "Photo 1 from Rose" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Photo 3 from Rose" }));
    fireEvent.click(screen.getByRole("button", { name: "Add chosen" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]).toEqual({ path: "/api/v1/albums/A1/waiting/let-in", body: { assets: ["w1", "w4"] } });
    fireEvent.click(await screen.findByRole("checkbox", { name: "Photo 1 from Rose" }));
    fireEvent.click(screen.getByRole("button", { name: "Leave out chosen" }));
    fireEvent.click(within(screen.getByRole("group", { name: "Leave out" })).getByRole("button", { name: "Leave out" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]).toEqual({ path: "/api/v1/albums/A1/waiting/leave-out", body: { assets: ["w3"] } });
  });

  it("asks before leaving photos out, saying they go to the Trash", async () => {
    open();
    await screen.findByText(/3 photos from/);
    fireEvent.click(screen.getAllByRole("button", { name: "Leave out" })[0]!);
    expect(screen.getByText(/Leave out 3 photos\? They go to the Trash for 30 days/)).toBeTruthy();
    expect(posts).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByText(/Leave out 3 photos/)).toBeNull();
    expect(posts).toHaveLength(0);
  });

  it("shows nothing when no photo waits", async () => {
    waiting = [];
    const { container } = render(
      <QueryClientProvider client={client}>
        <Waiting slug="family" albumId="A1" />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(vi.mocked(fetch)).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container.textContent).toBe("");
  });

  it("shows the count in the album's heading for a writer only", async () => {
    const start = () => {
      const router = createAppRouter(createMemoryHistory({ initialEntries: ["/albums/family/A1"] }));
      render(
        <QueryClientProvider client={client}>
          <RouterProvider router={router} />
        </QueryClientProvider>,
      );
    };
    start();
    // Each fact its own element, after the count.
    const waiting = await screen.findByText("4 from guests waiting");
    expect(waiting.previousElementSibling?.textContent).toBe("64 items");
    cleanup();
    client = createQueryClient();
    level = "reader";
    start();
    await screen.findByText("64 items");
    expect(screen.queryByText(/from guests waiting/)).toBeNull();
  });
});
