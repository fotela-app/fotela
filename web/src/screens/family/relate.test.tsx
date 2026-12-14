import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { MemberDialog } from "./MemberDialog";
import { RelateForm } from "./RelateForm";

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
type Sent = { url: string; method: string; body: unknown };
type Fact = { kind: string; a: string; b: string };

const member = (id: string, name: string, more: Record<string, unknown> = {}) => ({
  member_id: id, name, has_account: false, memorial: false, rename_self: false, has_picture: false, ...more,
});
const ME = member("M1", "Jun", { has_account: true, account_id: "A1" });
const MAYA = member("M2", "Maya");
const BEN = member("M3", "Ben");

/** A server that keeps the facts it is told, and answers `routes` beyond that. */
function world(facts: Fact[] = [], routes: Record<string, Answer> = {}, members: unknown[] = [ME, MAYA, BEN]) {
  const sent: Sent[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body = init?.body === undefined ? undefined : JSON.parse(String(init.body));
      if (method !== "GET") sent.push({ url, method, body });
      const key = `${method} ${url}`;
      const answer = (): Answer => {
        if (key === "GET /api/v1/family") return { body: { me: "M1", members, relations: facts } };
        if (key === "GET /api/v1/session") return { body: { setup: true, no_login: false, account: { account_id: "A1", login: "jun", name: "Jun", role: "administrator" } } };
        if (key === "POST /api/v1/family/relations") {
          // "me" is the viewer's member, as the server reads it.
          const [a, b] = [body.a, body.b].map((end: string) => (end === "me" ? "M1" : end));
          const at = facts.findIndex((fact) => fact.kind === body.kind && fact.a === a && fact.b === b);
          if (body.remove === true) {
            if (at >= 0) facts.splice(at, 1);
          } else if (at < 0) facts.push({ kind: body.kind, a: a!, b: b! });
          return { body: { me: "M1", members, relations: facts } };
        }
        return routes[key] ?? { status: 404, body: { error: `no route ${key}` } };
      };
      const route = routes[key] ?? answer();
      return new Response(JSON.stringify(route.body ?? {}), { status: route.status ?? 200, statusText: "Text" });
    }),
  );
  return sent;
}

function open(ui: React.ReactElement) {
  render(<QueryClientProvider client={createQueryClient()}>{ui}</QueryClientProvider>);
}

const type = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const save = () => fireEvent.click(screen.getByRole("button", { name: "Save" }));
const relations = (sent: Sent[]) => sent.filter((one) => one.url === "/api/v1/family/relations").map((one) => one.body);

describe("saying how people are related", () => {
  it("says 'your' when related to the viewer and 'their' when related to someone else", async () => {
    world();
    open(<RelateForm member={MAYA as never} />);
    await screen.findByRole("option", { name: "Ben" });
    expect(screen.getByLabelText("Maya is your")).toBeTruthy();
    type("Related to", "M3");
    expect(await screen.findByLabelText("Maya is their")).toBeTruthy();
  });

  it("relates a person as the viewer's parent and child in the right direction", async () => {
    const sent = world();
    open(<RelateForm member={MAYA as never} />);
    await screen.findByRole("option", { name: "Ben" });
    type("Maya is your", "parent");
    save();
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(relations(sent)).toEqual([{ kind: "parent", a: "M2", b: "me" }]);

    type("Maya is your", "child");
    save();
    await waitFor(() => expect(sent).toHaveLength(3));
    expect(relations(sent).slice(1)).toEqual([
      { kind: "parent", a: "M2", b: "M1", remove: true },
      { kind: "parent", a: "me", b: "M2" },
    ]);
  });

  it("changes a relationship by taking the old one back first", async () => {
    const sent = world([{ kind: "partner", a: "M2", b: "M1" }]);
    const done = vi.fn();
    open(<RelateForm member={MAYA as never} onDone={done} />);
    await waitFor(() => expect((screen.getByLabelText("Maya is your") as HTMLSelectElement).value).toBe("partner"));
    type("Maya is your", "sibling");
    save();
    await waitFor(() => expect(done).toHaveBeenCalled());
    expect(relations(sent)).toEqual([
      { kind: "partner", a: "M2", b: "M1", remove: true },
      { kind: "sibling", a: "M2", b: "me" },
    ]);
  });

  it("sends nothing when the choice is what is there", async () => {
    const sent = world([{ kind: "parent", a: "M1", b: "M2" }]);
    const done = vi.fn();
    open(<RelateForm member={MAYA as never} onDone={done} />);
    await waitFor(() => expect((screen.getByLabelText("Maya is your") as HTMLSelectElement).value).toBe("child"));
    save();
    await waitFor(() => expect(done).toHaveBeenCalled());
    expect(sent).toEqual([]);
  });

  it("takes a relationship back with Not set", async () => {
    const sent = world([{ kind: "friend", a: "M2", b: "M1" }]);
    open(<RelateForm member={MAYA as never} />);
    await waitFor(() => expect((screen.getByLabelText("Maya is your") as HTMLSelectElement).value).toBe("friend"));
    type("Maya is your", "");
    save();
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(relations(sent)).toEqual([{ kind: "friend", a: "M2", b: "M1", remove: true }]);
  });

  it("shows the server's refusal of a contradiction", async () => {
    const done = vi.fn();
    world([], { "POST /api/v1/family/relations": { status: 400, body: { error: "Maya cannot be Jun's parent: Jun is Maya's parent." } } });
    open(<RelateForm member={MAYA as never} onDone={done} />);
    await screen.findByRole("option", { name: "Ben" });
    type("Maya is your", "parent");
    save();
    expect(await screen.findByText(/Jun is Maya's parent/)).toBeTruthy();
    expect(done).not.toHaveBeenCalled();
  });

  it("offers no 'You' and relates to another member when the session has no account", async () => {
    const sent = world([], { "GET /api/v1/session": { body: { setup: true, no_login: true } }, "POST /api/v1/family/members": { status: 201, body: { member: member("M9", "Joe") } } });
    const closed = vi.fn();
    open(<MemberDialog onClose={closed} />);
    await screen.findByRole("option", { name: "Maya" });
    expect(screen.queryByRole("option", { name: "You" })).toBeNull();
    type("Name", "Joe");
    type("Joe is their", "friend");
    save();
    await waitFor(() => expect(closed).toHaveBeenCalled());
    expect(relations(sent)).toEqual([{ kind: "friend", a: "M9", b: "M2" }]);
  });

  it("adds someone without an account and relates them to the viewer", async () => {
    const sent = world([], { "POST /api/v1/family/members": { status: 201, body: { member: member("M9", "Grandpa Joe", { gender: "male" }) } }, "POST /api/v1/family/members/M9": { body: { member: member("M9", "Grandpa Joe", { memorial: true }) } } });
    const closed = vi.fn();
    open(<MemberDialog onClose={closed} />);
    expect(screen.getByRole("heading", { name: "Add someone" })).toBeTruthy();
    await screen.findByRole("option", { name: "You" });
    type("Name", "Grandpa Joe");
    type("Gender", "male");
    fireEvent.click(screen.getByLabelText("In memory"));
    type("Grandpa Joe is your", "parent");
    save();
    await waitFor(() => expect(closed).toHaveBeenCalled());
    expect(sent).toEqual([
      { url: "/api/v1/family/members", method: "POST", body: { name: "Grandpa Joe", gender: "male" } },
      { url: "/api/v1/family/relations", method: "POST", body: { kind: "parent", a: "M9", b: "me" } },
      { url: "/api/v1/family/members/M9", method: "POST", body: { memorial: true } },
    ]);
  });

  it("changes how a person without an account is related with the dialog's one Save", async () => {
    const sent = world([{ kind: "friend", a: "M2", b: "M1" }]);
    const closed = vi.fn();
    open(<MemberDialog member={MAYA as never} onClose={closed} />);
    expect(screen.getAllByRole("button", { name: "Save" })).toHaveLength(1);
    await screen.findByRole("option", { name: "You" });
    const as = screen.getByLabelText("Maya is your") as HTMLSelectElement;
    await waitFor(() => expect(as.value).toBe("friend"));
    fireEvent.change(as, { target: { value: "sibling" } });
    save();
    await waitFor(() => expect(closed).toHaveBeenCalledTimes(1));
    expect(relations(sent)).toEqual([
      { kind: "friend", a: "M2", b: "M1", remove: true },
      { kind: "sibling", a: "M2", b: "me" },
    ]);
  });

  it("changes and removes a person without an account", async () => {
    const sent = world([], {
      "POST /api/v1/family/members/M2": { body: { member: member("M2", "Maya R", { gender: "female" }) } },
      "POST /api/v1/family/members/M2/remove": { status: 200, body: {} },
    });
    const closed = vi.fn();
    open(<MemberDialog member={MAYA as never} onClose={closed} />);
    expect(screen.getByRole("heading", { name: "Who is this?" })).toBeTruthy();
    type("Name", "Maya R");
    type("Gender", "female");
    fireEvent.click(within(screen.getByLabelText("Name").closest("form") as HTMLElement).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(closed).toHaveBeenCalledTimes(1));
    expect(sent).toEqual([{ url: "/api/v1/family/members/M2", method: "POST", body: { name: "Maya R", gender: "female" } }]);

    cleanup();
    sent.length = 0;
    open(<MemberDialog member={MAYA as never} onClose={closed} />);
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(screen.getByText("Remove Maya? Their relationships go too. People in photos linked to them stay, unlinked.")).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(closed).toHaveBeenCalledTimes(2));
    expect(sent).toEqual([{ url: "/api/v1/family/members/M2/remove", method: "POST", body: {} }]);
  });
});
