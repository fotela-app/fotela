import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { t } from "../i18n";
import { Login, crossesInTheClear } from "./Login";

type Call = { url: string; method: string; body: unknown };

function stub(answer: () => Response | Promise<Response>) {
  const calls: Call[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(init.body as string) : null });
      return answer();
    }),
  );
  return calls;
}

function wrap(client: QueryClient, ui: React.ReactNode) {
  return <QueryClientProvider client={client}>{ui}</QueryClientProvider>;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("crossesInTheClear", () => {
  it("is false for https", () => {
    expect(crossesInTheClear("https:", "nas.local")).toBe(false);
  });
  it("is false for http on the computer itself", () => {
    for (const host of ["localhost", "127.0.0.1", "[::1]"]) expect(crossesInTheClear("http:", host)).toBe(false);
  });
  it("is true for http on another computer", () => {
    expect(crossesInTheClear("http:", "192.168.1.5")).toBe(true);
    expect(crossesInTheClear("http:", "nas.local")).toBe(true);
  });
});

function fill(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

describe("the login form", () => {
  it("posts exactly the trimmed login and the password to the session route", async () => {
    const calls = stub(() => new Response(null, { status: 204 }));
    render(wrap(createQueryClient(), <Login />));
    fill("Login", "  anna ");
    fill("Password", "secret words");
    fireEvent.click(screen.getByRole("button", { name: "Log in" }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]).toEqual({ url: "/api/v1/session", method: "POST", body: { login: "anna", password: "secret words" } });
  });

  it("focuses the login field when the form appears", () => {
    render(wrap(createQueryClient(), <Login />));
    expect(document.activeElement).toBe(screen.getByLabelText("Login"));
  });

  it("shows our sentence for a wrong password, empties and focuses the field, and removes it on editing", async () => {
    stub(() => new Response(JSON.stringify({ error: "server words" }), { status: 401 }));
    render(wrap(createQueryClient(), <Login />));
    fill("Login", "anna");
    fill("Password", "nope");
    fireEvent.click(screen.getByRole("button", { name: "Log in" }));
    await screen.findByText("That login and password don't match.");
    const field = screen.getByLabelText("Password") as HTMLInputElement;
    expect(field.value).toBe("");
    expect(document.activeElement).toBe(field);
    fill("Login", "anne");
    expect(screen.queryByText("That login and password don't match.")).toBeNull();
  });

  it("says how many seconds to wait after a 429", async () => {
    stub(() => new Response("{}", { status: 429, headers: { "Retry-After": "7" } }));
    render(wrap(createQueryClient(), <Login />));
    fill("Login", "anna");
    fill("Password", "x");
    fireEvent.click(screen.getByRole("button", { name: "Log in" }));
    await screen.findByText("Too many attempts. Try again in 7 seconds.");
  });

  it("says the server can't be reached when there is no answer", async () => {
    stub(() => Promise.reject(new TypeError("down")));
    render(wrap(createQueryClient(), <Login />));
    fill("Login", "anna");
    fill("Password", "x");
    fireEvent.click(screen.getByRole("button", { name: "Log in" }));
    await screen.findByText("Can't reach the server.");
  });

  it("gives the password field a type, a hint for password managers and a label", () => {
    render(wrap(createQueryClient(), <Login />));
    const field = screen.getByLabelText("Password");
    expect(field.getAttribute("type")).toBe("password");
    expect(field.getAttribute("autocomplete")).toBe("current-password");
  });
});

describe("the forgotten-password note", () => {
  it("the forgotten-password note names no account", () => {
    const calls = stub(() => new Response(null, { status: 204 }));
    render(wrap(createQueryClient(), <Login />));
    fill("Login", "anna");
    fireEvent.click(screen.getByRole("button", { name: "Forgot your password?" }));
    const first = screen.getByText(t("login.forgotPhone"));
    expect(screen.getByText(t("login.forgotAsk"))).toBeTruthy();
    // The note is the two sentences of the catalogue and nothing else: not the login typed above.
    expect(first.parentElement?.textContent).toBe(t("login.forgotPhone") + t("login.forgotAsk"));
    expect(calls).toHaveLength(0);
  });
});
