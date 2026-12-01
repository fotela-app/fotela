import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import type { ManagedAccount } from "../api/shapes";
import { createAppRouter } from "../router";
import { accountChange } from "./accountChange";

vi.mock("../screens/Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../screens/SetUpDialog", () => ({ SetUpDialog: () => <p>set up dialog</p> }));
vi.mock("../screens/Account", () => ({ Account: () => <main>account screen</main> }));
vi.mock("../screens/Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));
vi.mock("../screens/Viewer", () => ({ Viewer: () => <p>viewer</p> }));

const held = (over: Partial<ManagedAccount> = {}): ManagedAccount => ({
  account_id: "A2",
  login: "bob",
  name: "Bob",
  role: "member",
  created: "2026-01-01T00:00:00Z",
  disabled: false,
  grants: [],
  ...over,
});
const levels = (l: Record<string, string> = {}) => ({ name: "Bob", role: "member", disabled: false, password: "", levels: l });

describe("what an account change sends", () => {
  it("is nothing when nothing differs", () => {
    expect(accountChange(held(), levels(), false)).toBeNull();
    expect(accountChange(held({ grants: [{ library: "family", level: "reader" }] }), levels({ family: "reader", trips: "" }), false)).toBeNull();
  });
  it("sends the name trimmed, alone", () => {
    expect(accountChange(held(), { ...levels(), name: "  Robert " }, false)).toEqual({ name: "Robert" });
  });
  it("sends the role alone", () => {
    expect(accountChange(held(), { ...levels(), role: "administrator" }, false)).toEqual({ role: "administrator" });
  });
  it("sends disabled alone", () => {
    expect(accountChange(held(), { ...levels(), disabled: true }, false)).toEqual({ disabled: true });
  });
  it("sends a password only when it is not empty", () => {
    expect(accountChange(held(), { ...levels(), password: "long enough" }, false)).toEqual({ password: "long enough" });
  });
  it("sends the whole list of grants when one level differs", () => {
    const a = held({ grants: [{ library: "family", level: "owner" }] });
    expect(accountChange(a, levels({ family: "owner", trips: "writer" }), false)).toEqual({
      grants: [
        { library: "family", level: "owner" },
        { library: "trips", level: "writer" },
      ],
    });
  });
  it("leaves a removed level out of the list", () => {
    const a = held({ grants: [{ library: "family", level: "owner" }, { library: "trips", level: "reader" }] });
    expect(accountChange(a, levels({ family: "", trips: "reader" }), false)).toEqual({ grants: [{ library: "trips", level: "reader" }] });
    expect(accountChange(a, levels({ family: "", trips: "" }), false)).toEqual({ grants: [] });
  });
  it("never sends one's own role or disabled", () => {
    expect(accountChange(held(), { ...levels(), role: "administrator", disabled: true }, true)).toBeNull();
  });
  it("never sends grants of an administrator", () => {
    expect(accountChange(held({ role: "administrator" }), { ...levels({ family: "owner" }), role: "administrator" }, false)).toBeNull();
  });
  it("keeps a held grant on a library that is not shown", () => {
    const a = held({ grants: [{ library: "gone", level: "writer" }] });
    expect(accountChange(a, levels({ family: "reader" }), false)).toEqual({
      grants: [
        { library: "gone", level: "writer" },
        { library: "family", level: "reader" },
      ],
    });
  });
});

const lib = (slug: string) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level: "owner", uploads: true, dated: 1, undated: 0, trashed: 0 });
const me = { account_id: "A1", login: "anna", name: "Anna", role: "administrator" };

type Sent = { url: string; method: string; body: unknown };

function open(opts: { accounts?: ManagedAccount[]; listStatus?: number; refuse?: boolean; wide?: boolean } = {}) {
  const sent: Sent[] = [];
  const accounts = opts.accounts ?? [
    held({ account_id: "A1", login: "anna", name: "Anna", role: "administrator" }),
    held({ grants: [{ library: "family", level: "writer" }, { library: "old", level: "reader" }] }),
    held({ account_id: "A3", login: "cy", name: "Cy", disabled: true }),
    held({ account_id: "A4", login: "di", name: "Di" }),
  ];
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: opts.wide ?? true, media: query, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, statusText: "Text" });
      const method = init?.method ?? "GET";
      if (method !== "GET") {
        sent.push({ url, method, body: JSON.parse(String(init?.body)) });
        if (opts.refuse) return json({ error: "That login is taken." }, 409);
        return json({ account: accounts[1] });
      }
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: me });
      if (url === "/api/v1/libraries") return json({ libraries: [lib("family"), lib("trips")] });
      if (url === "/api/accounts") return opts.listStatus ? json({ error: "no" }, opts.listStatus) : json({ accounts });
      return json({ error: "unknown" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: ["/settings/accounts?library=family"] }));
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { sent, router, client, accounts, opts };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the accounts screen", () => {
  it("shows every account with its role and what it can see", async () => {
    open();
    expect(await screen.findByRole("heading", { name: "Accounts" })).toBeTruthy();
    const rows = within(await screen.findByRole("table")).getAllByRole("row");
    expect(rows).toHaveLength(5);
    expect(rows[1]?.textContent).toContain("(you)");
    expect(rows[1]?.textContent).toContain("All libraries");
    expect(rows[2]?.textContent).toContain("Name family, can change");
    expect(rows[2]?.textContent).toContain("old, can view");
    expect(rows[3]?.textContent).toContain("Disabled, can't log in");
    expect(rows[4]?.textContent).toContain("No library");
  });

  it("shows the same accounts as a list on a phone, and no table", async () => {
    open({ wide: false });
    expect(await screen.findByRole("button", { name: "Edit Di" })).toBeTruthy();
    expect(screen.getAllByRole("button", { name: /^Edit / })).toHaveLength(4);
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("posts exactly login, name, role and password when an account is added", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Add account" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Login"), { target: { value: " carl " } });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: " Carl " } });
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "long enough" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add account" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/accounts", method: "POST", body: { login: "carl", name: "Carl", role: "member", password: "long enough" } });
    expect((await screen.findByRole("status")).textContent).toBe("Added Bob. They see no library until you grant one.");
  });

  it("posts the grant when a member is given reader on a library", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Edit Di" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Name family"), { target: { value: "reader" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/accounts/A4", method: "POST", body: { grants: [{ library: "family", level: "reader" }] } });
  });

  it("closes the edit dialog without a request when nothing differs", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Edit Di" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toHaveLength(0);
  });

  it("shows the server's refusal and empties the password", async () => {
    open({ refuse: true });
    fireEvent.click(await screen.findByRole("button", { name: "Add account" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Login"), { target: { value: "bob" } });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Bob" } });
    const password = within(dialog).getByLabelText("Password") as HTMLInputElement;
    fireEvent.change(password, { target: { value: "long enough" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add account" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("That login is taken.");
    expect(password.value).toBe("");
  });

  it("leaves the screen for the photos when the list answers 403", async () => {
    const { router } = open({ listStatus: 403 });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });

  it("does not send a field nobody touched when the list was read again while the dialog is open", async () => {
    const { sent, client, accounts } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Edit Di" }));
    const dialog = await screen.findByRole("dialog");
    // Someone else renames the account meanwhile, and the page gets the focus back.
    accounts[3] = held({ account_id: "A4", login: "di", name: "Diana", grants: [{ library: "family", level: "owner" }] });
    await act(async () => {
      await client.refetchQueries({ queryKey: ["accounts"] });
    });
    await screen.findByText("Diana");
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "a new password" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.body).toEqual({ password: "a new password" });
  });

  it("leaves the screen when a later reading of the list answers 403", async () => {
    const { router, client, opts } = open();
    await screen.findByRole("button", { name: "Edit Di" });
    opts.listStatus = 403;
    await act(async () => {
      await client.refetchQueries({ queryKey: ["accounts"] });
    });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });
});
