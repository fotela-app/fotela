import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { createAppRouter } from "../router";
import { LibraryPill } from "./LibraryPicker";

vi.mock("../screens/Timeline", () => ({
  Timeline: ({ slug }: { slug: string }) => (
    <main>
      <LibraryPill slug={slug} />
    </main>
  ),
}));

const lib = (slug: string, level: string) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level, uploads: true, dated: 10, undated: 0, trashed: 0 });
const account = (role: string) => ({ account_id: "A1", login: "anna", name: "Anna", role });

function open(role: string, libraries: unknown[]) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: account(role) });
      if (url === "/api/v1/libraries") return json({ libraries });
      if (url === "/api/v1/shared") return json({ albums: [], libraries: [] });
      return json({ error: "none" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: ["/photos/family"] }));
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the library's menu", () => {
  it("offers Share to an owner and to an administrator", async () => {
    open("member", [lib("family", "owner")]);
    fireEvent.click(await screen.findByRole("button", { name: /Name family/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Share this library" }));
    expect(await screen.findByRole("dialog", { hidden: true, name: "Share Name family" })).toBeTruthy();
    cleanup();
    open("administrator", [lib("family", "owner"), lib("trips", "owner")]);
    fireEvent.click(await screen.findByRole("button", { name: /Name family/ }));
    expect(await screen.findByRole("button", { name: "Share this library" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Leave this library" })).toBeNull();
  });

  it("offers Leave to someone the library is shared with and no Share to a writer", async () => {
    open("member", [lib("family", "writer")]);
    fireEvent.click(await screen.findByRole("button", { name: /Name family/ }));
    expect(screen.queryByRole("button", { name: "Share this library" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Leave this library" }));
    expect(await screen.findByRole("dialog", { hidden: true, name: /Leave/ })).toBeTruthy();
  });

  it("is the plain name with one library and nothing to do", async () => {
    open("member", [lib("family", "owner")].map((one) => ({ ...one, level: "none" })));
    expect(await screen.findAllByText("Name family")).not.toEqual([]);
    expect(screen.queryByRole("button", { name: /Name family/ })).toBeNull();
  });
});
