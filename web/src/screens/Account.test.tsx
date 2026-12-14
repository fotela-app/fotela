import { QueryClientProvider } from "@tanstack/react-query";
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
      if (url === "/api/v1/family" || url === "/api/v1/libraries") return new Response(null, { status: 204 });
      calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(init.body as string) : null });
      if (url === "/api/v1/account/password") return password();
      if (url === "/api/v1/account/name") return rename();
      return new Response(null, { status: 204 });
    }),
  );
  render(
    <QueryClientProvider client={createQueryClient()}>
      <Account />
    </QueryClientProvider>,
  );
  return calls;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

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

  it("shows the name in the form, the login and the role", async () => {
    open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    await screen.findByLabelText("Your name");
    expect((screen.getByLabelText("Your name") as HTMLInputElement).value).toBe("Anna");
    expect(screen.getByText("anna").getAttribute("translate")).toBe("no");
    expect(screen.getByText("Member")).toBeTruthy();
  });

  it("changes your own name and shows it without reloading", async () => {
    const session = { setup: false, no_login: false, account: { ...anna } };
    const calls = open(session, () => new Response(null, { status: 204 }), () => {
      session.account.name = "Ann";
      return new Response(JSON.stringify({ account: session.account }));
    });
    const input = (await screen.findByLabelText("Your name")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "Ann" } });
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    await screen.findByText("Saved.");
    expect(calls[0]).toEqual({ url: "/api/v1/account/name", method: "POST", body: { name: "Ann" } });
    const sessionReads = vi.mocked(fetch).mock.calls.filter(([url]) => url === "/api/v1/session");
    expect(sessionReads.length).toBeGreaterThan(1);
    await waitFor(() => expect((screen.getByLabelText("Your name") as HTMLInputElement).value).toBe("Ann"));
  });

  it("does not send a name that is empty or unchanged", async () => {
    const calls = open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    const input = (await screen.findByLabelText("Your name")) as HTMLInputElement;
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
    const input = (await screen.findByLabelText("Your name")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "A very long name" } });
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    await screen.findByText("The name is too long.");
    expect(input.value).toBe("A very long name");
  });

  it("gives both password fields a type and a hint, and a hidden login for password managers", async () => {
    open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    const current = await screen.findByLabelText("Current password");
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

  it("posts the current and the new password, empties both fields and says so", async () => {
    const calls = open({ setup: false, no_login: false, account: anna }, () => new Response(null, { status: 204 }));
    await screen.findByLabelText("Current password");
    fillBoth("old password", "new password");
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    await screen.findByText("Password changed");
    expect(calls[0]).toEqual({
      url: "/api/v1/account/password",
      method: "POST",
      body: { current: "old password", new: "new password" },
    });
    expect((screen.getByLabelText("Current password") as HTMLInputElement).value).toBe("");
    expect((screen.getByLabelText("New password") as HTMLInputElement).value).toBe("");
  });

  it("stays on the screen with the server's sentence when the current password is wrong", async () => {
    open(
      { setup: false, no_login: false, account: anna },
      () => new Response(JSON.stringify({ error: "The current password is wrong." }), { status: 403 }),
    );
    await screen.findByLabelText("Current password");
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
