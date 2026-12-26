import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { createQueryClient } from "../../api/queries";
import { startOfLocalDay } from "../../sharing/ends";
import { InvitationPanel } from "./InvitationPanel";
import { serverState } from "../console/world.test-helper";
import { InviteDialog } from "./InviteDialog";
import { LinkBox } from "./LinkBox";
import { ResetLinkDialog } from "./ResetLinkDialog";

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
  localStorage.clear();
  sessionStorage.clear();
});

type Answer = { status?: number; body?: unknown };
type Sent = { url: string; method: string; body: unknown };

const library = (slug: string) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level: "owner", uploads: true, dated: 1, undated: 0, trashed: 0 });
const invitation = (more: Record<string, unknown> = {}) => ({
  link_id: "I1", name: "Maya", role: "member", created: "2026-12-14T10:00:00Z", ends: "2026-12-21T10:00:00Z", state: "live",
  grants: [], groups: [], own_library: true, ...more,
});
const TOKEN = "fi1_secrettoken";

function world(routes: Record<string, Answer> = {}) {
  const sent: Sent[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method !== "GET") sent.push({ url, method, body: init?.body === undefined ? undefined : JSON.parse(String(init.body)) });
      const all: Record<string, Answer> = {
        "GET /api/v1/libraries": { body: { libraries: [library("family"), library("trips")] } },
        "GET /api/v1/session": { body: { setup: true, no_login: false, account: { account_id: "A1", login: "jun", name: "Jun", role: "administrator" } } },
        ...routes,
      };
      const route = all[`${method} ${url}`];
      if (route === undefined) return new Response(JSON.stringify({ error: `no route ${method} ${url}` }), { status: 404, statusText: "Text" });
      return new Response(JSON.stringify(route.body ?? {}), { status: route.status ?? 200, statusText: "Text" });
    }),
  );
  return sent;
}

function open(ui: React.ReactElement, client: QueryClient = createQueryClient()) {
  render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
  return client;
}

const type = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const make = () => fireEvent.click(screen.getByRole("button", { name: "Make the invitation" }));
const OWN = "my own long password";
const ownField = async () => (await screen.findByLabelText("Your password")) as HTMLInputElement;
const wrongOwn = { status: 403, body: { error: "the password is wrong", code: "wrong_current" } };
/** Everything the page keeps of its requests: what they were sent with, and what came back. */
const kept = (client: QueryClient) =>
  JSON.stringify([client.getQueryCache().getAll().map((query) => [query.queryKey, query.state]), client.getMutationCache().getAll().map((mutation) => mutation.state)]);
const settle = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 20))));

describe("inviting someone", () => {
  it("makes an invitation and shows its link and a QR code of the same link", async () => {
    const sent = world({ "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } } });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    make();
    const link = (await screen.findByLabelText("The link")) as HTMLInputElement;
    expect(link.value).toBe(`${window.location.origin}/join#${TOKEN}`);
    expect(sent).toEqual([{ url: "/api/v1/invitations", method: "POST", body: { name: "Maya", role: "member", own_library: true } }]);
    expect(screen.getByRole("img", { name: "QR code of the invitation" })).toBeTruthy();
    expect(screen.getByText("Maya's invitation is ready")).toBeTruthy();
  });

  it("promises no library of their own where libraries are fixed", async () => {
    const sent = world({
      "POST /api/v1/invitations": { status: 201, body: { invitation: invitation({ own_library: false }), token: TOKEN } },
      "GET /api/admin/server": { body: serverState({ fixed: ["libraries"] }) },
    });
    open(<InviteDialog onClose={() => {}} />);
    await waitFor(() => expect(screen.queryByLabelText(/library of their own|own library/i)).toBeNull());
    type("Name", "Maya");
    make();
    await screen.findByLabelText("The link");
    expect(sent[0]!.body).toEqual({ name: "Maya", role: "member", own_library: false });
  });

  it("puts the person in the groups ticked", async () => {
    const sent = world({
      "GET /api/v1/groups": { body: { groups: [{ group_id: "G1", name: "Cousins", members: [] }, { group_id: "G2", name: "Friends", members: [] }] } },
      "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } },
    });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    fireEvent.click(await screen.findByRole("checkbox", { name: "Cousins" }));
    make();
    await screen.findByLabelText("The link");
    expect(sent[0]!.body).toEqual({ name: "Maya", role: "member", own_library: true, groups: ["G1"] });
  });

  it("ticks a library of their own when the dialog opens", () => {
    world();
    open(<InviteDialog onClose={() => {}} />);
    expect((screen.getByLabelText("A library of their own, for their phone's photos") as HTMLInputElement).checked).toBe(true);
  });

  it("sends the libraries ticked with their level, and none for an administrator", async () => {
    const sent = world({ "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } } });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    fireEvent.click(await screen.findByLabelText("Name family"));
    fireEvent.click(screen.getByLabelText("Name trips"));
    fireEvent.change(screen.getByLabelText("Access to Name trips"), { target: { value: "writer" } });
    fireEvent.click(screen.getByLabelText("A library of their own, for their phone's photos"));
    make();
    await screen.findByLabelText("The link");
    expect(sent[0]?.body).toEqual({
      name: "Maya",
      role: "member",
      own_library: false,
      grants: [
        { library: "family", level: "reader" },
        { library: "trips", level: "writer" },
      ],
    });
    cleanup();

    const again = world({ "POST /api/v1/invitations": { status: 201, body: { invitation: invitation({ role: "administrator" }), token: TOKEN } } });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    fireEvent.click(await screen.findByLabelText("Name family"));
    type("Role", "administrator");
    expect(screen.getByText("Administrators see every library.")).toBeTruthy();
    await ownField();
    type("Your password", OWN);
    make();
    await screen.findByLabelText("The link");
    expect(again[0]?.body).toEqual({ name: "Maya", role: "administrator", own_library: true, current: OWN });
  });

  it("asks for one's own password only for an administrator, and says that link is shown once", async () => {
    const routes: Record<string, Answer> = { "POST /api/v1/invitations": wrongOwn };
    const sent = world(routes);
    const client = open(<InviteDialog onClose={() => {}} />);
    await screen.findByLabelText("Name family");
    type("Name", "Maya");
    expect(screen.queryByLabelText("Your password")).toBeNull();
    type("Role", "administrator");
    const own = await ownField();
    make();
    expect(screen.getByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);

    type("Your password", "not it at all");
    make();
    await screen.findByText("That is not your password.");
    expect([own.value, own.getAttribute("aria-invalid"), document.activeElement === own]).toEqual(["", "true", true]);
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Maya");
    expect(screen.queryByRole("alert")).toBeNull();
    await settle();
    expect(kept(client)).not.toContain("not it at all");

    cleanup();
    world({ "POST /api/v1/invitations": { status: 201, body: { invitation: invitation({ role: "administrator" }), token: TOKEN } } });
    const again = open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    type("Role", "administrator");
    await ownField();
    type("Your password", OWN);
    make();
    await screen.findByLabelText("The link");
    expect(screen.getByText("This link is shown only now: it cannot be shown again.")).toBeTruthy();
    // The link is still on the screen; the password is already gone.
    await settle();
    expect(kept(again)).not.toContain(OWN);
  });

  it("sends a person who has no password to sign in again, and then asks for nothing", async () => {
    const outside = { setup: true, no_login: false, sign_in: { name: "Example sign-in" }, account: { account_id: "A1", login: "jun", name: "Jun", role: "administrator", outside: true } };
    window.history.replaceState(null, "", "/family/A2");
    const routes: Record<string, Answer> = {
      "GET /api/v1/session": { body: outside },
      "POST /api/v1/invitations": { status: 201, body: { invitation: invitation({ role: "administrator" }), token: TOKEN } },
      "POST /api/v1/accounts/A2/reset": { status: 201, body: { token: "fr1_t", ends: "2026-12-26T10:00:00Z" } },
    };
    const sent = world(routes);
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    type("Role", "administrator");
    const link = await screen.findByRole("link", { name: "Sign in again with Example sign-in" });
    expect(link.getAttribute("href")).toBe("/sign-in/start?again=1&to=family");
    expect(screen.queryByLabelText("Your password")).toBeNull();
    make();
    expect(await screen.findByText("Sign in again with Example sign-in first.")).toBeTruthy();
    expect(sent).toEqual([]);
    cleanup();

    routes["GET /api/v1/session"] = { body: { ...outside, confirmed_s: 280 } };
    const after = world(routes);
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    type("Role", "administrator");
    await screen.findByText("You have just signed in again with Example sign-in. Go on.");
    make();
    await screen.findByLabelText("The link");
    expect(after[0]?.body).toEqual({ name: "Maya", role: "administrator", own_library: true });
    cleanup();

    open(<ResetLinkDialog accountId="A2" name="Maya" onClose={() => {}} />);
    await screen.findByText("You have just signed in again with Example sign-in. Go on.");
    fireEvent.click(screen.getByRole("button", { name: "Make the link" }));
    await screen.findByLabelText("The link");
    expect(after[1]?.body).toEqual({});
    window.history.replaceState(null, "", "/");
  });

  it("shows a refusal that is not about the password in the server's words", async () => {
    world({ "POST /api/v1/invitations": { status: 403, body: { error: "not allowed", code: "not_allowed" } } });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    type("Role", "administrator");
    const own = await ownField();
    type("Your password", OWN);
    make();
    expect((await screen.findByRole("alert")).textContent).toBe("not allowed");
    expect(screen.queryByText("That is not your password.")).toBeNull();
    expect(own.value).toBe(OWN);
  });

  it("invites someone as the viewer's partner, making the viewer's member first", async () => {
    const sent = world({
      "GET /api/v1/family": { body: { members: [], relations: [] } },
      "POST /api/v1/family/me": { body: { me: "M7", members: [{ member_id: "M7", name: "Jun", has_account: true, account_id: "A1", memorial: false, rename_self: false, has_picture: false }], relations: [] } },
      "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } },
    });
    open(<InviteDialog onClose={() => {}} />);
    // "You" is offered once the session says there is an account.
    await screen.findByRole("option", { name: "You" });
    type("Name", "Maya");
    type("They are", "partner");
    make();
    await screen.findByLabelText("The link");
    expect(sent.map((one) => one.url)).toEqual(["/api/v1/family/me", "/api/v1/invitations"]);
    expect(sent[1]!.body).toEqual({ name: "Maya", role: "member", own_library: true, relation: { kind: "partner", of: "M7" } });
    cleanup();

    const again = world({
      "GET /api/v1/family": { body: { me: "M7", members: [{ member_id: "M7", name: "Jun", has_account: true, account_id: "A1", memorial: false, rename_self: false, has_picture: false }, { member_id: "M8", name: "Ben", has_account: false, memorial: false, rename_self: false, has_picture: false }], relations: [] } },
      "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } },
    });
    open(<InviteDialog onClose={() => {}} />);
    await screen.findByRole("option", { name: "You" });
    type("Name", "Maya");
    type("They are", "friend");
    await screen.findByRole("option", { name: "Ben" });
    type("of", "M8");
    make();
    await screen.findByLabelText("The link");
    expect(again).toHaveLength(1);
    expect(again[0]!.body).toEqual({ name: "Maya", role: "member", own_library: true, relation: { kind: "friend", of: "M8" } });
  });

  it("sends an end on a date as that day at the browser's midnight", async () => {
    const sent = world({ "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } } });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    type("Account ends", "date");
    fireEvent.change(screen.getByLabelText("Date the account ends"), { target: { value: "2099-01-05" } });
    make();
    await screen.findByLabelText("The link");
    expect(sent[0]?.body).toEqual({ name: "Maya", role: "member", own_library: true, account_ends: startOfLocalDay("2099-01-05") });
  });

  it("keeps the form and says why when the server refuses", async () => {
    world({ "POST /api/v1/invitations": { status: 400, body: { error: "the name is too long", code: "x" } } });
    open(<InviteDialog onClose={() => {}} />);
    type("Name", "Maya");
    make();
    expect((await screen.findByRole("alert")).textContent).toBe("the name is too long");
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Maya");
  });

  it("leaves no token in the query cache, the address or either storage once closed", async () => {
    world({ "POST /api/v1/invitations": { status: 201, body: { invitation: invitation(), token: TOKEN } } });
    const client = open(<Closing />);
    type("Name", "Maya");
    make();
    await screen.findByLabelText("The link");
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(screen.queryByLabelText("The link")).toBeNull();
    const queries = client.getQueryCache().getAll().map((query) => JSON.stringify(query.state.data ?? null));
    const mutations = client.getMutationCache().getAll().map((mutation) => JSON.stringify(mutation.state.data ?? null));
    for (const text of [...queries, ...mutations, window.location.href, JSON.stringify({ ...localStorage }), JSON.stringify({ ...sessionStorage })]) {
      expect(text).not.toContain("fi1_");
    }
  });
});

function Closing() {
  const [shown, setShown] = useState(true);
  return shown ? <InviteDialog onClose={() => setShown(false)} /> : null;
}

describe("an invitation shown again", () => {
  it("shows a live invitation again and takes it back", async () => {
    const sent = world({
      "GET /api/v1/invitations/I1": { body: { invitation: invitation(), token: TOKEN } },
      "POST /api/v1/invitations/I1/remove": { body: { invitation: invitation({ state: "withdrawn" }) } },
    });
    const onClose = vi.fn();
    open(<InvitationPanel linkId="I1" onClose={onClose} />);
    expect(((await screen.findByLabelText("The link")) as HTMLInputElement).value).toBe(`${window.location.origin}/join#${TOKEN}`);
    fireEvent.click(screen.getByRole("button", { name: "Take it back" }));
    expect(screen.getByText("Take back the invitation for Maya? The link stops working.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Take it back" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sent).toEqual([{ url: "/api/v1/invitations/I1/remove", method: "POST", body: {} }]);
  });

  it("says an administrator's link was shown once, and takes the invitation back", async () => {
    const sent = world({
      "GET /api/v1/invitations/I1": { body: { invitation: invitation({ role: "administrator" }) } },
      "POST /api/v1/invitations/I1/remove": { body: { invitation: invitation({ role: "administrator", state: "withdrawn" }) } },
    });
    const onClose = vi.fn();
    open(<InvitationPanel linkId="I1" onClose={onClose} />);
    await screen.findByText(/^The link of an invitation for an administrator is shown once/);
    expect(screen.queryByText("This invitation no longer works.")).toBeNull();
    expect(screen.queryByLabelText("The link")).toBeNull();
    expect(screen.queryByRole("img")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Take it back" }));
    fireEvent.click(screen.getByRole("button", { name: "Take it back" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(sent).toEqual([{ url: "/api/v1/invitations/I1/remove", method: "POST", body: {} }]);
  });

  it("says an invitation that is no longer live does not work", async () => {
    world({ "GET /api/v1/invitations/I1": { body: { invitation: invitation({ state: "used" }) } } });
    open(<InvitationPanel linkId="I1" onClose={() => {}} />);
    expect(await screen.findByText("This invitation no longer works.")).toBeTruthy();
    expect(screen.queryByLabelText("The link")).toBeNull();
  });
});

describe("a reset link", () => {
  const makeLink = () => fireEvent.click(screen.getByRole("button", { name: "Make the link" }));
  const made = { status: 201, body: { token: "fr1_abc", ends: "2026-12-15T10:00:00Z" } };

  it("makes a reset link with one's own password, once, and says it cannot be shown again", async () => {
    const sent = world({ "POST /api/v1/accounts/A2/reset": made });
    const client = open(<ResetLinkDialog accountId="A2" name="Maya" onClose={() => {}} />);
    await ownField();
    makeLink();
    expect(screen.getByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    type("Your password", OWN);
    makeLink();
    expect(((await screen.findByLabelText("The link")) as HTMLInputElement).value).toBe(`${window.location.origin}/reset#fr1_abc`);
    expect(screen.getByText("This link is shown only now: it cannot be shown again.")).toBeTruthy();
    expect(sent).toEqual([{ url: "/api/v1/accounts/A2/reset", method: "POST", body: { current: OWN } }]);
    await settle();
    expect(kept(client)).not.toContain(OWN);
  });

  it("says a wrong password at the field, and makes nothing", async () => {
    world({ "POST /api/v1/accounts/A2/reset": wrongOwn });
    open(<ResetLinkDialog accountId="A2" name="Maya" onClose={() => {}} />);
    const own = await ownField();
    type("Your password", "not it at all");
    makeLink();
    await screen.findByText("That is not your password.");
    expect([own.value, document.activeElement === own]).toEqual(["", true]);
    expect(screen.queryByLabelText("The link")).toBeNull();
  });

  it("asks for no password where there is none: under --no-login", async () => {
    const sent = world({ "GET /api/v1/session": { body: { setup: false, no_login: true } }, "POST /api/v1/accounts/A2/reset": made });
    open(<ResetLinkDialog accountId="A2" name="Maya" onClose={() => {}} />);
    await settle();
    expect(screen.queryByLabelText("Your password")).toBeNull();
    makeLink();
    await screen.findByLabelText("The link");
    expect(sent).toEqual([{ url: "/api/v1/accounts/A2/reset", method: "POST", body: {} }]);
  });
});

describe("the link box", () => {
  it("copies the link, and selects it when the clipboard refuses", async () => {
    const writeText = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("no"));
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    render(<LinkBox link="http://x/join#fi1_a" />);
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
    expect(writeText).toHaveBeenCalledWith("http://x/join#fi1_a");
    expect(screen.queryByRole("status")).toBeNull();
    cleanup();

    render(<LinkBox link="http://x/join#fi1_a" />);
    const input = screen.getByLabelText("The link") as HTMLInputElement;
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect((await screen.findByRole("status")).textContent).toBe("Select the link and copy it.");
    expect(document.activeElement).toBe(input);
  });
});
