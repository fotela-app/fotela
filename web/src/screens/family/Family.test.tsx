import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { admin, member as memberAccount, openAt } from "../console/world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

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

afterAll(() => vi.useRealTimers());

const account = (id: string, name: string, more: Record<string, unknown> = {}) => ({
  account_id: id, login: id.toLowerCase(), name, role: "member", created: "2026-01-01T00:00:00Z", disabled: false, removed: false,
  grants: [{ library: "family", level: "reader" }], ...more,
});
const person = (id: string, name: string, more: Record<string, unknown> = {}) => ({ member_id: id, name, has_account: false, memorial: false, ...more });
const family = (members: unknown[], me?: string) => ({ body: { ...(me ? { me } : {}), members, relations: [] } });

const asAdmin = (accounts: unknown[], members: unknown[] = [], invitations: unknown[] = []) =>
  openAt("/family", {
    "GET /api/v1/accounts": { body: { accounts } },
    "GET /api/v1/invitations": { body: { invitations } },
    "GET /api/v1/family": family(members, "M1"),
  });

const row = async (name: string) => (await screen.findByRole("link", { name })).closest("li")!;

describe("the Family & friends list", () => {
  it("shows an ordinary account with no state", async () => {
    asAdmin([account("A1", "Anna", { role: "administrator", grants: [] }), account("A2", "Ben Hart")]);
    const li = await row("Ben Hart");
    expect(li.textContent).toContain("Name family, can view");
    expect(li.querySelector(".rounded-full.bg-tint.text-tint-ink.px-2")).toBeNull();
    expect(li.textContent).not.toMatch(/Turned off|Removed|Ends|Invited/);
    expect((await row("Anna")).textContent).toContain("(you)");
  });

  it("shows an invitation as invited with when it ends, and opens it again", async () => {
    const invitation = { link_id: "L1", name: "Cleo", role: "member", created: "2026-12-01T00:00:00Z", ends: "2026-12-20T00:00:00Z", state: "live", grants: [], groups: [], own_library: false };
    const world = asAdmin([admin], [], [invitation, { ...invitation, link_id: "L2", name: "Used", state: "used" }]);
    world.world.routes["GET /api/v1/invitations/L1"] = { body: { invitation, token: "tok" } };
    const button = await screen.findByRole("button", { name: /Cleo/ });
    expect(button.textContent).toContain("Invited · until");
    expect(screen.queryByText("Used")).toBeNull();
    fireEvent.click(button);
    expect(await screen.findByRole("heading", { name: "Cleo's invitation" })).toBeTruthy();
  });

  it("shows an end date, a turned-off account and a removed one", async () => {
    asAdmin([
      account("A2", "Future Fred", { ends: "2999-01-01T00:00:00Z" }),
      account("A3", "Past Pat", { ends: "2020-01-01T00:00:00Z" }),
      account("A4", "Off Olga", { disabled: true }),
      account("A5", "Gone Gus", { removed: true }),
    ]);
    expect((await row("Future Fred")).textContent).toContain("Ends ");
    expect((await row("Past Pat")).textContent).toContain("Turned off");
    expect((await row("Off Olga")).textContent).toContain("Turned off");
    expect((await row("Gone Gus")).textContent).toContain("Removed");
  });

  it("says who each person is to the viewer from the family", async () => {
    asAdmin([account("A2", "Mum Smith")], [person("M2", "Mum Smith", { has_account: true, account_id: "A2", relation: "parent", gender: "female" })]);
    expect((await row("Mum Smith")).textContent).toContain("Mother");
  });

  it("lists people in photos without an account below", async () => {
    asAdmin([account("A2", "Ben Hart")], [person("M3", "Grandpa Joe", { relation: "grandparent", gender: "male", memorial: true })]);
    expect(await screen.findByRole("heading", { name: "In your photos, without an account" })).toBeTruthy();
    expect(screen.getByText("They can still be family.")).toBeTruthy();
    const li = screen.getByText("Grandpa Joe").closest("li")!;
    expect(li.textContent).toContain("Grandfather");
    expect(li.textContent).toContain("In memory");
    expect(within(li).queryByRole("link")).toBeNull();
  });

  it("shows a member the people they are connected to and no control", async () => {
    openAt(
      "/family",
      {
        "GET /api/v1/family": family(
          [
            person("M1", "Me Myself", { has_account: true, account_id: "A1" }),
            person("M2", "Mum Smith", { has_account: true, account_id: "A2", relation: "parent", gender: "female" }),
            person("M3", "Pal Nox"),
          ],
          "M1",
        ),
      },
      { account: memberAccount },
    );
    const li = (await screen.findByText("Mum Smith")).closest("li")!;
    expect(li.textContent).toContain("Mother");
    expect(screen.queryByText("Me Myself")).toBeNull();
    expect(screen.getByText("Pal Nox")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Invite someone" })).toBeNull();
    expect(within(screen.getByRole("main")).queryByRole("link")).toBeNull();
    expect(li.textContent).not.toMatch(/Turned off|Removed|Ends|Invited/);
  });

  it("tells a member with nobody connected how that changes", async () => {
    openAt("/family", { "GET /api/v1/family": family([person("M1", "Me", { has_account: true, account_id: "A1" })], "M1") }, { account: memberAccount });
    expect(await screen.findByText(/Nobody is connected to you yet/)).toBeTruthy();
  });

  it("opens the invite dialog", async () => {
    asAdmin([admin]);
    fireEvent.click(await screen.findByRole("button", { name: "Invite someone" }));
    await waitFor(() => expect(screen.getAllByText("Invite someone").length).toBeGreaterThan(1));
  });

  it("filters the list by a group and counts each", async () => {
    const world = asAdmin([account("A1", "Anna", { role: "administrator", grants: [] }), account("A2", "Ben Hart"), account("A3", "Cy Dunn")], [person("M3", "Grandpa Joe")]);
    world.world.routes["GET /api/v1/groups"] = { body: { groups: [{ group_id: "G1", name: "Cousins", members: [{ account_id: "A2", name: "Ben Hart" }] }] } };
    const everyone = await screen.findByRole("button", { name: "Everyone 4" });
    expect(everyone.getAttribute("aria-pressed")).toBe("true");
    const cousins = screen.getByRole("button", { name: "Cousins 1" });
    fireEvent.click(cousins);
    expect(cousins.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText("Ben Hart")).toBeTruthy();
    expect(screen.queryByText("Cy Dunn")).toBeNull();
    expect(screen.queryByText("Grandpa Joe")).toBeNull();
    expect(screen.getByText(/Share a library or an album with Cousins/)).toBeTruthy();
    fireEvent.click(everyone);
    expect(screen.getByText("Cy Dunn")).toBeTruthy();
  });

  it("filters a member's list by a group", async () => {
    openAt(
      "/family",
      {
        "GET /api/v1/family": family([person("M1", "Me Myself", { has_account: true, account_id: "A1" }), person("M2", "Mum Smith", { has_account: true, account_id: "A2" }), person("M4", "Dad Smith", { has_account: true, account_id: "A4" })], "M1"),
        "GET /api/v1/groups": { body: { groups: [{ group_id: "G1", name: "Cousins", members: [{ account_id: "A4", name: "Dad Smith" }] }] } },
      },
      { account: memberAccount },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Cousins 1" }));
    expect(screen.getByText("Dad Smith")).toBeTruthy();
    expect(screen.queryByText("Mum Smith")).toBeNull();
  });

  it("offers New group and Edit the group only to an administrator", async () => {
    const groups = { body: { groups: [{ group_id: "G1", name: "Cousins", members: [] }] } };
    const world = asAdmin([admin]);
    world.world.routes["GET /api/v1/groups"] = groups;
    fireEvent.click(await screen.findByRole("button", { name: "Cousins 0" }));
    expect(screen.getByRole("button", { name: "New group" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Edit the group" })).toBeTruthy();
    cleanup();
    openAt("/family", { "GET /api/v1/family": family([person("M1", "Me", { has_account: true, account_id: "A1" })], "M1"), "GET /api/v1/groups": groups }, { account: memberAccount });
    fireEvent.click(await screen.findByRole("button", { name: "Cousins 0" }));
    expect(screen.queryByRole("button", { name: "New group" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit the group" })).toBeNull();
  });

  it("shows a member only the people they are connected to", async () => {
    openAt(
      "/family",
      {
        "GET /api/v1/family": family(
          [
            person("M1", "Me Myself", { has_account: true, account_id: "A1" }),
            person("M2", "Mum Smith", { has_account: true, account_id: "A2", relation: "parent", gender: "female" }),
            person("M4", "Dad Smith", { has_account: true, account_id: "A4", relation: "parent", gender: "male" }),
            person("M3", "Pal Nox", { relation: "friend" }),
          ],
          "M1",
        ),
      },
      { account: memberAccount },
    );
    await screen.findByText("Mum Smith");
    const list = screen.getAllByRole("list")[0]!;
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["MSMum SmithMother", "DSDad SmithFather"]);
    expect(screen.queryByText("Me Myself")).toBeNull();
    expect(within(screen.getByRole("button", { name: /Pal Nox/ })).getByText("Friend")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add someone without an account" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Invite someone" })).toBeNull();
  });

  it("opens a person without an account as a dialog", async () => {
    asAdmin([admin], [person("M3", "Grandpa Joe")]);
    fireEvent.click(await screen.findByRole("button", { name: /Grandpa Joe/ }));
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Grandpa Joe");
  });
});
