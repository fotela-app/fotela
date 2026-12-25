import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { Account } from "./Account";

const anna = { account_id: "A1", login: "anna", name: "Anna", role: "member" };

function open(session: unknown, password: () => Response, rename: () => Response = () => new Response(null, { status: 204 })) {
  const calls: { url: string; method: string; body: unknown }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/session" && (init?.method ?? "GET") === "GET") return new Response(JSON.stringify(session));
      // The section "You in photos" reads these; they are not what the tests below are about.
      if (url === "/api/v1/family" || url === "/api/v1/libraries" || url === "/api/v1/devices") return new Response(null, { status: 204 });
      calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(init.body as string) : null });
      if (url === "/api/v1/account/password") return password();
      if (url === "/api/v1/account/name") return rename();
      return new Response(null, { status: 204 });
    }),
  );
  // The section links to Devices, so it is drawn inside a router of its own.
  const root = createRootRoute({ component: Account });
  const router = createRouter({ routeTree: root, history: createMemoryHistory({ initialEntries: ["/settings/account"] }) });
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return calls;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** The name is changed in place, from the pencil beside it. */
async function openName() {
  fireEvent.click(await screen.findByRole("button", { name: "Change your name" }));
  return (await screen.findByLabelText("Your name")) as HTMLInputElement;
}

/** The password is changed in a dialog, from Change… in its row. */
async function openPassword() {
  fireEvent.click(await screen.findByRole("button", { name: "Change…" }));
  return screen.findByLabelText("Current password");
}

function fillBoth(current: string, next: string) {
  fireEvent.change(screen.getByLabelText("Current password"), { target: { value: current } });
  fireEvent.change(screen.getByLabelText("New password"), { target: { value: next } });
}

describe("the account screen", () => {
  it("says nobody is logged in when there is no account", async () => {
    open({ setup: false, no_login: true }, () => new Response(null, { status: 204 }));
    await screen.findByText("Nobody is logged in.");
    expect(screen.queryByRole("button", { name: "Log out" })).toBeNull();
  });

  it("shows the name, the login and the role, and the name in the form once it is opened", async () => {
    open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    expect(await screen.findByRole("heading", { name: /Anna/ })).toBeTruthy();
    expect(screen.queryByLabelText("Your name")).toBeNull();
    expect((await openName()).value).toBe("Anna");
    expect(screen.getByText("anna").getAttribute("translate")).toBe("no");
    expect(screen.getByText("Member")).toBeTruthy();
  });

  it("offers no password to a person who signs in with the sign-in service, and says where it is", async () => {
    open({ setup: false, no_login: false, sign_in: { name: "Example sign-in" }, account: { ...anna, outside: true } }, () => new Response(null, { status: 204 }));
    expect(await screen.findByText("Your password is with Example sign-in. Change it there.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change…" })).toBeNull();
    expect(screen.getByRole("button", { name: "Log out" })).toBeTruthy();
  });

  it("changes your own name and shows it without reloading", async () => {
    const session = { setup: false, no_login: false, account: { ...anna } };
    const calls = open(session, () => new Response(null, { status: 204 }), () => {
      session.account.name = "Ann";
      return new Response(JSON.stringify({ account: session.account }));
    });
    const input = await openName();
    fireEvent.change(input, { target: { value: "Ann" } });
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    await screen.findByText("Saved.");
    expect(calls[0]).toEqual({ url: "/api/v1/account/name", method: "POST", body: { name: "Ann" } });
    const sessionReads = vi.mocked(fetch).mock.calls.filter(([url]) => url === "/api/v1/session");
    expect(sessionReads.length).toBeGreaterThan(1);
    expect(screen.queryByLabelText("Your name")).toBeNull();
    await waitFor(() => expect(screen.getByRole("heading", { name: /Ann/ }).textContent).not.toContain("Anna"));
  });

  it("does not send a name that is empty or unchanged", async () => {
    const calls = open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    const input = await openName();
    const save = screen.getByRole("button", { name: "Save name" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.change(input, { target: { value: "   " } });
    expect(save.disabled).toBe(true);
    fireEvent.change(input, { target: { value: " Anna " } });
    expect(save.disabled).toBe(true);
    fireEvent.submit(input.form!);
    expect(calls.some((c) => c.url === "/api/v1/account/name")).toBe(false);
  });

  it("shows the server's refusal and keeps what was typed", async () => {
    open(
      { setup: false, no_login: false, account: anna },
      () => new Response(null, { status: 204 }),
      () => new Response(JSON.stringify({ error: "The name is too long." }), { status: 400 }),
    );
    const input = await openName();
    fireEvent.change(input, { target: { value: "A very long name" } });
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    await screen.findByText("The name is too long.");
    expect(input.value).toBe("A very long name");
  });

  it("gives both password fields a type and a hint, and a hidden login for password managers", async () => {
    open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    const current = await openPassword();
    const next = screen.getByLabelText("New password");
    expect(current.getAttribute("type")).toBe("password");
    expect(current.getAttribute("autocomplete")).toBe("current-password");
    expect(next.getAttribute("type")).toBe("password");
    expect(next.getAttribute("autocomplete")).toBe("new-password");
    expect(next.getAttribute("minlength")).toBe("8");
    const hidden = document.querySelector<HTMLInputElement>('input[name="username"]')!;
    expect(hidden.value).toBe("anna");
    expect(hidden.autocomplete).toBe("username");
  });

  it("posts the current and the new password, closes the dialog and says so", async () => {
    const calls = open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    await openPassword();
    fillBoth("old password", "new password");
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    await screen.findByText("Password changed");
    expect(calls[0]).toEqual({
      url: "/api/v1/account/password",
      method: "POST",
      body: { current: "old password", new: "new password" },
    });
    expect(screen.queryByLabelText("Current password")).toBeNull();
    expect(screen.queryByLabelText("New password")).toBeNull();
  });

  it("stays on the screen with the server's sentence when the current password is wrong", async () => {
    open(
      { setup: false, no_login: false, account: anna },
      () => new Response(JSON.stringify({ error: "The current password is wrong." }), { status: 403 }),
    );
    await openPassword();
    fillBoth("bad", "new password");
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    await screen.findByText("The current password is wrong.");
    expect((screen.getByLabelText("Current password") as HTMLInputElement).value).toBe("");
    expect((screen.getByLabelText("New password") as HTMLInputElement).value).toBe("");
    expect(screen.queryByText("Password changed")).toBeNull();
    expect(screen.getByRole("button", { name: "Log out" })).toBeTruthy();
  });

  it("logs out with a DELETE of the session", async () => {
    const calls = open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    fireEvent.click(await screen.findByRole("button", { name: "Log out" }));
    await waitFor(() => expect(calls.some((c) => c.method === "DELETE" && c.url === "/api/v1/session")).toBe(true));
  });
});
