import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { startOfLocalDay } from "../../sharing/ends";
import { FamilyPerson } from "./Person";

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
type Account = Record<string, unknown>;

const library = (slug: string) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level: "owner", uploads: true, dated: 1, undated: 0, trashed: 0 });
const account = (id: string, more: Account = {}): Account => ({
  account_id: id, login: id.toLowerCase(), name: `Person ${id}`, role: "member", created: "2026-12-02T10:00:00Z", disabled: false, removed: false, grants: [], ...more,
});
const ME = account("A1", { name: "Jun", role: "administrator" });
const OTHER_ADMIN = account("A3", { name: "Mei", role: "administrator" });
const ANNA = (more: Account = {}) =>
  account("A2", { name: "Anna Lin", grants: [{ library: "family", level: "reader" }, { library: "annas", level: "owner" }], ...more });

/** The server as a table of what it answers; an answer can be a function, to change between two requests. */
function world(state: { accounts: Account[] }, routes: Record<string, Answer | (() => Answer)> = {}, viewer: Account = ME) {
  const sent: Sent[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method !== "GET") sent.push({ url, method, body: init?.body === undefined ? undefined : JSON.parse(String(init.body)) });
      const all: Record<string, Answer | (() => Answer)> = {
        "GET /api/v1/session": { body: { setup: false, no_login: false, account: { account_id: viewer["account_id"], login: viewer["login"], name: viewer["name"], role: viewer["role"] } } },
        "GET /api/v1/accounts": () => ({ body: { accounts: state.accounts } }),
        "GET /api/v1/libraries": { body: { libraries: [library("family"), library("trips"), library("annas")] } },
        "GET /api/v1/family": { body: { members: [{ member_id: "M2", name: "Anna Lin", has_account: true, account_id: "A2", gender: "female", memorial: false, relation: "parent" }], relations: [] } },
        "GET /api/v1/accounts/A2/devices": { body: { devices: [] } },
        "GET /api/v1/libraries/family/albums": { body: { albums: [] } },
        "GET /api/v1/libraries/trips/albums": { body: { albums: [] } },
        "GET /api/v1/libraries/annas/albums": { body: { albums: [] } },
        ...routes,
      };
      const route = all[`${method} ${url}`];
      if (route === undefined) return new Response(JSON.stringify({ error: `no route ${method} ${url}` }), { status: 404, statusText: "Text" });
      const answer = typeof route === "function" ? route() : route;
      return new Response(JSON.stringify(answer.body ?? {}), { status: answer.status ?? 200, statusText: "Text" });
    }),
  );
  return sent;
}

function open(id = "A2") {
  const root = createRootRoute({ component: Outlet });
  const person = createRoute({ getParentRoute: () => root, path: "/family/$accountId", component: () => <FamilyPerson accountId={id} /> });
  const stub = (path: string) => createRoute({ getParentRoute: () => root, path, component: () => null });
  const router = createRouter({
    routeTree: root.addChildren([person, stub("/family"), stub("/settings/$section"), stub("/people/$slug/$personId")]),
    history: createMemoryHistory({ initialEntries: [`/family/${id}`] }),
  });
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return client;
}

const type = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

describe("one person's page", () => {
  it("offers no reset link for a person who signs in with the sign-in service", async () => {
    const session = { setup: false, no_login: false, sign_in: { name: "Example sign-in" }, account: { account_id: "A1", login: "a1", name: "Jun", role: "administrator" } };
    world({ accounts: [ME, ANNA({ outside: true }), OTHER_ADMIN] }, { "GET /api/v1/session": { body: session } });
    open();
    expect(await screen.findByText("Signs in with Example sign-in, so there is no password here to reset.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Make a reset link" })).toBeNull();
  });

  it("changes the role, the name and the end date and sends only what changed", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, {
      "POST /api/v1/accounts/A2": () => ({ body: { account: state.accounts[1] } }),
    });
    open();
    expect(await screen.findByRole("heading", { level: 1, name: /Anna Lin/ })).toBeTruthy();
    expect(screen.getByText("Mother · Member · joined 2 December 2026")).toBeTruthy();

    type("Role", "administrator");
    fireEvent.change(await screen.findByLabelText("Your password"), { target: { value: "my own" } });
    click("Make administrator");
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/v1/accounts/A2", method: "POST", body: { role: "administrator", current: "my own" } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    click("Save");
    expect(sent).toHaveLength(1);
    type("Name", "Anna L.");
    click("Save");
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.body).toEqual({ name: "Anna L." });

    type("Account ends", "week");
    await waitFor(() => expect(sent).toHaveLength(3));
    const ends = (sent[2]!.body as { ends: string }).ends;
    expect(ends).toMatch(/^\d{4}-\d\d-\d\dT\d\d:00:00Z$/);
    expect(Date.parse(ends)).toBeGreaterThan(Date.now() + 6 * 86_400_000);

    type("Account ends", "date");
    fireEvent.change(screen.getByLabelText("Date the account ends"), { target: { value: "2099-01-05" } });
    fireEvent.click(within(screen.getByLabelText("Date the account ends").parentElement as HTMLElement).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(4));
    expect(sent[3]?.body).toEqual({ ends: startOfLocalDay("2099-01-05") });

    type("Account ends", "never");
    await waitFor(() => expect(sent).toHaveLength(5));
    expect(sent[4]?.body).toEqual({ ends: null });
  });

  it("asks before it makes an administrator, and leaves the role as it was when that is cancelled or refused", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, { "POST /api/v1/accounts/A2": { status: 403, body: { error: "the password is wrong", code: "wrong_current" } } });
    open();
    const role = (await screen.findByLabelText("Role")) as HTMLSelectElement;
    type("Role", "administrator");
    expect(await screen.findByRole("dialog", { name: "Make Anna Lin an administrator?" })).toBeTruthy();
    click("Cancel");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect([role.value, sent.length]).toEqual(["member", 0]);

    type("Role", "administrator");
    fireEvent.change(await screen.findByLabelText("Your password"), { target: { value: "not mine" } });
    click("Make administrator");
    await screen.findByText("That is not your password.");
    expect(screen.getByRole("dialog")).toBeTruthy();
    click("Cancel");
    expect(role.value).toBe("member");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps the password typed to make an administrator nowhere, whether it was right, wrong or left while it was checked", async () => {
    const secret = "my own long password";
    for (const ending of ["right", "wrong", "left"]) {
      const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
      let answered = () => {};
      const waiting = new Promise<void>((resolve) => (answered = resolve));
      world(state, {
        "POST /api/v1/accounts/A2": () =>
          ending === "wrong" ? { status: 403, body: { error: "the password is wrong", code: "wrong_current" } } : { body: { account: state.accounts[1] } },
      });
      const fetched = window.fetch;
      vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
        if (init?.method === "POST") await waiting;
        return fetched(url, init);
      });
      const client = open();
      const kept = () => JSON.stringify(client.getMutationCache().getAll().map((mutation) => mutation.state));
      await screen.findByLabelText("Role");
      type("Role", "administrator");
      fireEvent.change(await screen.findByLabelText("Your password"), { target: { value: secret } });
      click("Make administrator");
      // The cache does hold it while the request is under way: what is looked for below can be found.
      await waitFor(() => expect(kept(), ending).toContain(secret));
      if (ending === "left") click("Cancel");
      answered();
      if (ending === "wrong") await screen.findByText("That is not your password.");
      else await waitFor(() => expect(screen.queryByRole("dialog"), ending).toBeNull());
      await waitFor(() => expect(kept(), ending).not.toContain(secret));
      cleanup();
      vi.unstubAllGlobals();
    }
  });

  it("stops a grant, changes its level and shares another library", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, { "POST /api/v1/accounts/A2": () => ({ body: { account: state.accounts[1] } }) });
    open();
    await screen.findByLabelText("Access to Name family");
    expect(screen.getByText("Owner")).toBeTruthy();
    expect(screen.queryByLabelText("Access to Name annas")).toBeNull();

    type("Access to Name family", "writer");
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.body).toEqual({ grants: [{ library: "family", level: "writer" }, { library: "annas", level: "owner" }] });

    click("Stop Name family");
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.body).toEqual({ grants: [{ library: "annas", level: "owner" }] });

    type("Library to share", "trips");
    type("What they can do", "writer");
    click("Share");
    await waitFor(() => expect(sent).toHaveLength(3));
    expect(sent[2]?.body).toEqual({ grants: [{ library: "family", level: "reader" }, { library: "annas", level: "owner" }, { library: "trips", level: "writer" }] });
  });

  it("stops showing an album to the person", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, {
      "GET /api/v1/libraries/trips/albums": {
        body: {
          albums: [
            { album_id: "B1", title: "Spring", count: 3, shared: true, people: [{ account_id: "A2", name: "Anna Lin" }], groups: [] },
            { album_id: "B2", title: "Not hers", count: 1, shared: true, people: [{ account_id: "A9", name: "X" }], groups: [] },
          ],
        },
      },
      "POST /api/v1/libraries/trips/ops": { body: { seq: 1, op_id: "x", duplicate: false } },
    });
    open();
    expect(await screen.findByText("Spring")).toBeTruthy();
    expect(screen.getByText("Album in Name trips")).toBeTruthy();
    expect(screen.queryByText("Not hers")).toBeNull();
    click("Stop showing Spring");
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.url).toBe("/api/v1/libraries/trips/ops");
    expect(sent[0]?.body).toMatchObject({ op: "album.revoke", args: { album_id: "B1", account_id: "A2" } });
  });

  it("lists the person's devices and signs one out", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    let devices = [
      { device_id: "D1", name: "iPhone", created: "2026-12-02T10:00:00Z", last_used: "2026-12-13T08:00:00Z" },
      { device_id: "D2", name: "Safari", created: "2026-12-09T10:00:00Z" },
    ];
    const sent = world(state, {
      "GET /api/v1/accounts/A2/devices": () => ({ body: { devices } }),
      "POST /api/v1/accounts/A2/devices/D1/remove": () => ((devices = devices.filter((one) => one.device_id !== "D1")), { body: {} }),
    });
    open();
    expect(await screen.findByText("Added 2 December 2026 · used 13 December 2026")).toBeTruthy();
    expect(screen.getByText("Added 9 December 2026")).toBeTruthy();
    click("Sign out iPhone");
    await waitFor(() => expect(screen.queryByText("iPhone")).toBeNull());
    expect(sent).toEqual([{ url: "/api/v1/accounts/A2/devices/D1/remove", method: "POST", body: {} }]);
    expect(screen.getByText("Safari")).toBeTruthy();
    expect(screen.queryByText("No phone or app signed in.")).toBeNull();
  });

  it("turns the account off and on", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, {
      "POST /api/v1/accounts/A2": () => ({ body: { account: state.accounts[1] } }),
    });
    open();
    await screen.findByText("Nothing is removed", { exact: false });
    expect(screen.queryByRole("button", { name: "Turn on" })).toBeNull();
    state.accounts[1] = ANNA({ disabled: true });
    click("Turn off");
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.body).toEqual({ disabled: true });
    await screen.findByRole("button", { name: "Turn on" });
    expect(screen.getByText("They are turned off: they cannot sign in.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Make a reset link" }) as HTMLButtonElement).disabled).toBe(true);
    state.accounts[1] = ANNA();
    click("Turn on");
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.body).toEqual({ disabled: false });
    await screen.findByRole("button", { name: "Turn off" });
  });

  it("asks who owns a library only they owned, and does not remove without an answer", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN, account("A4", { name: "Gone", removed: true }), account("A5", { name: "Off", disabled: true })] };
    const sent = world(state, {
      "POST /api/v1/accounts/A2/remove": () => ((state.accounts[1] = ANNA({ removed: true, login: "" })), { body: { account: state.accounts[1] } }),
    });
    open();
    await screen.findByRole("button", { name: "Remove…" });
    fireEvent.click(screen.getByRole("button", { name: "Remove…" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Anna Lin?" });
    expect(within(dialog).getByText("In photos they stay a person, without an account.")).toBeTruthy();
    const select = within(dialog).getByLabelText("Who owns Name annas now") as HTMLSelectElement;
    expect(select.value).toBe("A1");
    expect(Array.from(select.options).map((option) => option.textContent)).toEqual(["Choose…", "Jun", "Mei"]);
    fireEvent.change(select, { target: { value: "" } });
    expect((within(dialog).getByRole("button", { name: "Remove Anna Lin" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(select, { target: { value: "A3" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove Anna Lin" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.body).toEqual({ new_owners: [{ library: "annas", account_id: "A3" }] });
    expect(await screen.findByText("Anna Lin was removed. Their photos stay where they are.")).toBeTruthy();
  });

  it("says why the only administrator cannot be turned off, ended, made a member or removed", async () => {
    const state = { accounts: [{ ...ME, disabled: true }, ANNA({ role: "administrator", grants: [] })] };
    world(state);
    open();
    expect(await screen.findByText("Anna Lin is the only administrator. Make someone else an administrator first.")).toBeTruthy();
    for (const label of ["Role", "Account ends"]) expect((screen.getByLabelText(label) as HTMLSelectElement).disabled).toBe(true);
    for (const name of ["Turn off", "Remove…"]) expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows the server's refusal and leaves the page as it was", async () => {
    const state = { accounts: [ME, ANNA({ role: "administrator" }), OTHER_ADMIN] };
    world(state, { "POST /api/v1/accounts/A2": { status: 409, body: { error: "that would leave no administrator" } } });
    open();
    await screen.findByLabelText("Role");
    type("Role", "member");
    expect((await screen.findByRole("alert")).textContent).toBe("that would leave no administrator");
    expect((screen.getByLabelText("Role") as HTMLSelectElement).value).toBe("administrator");
  });

  it("shows a removed person with no control", async () => {
    const state = { accounts: [ME, ANNA({ removed: true, login: "" })] };
    world(state);
    open();
    expect(await screen.findByText("Anna Lin was removed. Their photos stay where they are.")).toBeTruthy();
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(screen.queryAllByRole("combobox")).toHaveLength(0);
    expect(screen.queryAllByRole("textbox")).toHaveLength(0);
  });

  it("opens the reset link dialog", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, { "POST /api/v1/accounts/A2/reset": { status: 201, body: { token: "fr1_secret", ends: "2026-12-15T10:00:00Z" } } });
    open();
    await screen.findByRole("button", { name: "Make a reset link" });
    click("Make a reset link");
    expect(await screen.findByText("A new password for Anna Lin")).toBeTruthy();
    expect(sent).toHaveLength(0);
    type("Your password", "my own");
    click("Make the link");
    await waitFor(() => expect(sent).toEqual([{ url: "/api/v1/accounts/A2/reset", method: "POST", body: { current: "my own" } }]));
  });

  it("shows nothing to anyone but an administrator, and no turn off or remove on one's own page", async () => {
    const state = { accounts: [ME, ANNA()] };
    world(state, {}, ANNA());
    open("A1");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    cleanup();

    // Another administrator, so that only being one's own page locks what follows.
    world({ accounts: [ME, ANNA(), OTHER_ADMIN] }, {}, ME);
    open("A1");
    expect(await screen.findByText("This is you.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Turn off" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove…" })).toBeNull();
    expect((screen.getByRole("link", { name: /in your account settings/ }) as HTMLAnchorElement).getAttribute("href")).toBe("/settings/account");
    // Nor a role or an end of one's own: an administrator would take their own rights away.
    expect((screen.getByLabelText("Role") as HTMLSelectElement).disabled).toBe(true);
    expect((screen.getByLabelText("Account ends") as HTMLSelectElement).disabled).toBe(true);
  });

  it("shows what the person is to the viewer and changes it", async () => {
    const state = { accounts: [ME, ANNA(), OTHER_ADMIN] };
    const sent = world(state, { "POST /api/v1/family/relations": { body: { me: "M1", members: [], relations: [] } } });
    open();
    expect(await screen.findByText("Anna Lin is your Mother")).toBeTruthy();
    click("Change");
    type("Related to", "me");
    type("Anna Lin is your", "friend");
    fireEvent.click(within(screen.getByLabelText("Related to").closest("form") as HTMLElement).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/v1/family/relations", method: "POST", body: { kind: "friend", a: "M2", b: "me" } });
    await waitFor(() => expect(screen.queryByLabelText("Related to")).toBeNull());
  });

  it("says a person with no place in the family has none, and offers no form", async () => {
    world({ accounts: [ME, ANNA()] }, { "GET /api/v1/family": { body: { members: [], relations: [] } } });
    open();
    expect(await screen.findByText(/Anna Lin has no place in the family yet/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change" })).toBeNull();
  });

  it("lists where the person is in photos across libraries", async () => {
    const linked = (id: string, name: string, faces: number, memberId: string) => ({ person_id: id, name, faces, member: { member_id: memberId, name: "Anna Lin", has_account: true } });
    world({ accounts: [ME, ANNA(), OTHER_ADMIN] }, {
      "GET /api/v1/libraries/family/faces": { body: { enabled: true, model: "sface", models: [], progress: { done: 1, total: 1, running: false }, counts: { people: 2, suggestions: 0, groups: 0, few: 0, skipped: 0, unmatched: 0 } } },
      "GET /api/v1/libraries/family/people": { body: { people: [linked("P1", "Mum", 412, "M2"), linked("P2", "Other", 5, "M7")], more: false } },
      "GET /api/v1/libraries/trips/faces": { body: { enabled: true, model: "sface", models: [], progress: { done: 1, total: 1, running: false }, counts: { people: 1, suggestions: 0, groups: 0, few: 0, skipped: 0, unmatched: 0 } } },
      "GET /api/v1/libraries/trips/people": { body: { people: [linked("P3", "Anna on trips", 1, "M2")], more: false } },
    });
    open();
    const section = (await screen.findByRole("heading", { name: "In photos" })).closest("section") as HTMLElement;
    expect(await within(section).findByText("Name family · 412 photos")).toBeTruthy();
    expect(within(section).getByText("Name trips · 1 photo")).toBeTruthy();
    expect(within(section).queryByText("Other")).toBeNull();
    expect(within(section).queryByText("Not found in photos yet.")).toBeNull();
    const links = within(section).getAllByRole("link", { name: "Open" });
    expect(links.map((link) => link.getAttribute("href"))).toEqual(["/people/family/P1", "/people/trips/P3"]);
  });

  it("says the person is not found in photos when no library has them", async () => {
    world({ accounts: [ME, ANNA(), OTHER_ADMIN] });
    open();
    const section = (await screen.findByRole("heading", { name: "In photos" })).closest("section") as HTMLElement;
    expect(await within(section).findByText("Not found in photos yet.")).toBeTruthy();
  });
});
