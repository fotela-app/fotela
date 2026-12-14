import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import type { NamedPerson } from "../api/shapes";
import { LinkMember } from "./LinkMember";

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

const member = (id: string, name: string, more: Record<string, unknown> = {}) => ({ member_id: id, name, has_account: false, memorial: false, rename_self: false, has_picture: false, ...more });
const MEMBERS = [member("M1", "Anna Lin", { has_account: true, relation: "parent", gender: "female" }), member("M2", "Uncle Bo", { relation: "aunt_uncle", gender: "male" })];
const PERSON: NamedPerson = { person_id: "P1", name: "Mum", faces: 3 };

type Sent = { url: string; body: Record<string, unknown> };

/** The family, and what the ops route and the member route answer. */
function world(answers: { ops?: { status: number; body: unknown } } = {}) {
  const sent: Sent[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && url === "/api/v1/family") return new Response(JSON.stringify({ members: MEMBERS, relations: [] }), { status: 200 });
      sent.push({ url, body: JSON.parse(String(init?.body)) });
      if (url === "/api/v1/family/members") return new Response(JSON.stringify({ member: member("M9", String((sent.at(-1)!.body as { name: string }).name)) }), { status: 200 });
      if (url === "/api/v1/libraries/family/ops") {
        const answer = answers.ops ?? { status: 200, body: { seq: 1, op_id: "x", duplicate: false } };
        return new Response(JSON.stringify(answer.body), { status: answer.status });
      }
      return new Response(JSON.stringify({ error: "none" }), { status: 404 });
    }),
  );
  return sent;
}

function open(onClose = vi.fn(), person: NamedPerson = PERSON) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <LinkMember slug="family" person={person} onClose={onClose} />
    </QueryClientProvider>,
  );
  return onClose;
}

describe("linking a person to someone in Family & friends", () => {
  it("links a person to a member of the family", async () => {
    const sent = world();
    const onClose = open(vi.fn(), { ...PERSON, member: { member_id: "M2", name: "Uncle Bo", has_account: false } });
    expect(screen.getByRole("dialog", { hidden: true }).getAttribute("aria-label")).toBe("Who is Mum?");
    const anna = await screen.findByRole("button", { name: /Anna Lin/ });
    expect(anna.textContent).toContain("Mother");
    const bo = screen.getByRole("button", { name: /Uncle Bo/ });
    expect(bo.textContent).toContain("No account");
    expect(bo.getAttribute("aria-current")).toBe("true");
    fireEvent.change(screen.getByLabelText("Find someone"), { target: { value: "anna" } });
    expect(screen.queryByRole("button", { name: /Uncle Bo/ })).toBeNull();
    fireEvent.click(anna);
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sent).toHaveLength(1);
    expect(sent[0]).toMatchObject({ url: "/api/v1/libraries/family/ops", body: { op: "person.link", args: { person_id: "P1", member_id: "M1" } } });
  });

  it("makes someone new and links to them", async () => {
    const sent = world();
    const onClose = open();
    await screen.findByRole("button", { name: /Anna Lin/ });
    fireEvent.change(screen.getByLabelText("Find someone"), { target: { value: "Neighbour Cho" } });
    fireEvent.click(screen.getByRole("button", { name: "Someone new: Neighbour Cho" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sent.map((one) => one.url)).toEqual(["/api/v1/family/members", "/api/v1/libraries/family/ops"]);
    expect(sent[0]?.body).toEqual({ name: "Neighbour Cho" });
    expect(sent[1]?.body).toMatchObject({ op: "person.link", args: { person_id: "P1", member_id: "M9" } });
  });

  it("offers no new member for a name the family already has", async () => {
    world();
    open();
    await screen.findByRole("button", { name: /Anna Lin/ });
    fireEvent.change(screen.getByLabelText("Find someone"), { target: { value: "anna lin" } });
    expect(screen.queryByRole("button", { name: /Someone new/ })).toBeNull();
  });

  it("shows the server's refusal", async () => {
    world({ ops: { status: 403, body: { error: "You may not organise this library." } } });
    const onClose = open();
    fireEvent.click(await screen.findByRole("button", { name: /Anna Lin/ }));
    const dialog = screen.getByRole("dialog", { hidden: true });
    expect(await within(dialog).findByRole("alert")).toBeTruthy();
    expect(within(dialog).getByText("You may not organise this library.")).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
  });
});
