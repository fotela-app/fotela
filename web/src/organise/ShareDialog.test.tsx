import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { ShareDialog } from "./ShareDialog";

let client: QueryClient;
let ops: { op: string; args: Record<string, unknown> }[] = [];
let refuse = false;
let album: {
  album_id: string;
  title: string;
  count: number;
  shared: boolean;
  people: { account_id: string; name: string }[];
  groups: { group_id: string; name: string }[];
};
const allGroups = [
  { group_id: "G1", name: "Cousins", members: [{ account_id: "B", name: "Ben" }] },
  { group_id: "G2", name: "Book club", members: [{ account_id: "C", name: "Cleo" }] },
];

beforeEach(() => {
  ops = [];
  refuse = false;
  client = createQueryClient();
  album = { album_id: "A1", title: "Holiday", count: 1, shared: false, people: [{ account_id: "B", name: "Ben" }], groups: [] };
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const url = new URL(path, "http://x");
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as { op: string; args: Record<string, unknown> };
        ops.push({ op: body.op, args: body.args });
        if (refuse) return json({ error: "no such account" }, 400);
        if (body.op === "album.share") album = { ...album, shared: body.args["shared"] === true };
        return json({ seq: 1, op_id: "x", duplicate: false });
      }
      if (url.pathname === "/api/v1/people") return json({ people: [{ account_id: "B", name: "Ben" }, { account_id: "C", name: "Cleo" }] });
      if (url.pathname === "/api/v1/groups") return json({ groups: allGroups });
      if (url.pathname.endsWith("/albums")) return json({ albums: [album] });
      return json({ error: "none" }, 404);
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function open() {
  render(
    <QueryClientProvider client={client}>
      <ShareDialog slug="family" albumId="A1" onClose={() => {}} />
    </QueryClientProvider>,
  );
}

describe("the share dialog", () => {
  it("sends album.share with shared true when the switch is turned on, and shows the new state", async () => {
    open();
    const toggle = await screen.findByRole("checkbox", { name: "Show this album to the people below" });
    fireEvent.click(toggle);
    await waitFor(() => expect(ops).toEqual([{ op: "album.share", args: { album_id: "A1", shared: true } }]));
    await waitFor(() => expect((screen.getByRole("checkbox", { name: "Show this album to the people below" }) as HTMLInputElement).checked).toBe(true));
  });

  it("offers only the people not yet named, and adds one as a reader", async () => {
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Add Cleo" }));
    expect(screen.queryByRole("button", { name: "Add Ben" })).toBeNull();
    await waitFor(() => expect(ops).toEqual([{ op: "album.grant", args: { album_id: "A1", account_id: "C", level: "reader" } }]));
  });

  it("removes a named person with album.revoke", async () => {
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Remove Ben" }));
    await waitFor(() => expect(ops).toEqual([{ op: "album.revoke", args: { album_id: "A1", account_id: "B" } }]));
  });

  it("lists the groups an album is shown to by name and removes one", async () => {
    album = { ...album, groups: [{ group_id: "G1", name: "Cousins" }] };
    open();
    expect(await screen.findByText("Cousins")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Remove Cousins" }));
    await waitFor(() => expect(ops).toEqual([{ op: "album.revoke_group", args: { album_id: "A1", group_id: "G1" } }]));
  });

  it("shows an album to a group", async () => {
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Add Book club" }));
    await waitFor(() => expect(ops).toEqual([{ op: "album.grant_group", args: { album_id: "A1", group_id: "G2", level: "reader" } }]));
  });

  it("shows the message of a 400 answer", async () => {
    refuse = true;
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Add Cleo" }));
    expect((await screen.findByRole("alert")).textContent).toContain("no such account");
  });
});
