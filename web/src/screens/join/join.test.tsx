import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { forgetToken } from "./fragment";
import { Join } from "./Join";
import { Reset } from "./Reset";

const TOKEN = `fi1_${"ab".repeat(32)}`;
const RESET = `fr1_${"cd".repeat(32)}`;

type Call = { url: string; method: string; body: Record<string, string> | null };

function stub(answer: (call: Call) => Response) {
  const calls: Call[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const call = { url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(init.body as string) : null };
      calls.push(call);
      return answer(call);
    }),
  );
  return calls;
}

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

function open(path: string, fragment: string) {
  window.history.replaceState(null, "", `${path}#${fragment}`);
}

function show(ui: React.ReactNode) {
  const client = createQueryClient();
  render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
  return client;
}

function fill(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

afterEach(() => {
  cleanup();
  forgetToken();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

describe("the join page", () => {
  it("takes the token out of the address before anything else", () => {
    stub(() => json(200, { name: "Wei" }));
    open("/join", TOKEN);
    show(<Join />);
    expect(window.location.hash).toBe("");
    expect(window.location.href).not.toContain("fi1_");
  });

  it("looks the invitation up and fills in the name", async () => {
    const calls = stub(() => json(200, { name: "Wei Yang" }));
    open("/join", TOKEN);
    show(<Join />);
    await waitFor(() => expect((screen.getByLabelText("Your name") as HTMLInputElement).value).toBe("Wei Yang"));
    expect(calls).toHaveLength(1);
    expect(calls[0]!.body).toEqual({ token: TOKEN });
  });

  it("says a dead link does not work and shows no form", async () => {
    stub(() => json(404, { error: "no" }));
    open("/join", TOKEN);
    show(<Join />);
    await screen.findByText("This link doesn't work");
    expect(screen.queryByLabelText("Login")).toBeNull();
    expect(screen.queryByRole("button", { name: "Join" })).toBeNull();
  });

  it("makes the account with the token in the body and says you are in", async () => {
    const calls = stub((call) => (call.url.endsWith("/look") ? json(200, { name: "Wei" }) : json(201, {})));
    open("/join", TOKEN);
    show(<Join />);
    await screen.findByLabelText("Login");
    fill("Login", "wei");
    fill("Password", "correct horse");
    fill("Password again", "correct horse");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await screen.findByText("You're in, Wei");
    const joined = calls.find((call) => call.url === "/api/join")!;
    expect(joined.body).toEqual({ token: TOKEN, login: "wei", name: "Wei", password: "correct horse" });
    expect(screen.getByRole("link", { name: "Open the photos" }).getAttribute("href")).toBe("/");
  });

  it("asks which face is theirs after joining, and still offers the photos", async () => {
    const calls = stub((call) => {
      if (call.url.endsWith("/look")) return json(200, { name: "Wei" });
      if (call.url === "/api/v1/libraries") return json(200, { libraries: [{ library_id: "L1", slug: "family", name: "Family", level: "writer", uploads: false, dated: 1, undated: 0, trashed: 0 }] });
      if (call.url === "/api/v1/family") return json(200, { members: [], relations: [] });
      if (call.url.endsWith("/faces")) return json(200, { enabled: true, model: "m", progress: { running: false, done: 1, total: 1 }, queue: 0, people: 1 });
      if (call.url.endsWith("/people")) return json(200, { people: [{ person_id: "P1", name: "Jun", faces: 5 }] });
      return json(201, {});
    });
    open("/join", TOKEN);
    show(<Join />);
    await screen.findByLabelText("Login");
    fill("Login", "wei");
    fill("Password", "correct horse");
    fill("Password again", "correct horse");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await screen.findByText("You're in, Wei");
    expect(screen.getByRole("link", { name: "Open the photos" })).toBeTruthy();
    await screen.findByText("Is one of these you?");
    expect(screen.getByRole("button", { name: /Jun/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "None of these" }));
    await waitFor(() => expect(screen.queryByText("Is one of these you?")).toBeNull());
    expect(calls.some((call) => call.url.endsWith("/ops"))).toBe(false);
  });

  it("keeps the form and says the login is taken", async () => {
    stub((call) => (call.url.endsWith("/look") ? json(200, { name: "Wei" }) : json(409, { error: "that login name is taken", code: "login_taken" })));
    open("/join", TOKEN);
    show(<Join />);
    await screen.findByLabelText("Login");
    fill("Login", "wei");
    fill("Password", "correct horse");
    fill("Password again", "correct horse");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await screen.findByText("That login is taken. Choose another.");
    expect(screen.getByRole("button", { name: "Join" })).toBeTruthy();
  });

  it("says the server's own sentence for a refusal that is not about the login", async () => {
    stub((call) => (call.url.endsWith("/look") ? json(200, { name: "Wei" }) : json(409, { error: "no address is free for a library of this name", code: "conflict" })));
    open("/join", TOKEN);
    show(<Join />);
    await screen.findByLabelText("Login");
    fill("Login", "wei");
    fill("Password", "correct horse");
    fill("Password again", "correct horse");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await screen.findByText(/no address is free/);
    expect(screen.queryByText("That login is taken. Choose another.")).toBeNull();
  });

  it("refuses two passwords that differ without asking the server", async () => {
    const calls = stub(() => json(200, { name: "Wei" }));
    open("/join", TOKEN);
    show(<Join />);
    await screen.findByLabelText("Login");
    fill("Login", "wei");
    fill("Password", "correct horse");
    fill("Password again", "other horse");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await screen.findByText("The two passwords are not the same.");
    expect(calls.filter((call) => call.url === "/api/join")).toHaveLength(0);
  });

  it("leaves no token in the address, either storage or the query cache after joining", async () => {
    stub((call) => (call.url.endsWith("/look") ? json(200, { name: "Wei" }) : json(201, {})));
    open("/join", TOKEN);
    const client = show(<Join />);
    await screen.findByLabelText("Login");
    fill("Login", "wei");
    fill("Password", "correct horse");
    fill("Password again", "correct horse");
    fireEvent.click(screen.getByRole("button", { name: "Join" }));
    await screen.findByText("You're in, Wei");
    expect(window.location.href).not.toContain("fi1_");
    expect(JSON.stringify(window.history.state)).not.toContain("fi1_");
    expect(JSON.stringify({ ...window.localStorage })).not.toContain("fi1_");
    expect(JSON.stringify({ ...window.sessionStorage })).not.toContain("fi1_");
    expect(document.cookie).not.toContain("fi1_");
    expect(JSON.stringify(client.getQueryCache().getAll().map((query) => query.state))).not.toContain("fi1_");
  });
});

describe("the reset page", () => {
  it("sets a new password with a reset link", async () => {
    const calls = stub(() => new Response(null, { status: 204 }));
    open("/reset", RESET);
    show(<Reset />);
    await screen.findByText("A new password");
    fill("New password", "a new password");
    fill("New password again", "a new password");
    fireEvent.click(screen.getByRole("button", { name: "Set the password" }));
    await screen.findByText("Your password is set");
    expect(calls.map((call) => call.url)).toEqual(["/api/reset/look", "/api/reset"]);
    expect(calls[1]!.body).toEqual({ token: RESET, password: "a new password" });
    expect(screen.getByRole("link", { name: "Log in" }).getAttribute("href")).toBe("/login");
    expect(window.location.href).not.toContain("fr1_");
  });

  it("says a reset link that does not work, with no form", async () => {
    stub(() => json(404, { error: "no" }));
    open("/reset", RESET);
    show(<Reset />);
    await screen.findByText("This link doesn't work");
    expect(screen.queryByLabelText("New password")).toBeNull();
  });

  it("says that the account signs in elsewhere, when it was tied to the sign-in service since", async () => {
    stub((call) => {
      if (call.url === "/api/v1/session") return json(200, { setup: false, no_login: false, sign_in: { name: "Example sign-in" } });
      if (call.url === "/api/reset/look") return new Response(null, { status: 204 });
      return json(409, { error: "words of the server", code: "outside_account" });
    });
    open("/reset", RESET);
    show(<Reset />);
    await screen.findByText("A new password");
    fill("New password", "a new password");
    fill("New password again", "a new password");
    fireEvent.click(screen.getByRole("button", { name: "Set the password" }));
    await screen.findByText(/signs in with Example sign-in, and gets no password here/);
    expect(screen.queryByLabelText("New password")).toBeNull();
    expect(screen.getByRole("link", { name: "Go to the login page" }).getAttribute("href")).toBe("/login");
  });
});
