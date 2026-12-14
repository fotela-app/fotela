import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import type { Group } from "../../api/shapes";
import { GroupDialog } from "./GroupDialog";

beforeAll(() => {
  // jsdom has no <dialog> methods.
  HTMLDialogElement.prototype.showModal ||= function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ||= function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

type Answer = { status?: number; body?: unknown };
type Sent = { url: string; body: unknown };

const account = (id: string, name: string, removed = false) => ({ account_id: id, login: id.toLowerCase(), name, role: "member", created: "2026-01-01T00:00:00Z", disabled: false, removed, grants: [] });
const cousins: Group = { group_id: "G1", name: "Cousins", members: [{ account_id: "A2", name: "Ben" }] };

function world(routes: Record<string, Answer> = {}) {
  const sent: Sent[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method !== "GET") sent.push({ url, body: JSON.parse(String(init?.body ?? "null")) });
      const all: Record<string, Answer> = {
        "GET /api/admin/accounts": { body: { accounts: [account("A1", "Anna"), account("A2", "Ben"), account("A9", "Gone", true)] } },
        "GET /api/v1/accounts": { body: { accounts: [account("A1", "Anna"), account("A2", "Ben"), account("A9", "Gone", true)] } },
        ...routes,
      };
      const route = all[`${method} ${url}`];
      if (route === undefined) return new Response(JSON.stringify({ error: `no route ${method} ${url}` }), { status: 404, statusText: "Text" });
      return new Response(JSON.stringify(route.body ?? {}), { status: route.status ?? 200, statusText: "Text" });
    }),
  );
  return sent;
}

function open(group?: Group, onClose: () => void = () => {}) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <GroupDialog group={group} onClose={onClose} />
    </QueryClientProvider>,
  );
}

const made = { status: 200, body: { group: cousins } };
const save = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

describe("the group dialog", () => {
  it("makes a group with the people ticked", async () => {
    const sent = world({ "POST /api/admin/groups": made });
    const onClose = vi.fn();
    open(undefined, onClose);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Cousins" } });
    fireEvent.click(await screen.findByRole("checkbox", { name: "Ben" }));
    expect(screen.queryByRole("checkbox", { name: "Gone" })).toBeNull();
    save("Make the group");
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sent).toEqual([{ url: "/api/admin/groups", body: { name: "Cousins", members: ["A2"] } }]);
  });

  it("sends only what changed when a group is edited, and nothing when nothing did", async () => {
    const sent = world({ "POST /api/admin/groups/G1": made });
    const onClose = vi.fn();
    open(cousins, onClose);
    expect(((await screen.findByRole("checkbox", { name: "Ben" })) as HTMLInputElement).checked).toBe(true);
    save("Save");
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(sent).toEqual([]);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Kin" } });
    save("Save");
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(2));
    expect(sent).toEqual([{ url: "/api/admin/groups/G1", body: { name: "Kin" } }]);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Cousins" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Anna" }));
    save("Save");
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(3));
    expect(sent[1]).toEqual({ url: "/api/admin/groups/G1", body: { members: ["A2", "A1"] } });
  });

  it("says why when the name is already used", async () => {
    world({ "POST /api/admin/groups": { status: 409, body: { error: "A group with this name exists.", code: "x" } } });
    const onClose = vi.fn();
    open(undefined, onClose);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Cousins" } });
    save("Make the group");
    expect((await screen.findByRole("alert")).textContent).toContain("A group with this name exists.");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("removes a group after asking", async () => {
    const sent = world({ "POST /api/admin/groups/G1/remove": { status: 204 } });
    const onClose = vi.fn();
    open(cousins, onClose);
    save("Remove the group");
    expect(screen.getByText(/Remove the group Cousins\?/)).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Remove the group" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sent).toEqual([{ url: "/api/admin/groups/G1/remove", body: {} }]);
  });
});
