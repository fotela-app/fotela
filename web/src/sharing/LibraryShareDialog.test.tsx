import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { LibraryShareDialog } from "./LibraryShareDialog";

const library = { library_id: "L1", slug: "family", name: "Family library", level: "owner", uploads: true, dated: 48_000, undated: 210, trashed: 0 };
const me = { account_id: "A1", login: "jun", name: "Jun Yang", role: "member" };

let access: { accounts: { account_id: string; name: string; level: string }[]; groups: { group_id: string; name: string; level: string }[] };
let posts: unknown[] = [];
let refusal: { status: number; message: string } | null = null;

function start() {
  const onClose = vi.fn();
  render(
    <QueryClientProvider client={createQueryClient()}>
      <LibraryShareDialog library={library} onClose={onClose} />
    </QueryClientProvider>,
  );
  return onClose;
}

beforeEach(() => {
  posts = [];
  refusal = null;
  access = {
    accounts: [
      { account_id: "A1", name: "Jun Yang", level: "owner" },
      { account_id: "A2", name: "Mei Chen", level: "writer" },
    ],
    groups: [{ group_id: "G1", name: "Family", level: "reader" }],
  };
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const url = new URL(path, "http://x");
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (init?.method === "POST") {
        if (refusal) return json({ error: refusal.message }, refusal.status);
        const body = JSON.parse(String(init.body)) as { account_id?: string; group_id?: string; level: string | null };
        posts.push(body);
        if (body.level === null) {
          access = { accounts: access.accounts.filter((one) => one.account_id !== body.account_id), groups: access.groups.filter((one) => one.group_id !== body.group_id) };
        }
        return json(access);
      }
      if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: me });
      if (url.pathname === "/api/v1/libraries/family/access") return json(access);
      if (url.pathname === "/api/v1/people")
        return json({ people: [{ account_id: "A1", name: "Jun Yang" }, { account_id: "A2", name: "Mei Chen" }, { account_id: "A3", name: "Tom Yang" }] });
      if (url.pathname === "/api/v1/groups")
        return json({
          groups: [
            { group_id: "G1", name: "Family", members: ["Anna", "Wei", "Tom", "Sam", "Lu"].map((name, i) => ({ account_id: `M${i}`, name })) },
            { group_id: "G2", name: "Friends", members: [] },
          ],
        });
      return json({ error: "none" }, 404);
    }),
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("sharing a library", () => {
  it("lists who has access, an owner without a control", async () => {
    start();
    await screen.findByText("Mei Chen");
    expect(screen.getByText(/48,210 photos/)).toBeTruthy();
    expect(screen.getByText("Owner")).toBeTruthy();
    expect(screen.getByText("(you)")).toBeTruthy();
    expect(screen.queryByLabelText("Jun Yang's access")).toBeNull();
    expect(screen.queryByLabelText("Stop sharing with Jun Yang")).toBeNull();
    expect(screen.getByLabelText("Mei Chen's access")).toBeTruthy();
    expect(screen.getByText("Anna, Wei, Tom")).toBeTruthy();
    expect(screen.getByText(/and 2 others/)).toBeTruthy();
    // Those who already have it, and the viewer, are not offered again.
    const who = screen.getByLabelText("A person or a group");
    expect(within(who).queryByText("Mei Chen")).toBeNull();
    expect(within(who).queryByText("Jun Yang")).toBeNull();
    expect(within(who).queryByText("Family")).toBeNull();
    expect(within(who).getByText("Tom Yang")).toBeTruthy();
    expect(within(who).getByText("Friends")).toBeTruthy();
  });

  it("shares with a person and with a group at the level chosen", async () => {
    start();
    await screen.findByText("Mei Chen");
    const share = screen.getByRole("button", { name: "Share" });
    expect((share as HTMLButtonElement).disabled).toBe(true);
    await waitFor(() => expect(within(screen.getByLabelText("A person or a group")).queryByText("Tom Yang")).toBeTruthy());
    fireEvent.change(screen.getByLabelText("A person or a group"), { target: { value: "account:A3" } });
    fireEvent.click(screen.getByRole("button", { name: "Share" }));
    await waitFor(() => expect(posts).toEqual([{ account_id: "A3", level: "reader" }]));
    await waitFor(() => expect((screen.getByLabelText("A person or a group") as HTMLSelectElement).value).toBe(""));
    fireEvent.change(screen.getByLabelText("A person or a group"), { target: { value: "group:G2" } });
    fireEvent.change(screen.getByLabelText("Can view"), { target: { value: "writer" } });
    fireEvent.click(screen.getByRole("button", { name: "Share" }));
    await waitFor(() => expect(posts[1]).toEqual({ group_id: "G2", level: "writer" }));
  });

  it("changes a level and stops access, and the row leaves at once", async () => {
    start();
    await screen.findByText("Mei Chen");
    fireEvent.change(screen.getByLabelText("Mei Chen's access"), { target: { value: "reader" } });
    await waitFor(() => expect(posts).toEqual([{ account_id: "A2", level: "reader" }]));
    fireEvent.click(screen.getByRole("button", { name: "Stop sharing with Mei Chen" }));
    await waitFor(() => expect(within(screen.getByRole("list")).queryByText("Mei Chen")).toBeNull());
    expect(posts[1]).toEqual({ account_id: "A2", level: null });
    fireEvent.click(screen.getByRole("button", { name: "Stop sharing with Family" }));
    await waitFor(() => expect(posts[2]).toEqual({ group_id: "G1", level: null }));
  });

  it("shows the server's refusal", async () => {
    start();
    await screen.findByText("Mei Chen");
    refusal = { status: 403, message: "An owner's access cannot be changed" };
    fireEvent.click(screen.getByRole("button", { name: "Stop sharing with Mei Chen" }));
    expect(await screen.findByText(/cannot be changed/)).toBeTruthy();
    expect(screen.getByText("Mei Chen")).toBeTruthy();
  });
});
