import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterContextProvider, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { createAppRouter } from "../router";
import paths from "../paths.json";
import { LeaveDialog, libraryAreas } from "./LeaveDialog";

let client: QueryClient;
let router: ReturnType<typeof createAppRouter>;
let posts: string[] = [];
let refusal: { status: number; message: string } | null = null;
let closed = 0;

function start(at: string, dialog: Parameters<typeof LeaveDialog>[0]) {
  router = createAppRouter(createMemoryHistory({ initialEntries: [at] }));
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
      <RouterContextProvider router={router}>
        <LeaveDialog {...dialog} />
      </RouterContextProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  posts = [];
  refusal = null;
  closed = 0;
  client = createQueryClient();
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const url = new URL(path, "http://x");
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (init?.method === "POST") {
        posts.push(url.pathname);
        return refusal ? json({ error: refusal.message }, refusal.status) : json({});
      }
      if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A", login: "anna", name: "Anna", role: "member" } });
      if (url.pathname === "/api/v1/libraries") return json({ libraries: [] });
      if (url.pathname === "/api/v1/shared") return json({ albums: [], libraries: [] });
      return json({ error: "none" }, 404);
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("the leave dialog", () => {
  it("leaves a library after asking, and goes to the start when it was being looked at", async () => {
    start("/photos/ben", { kind: "library", slug: "ben", name: "Ben's photos", onClose: () => void (closed += 1) });
    const dialog = await screen.findByRole("dialog", { name: "Leave Ben's photos?", hidden: true });
    expect(within(dialog).getByText(/You stop seeing this library/)).toBeTruthy();
    expect(posts).toEqual([]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Leave", hidden: true }));
    await waitFor(() => expect(posts).toEqual(["/api/v1/libraries/ben/leave"]));
    await waitFor(() => expect(closed).toBe(1));
    await waitFor(() => expect(router.state.location.pathname).not.toBe("/photos/ben"));
  });

  it("knows every address of the page that names a library", () => {
    const named = new Set(paths.flatMap((path) => /^\/([a-z-]+)\/\{slug\}/.exec(path)?.[1] ?? []));
    expect([...libraryAreas].sort()).toEqual([...named].sort());
  });

  it("goes to the start after leaving from any of the library's addresses", async () => {
    for (const area of ["favorites", "tag", "faces", "duplicates", "trash"]) {
      start(`/${area}/ben`, { kind: "library", slug: "ben", name: "Ben's photos", onClose: () => void (closed += 1) });
      const dialog = await screen.findByRole("dialog", { name: "Leave Ben's photos?", hidden: true });
      fireEvent.click(within(dialog).getByRole("button", { name: "Leave", hidden: true }));
      await waitFor(() => expect(router.state.location.pathname).not.toBe(`/${area}/ben`));
      cleanup();
    }
  });

  it("leaves an album after asking", async () => {
    start("/shared", { kind: "album", albumId: "A", name: "Holiday", onClose: () => void (closed += 1) });
    const dialog = await screen.findByRole("dialog", { name: "Leave Holiday?", hidden: true });
    expect(within(dialog).getByText(/You stop seeing this album/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Leave", hidden: true }));
    await waitFor(() => expect(posts).toEqual(["/api/v1/albums/A/leave"]));
    await waitFor(() => expect(closed).toBe(1));
    expect(router.state.location.pathname).toBe("/shared");
  });

  it("shows the server's refusal and stays", async () => {
    refusal = { status: 409, message: "The owner cannot leave." };
    start("/photos/ben", { kind: "library", slug: "ben", name: "Ben's photos", onClose: () => void (closed += 1) });
    const dialog = await screen.findByRole("dialog", { name: "Leave Ben's photos?", hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "Leave", hidden: true }));
    expect(await within(dialog).findByText("The owner cannot leave.")).toBeTruthy();
    expect(closed).toBe(0);
    expect(router.state.location.pathname).toBe("/photos/ben");
  });
});
