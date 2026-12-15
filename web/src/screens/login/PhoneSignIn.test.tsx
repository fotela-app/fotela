import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { Login } from "../Login";
import { PhoneSignIn } from "./PhoneSignIn";

type Call = { url: string; body: { secret?: string } | null };

const CODE = `si1_${"a".repeat(64)}`;
const SECRET = "b".repeat(64);

function started(life = 300_000) {
  return new Response(
    JSON.stringify({ code: CODE, secret: SECRET, number: 47, ends: new Date(Date.now() + life).toISOString() }),
    { status: 201, headers: { "content-type": "application/json" } },
  );
}
const waitingAnswer = () => new Response(JSON.stringify({ state: "waiting" }), { status: 202 });
const refused = () => new Response(JSON.stringify({ error: "no", code: "refused" }), { status: 403 });
const ended = () => new Response(JSON.stringify({ error: "this sign-in does not work" }), { status: 404 });
const offline = (): Response => {
  throw new TypeError("Failed to fetch");
};
const signedIn = () =>
  new Response(JSON.stringify({ account: { account_id: "a1", login: "anna", name: "Anna", role: "member" } }), { status: 200 });

/** A fake server: `waits` answers the wait calls in turn, then holds the call until it is aborted, as the real server holds it. */
function server(waits: (() => Response)[], life?: number) {
  const calls: Call[] = [];
  let waited = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      calls.push({ url, body: init?.body ? JSON.parse(init.body as string) : null });
      if (url === "/api/v1/sign-in") return started(life);
      if (url === "/api/v1/sign-in/cancel") return new Response(null, { status: 204 });
      if (url === "/api/v1/sign-in/wait") {
        const answer = waits[waited++];
        if (answer) return answer();
        return new Promise<Response>((_, reject) => {
          init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
        });
      }
      return new Response(JSON.stringify({ setup: false, no_login: false }), { status: 200 });
    }),
  );
  return calls;
}

function open(onClose = () => {}, client = createQueryClient()) {
  return render(
    <QueryClientProvider client={client}>
      <PhoneSignIn onClose={onClose} />
    </QueryClientProvider>,
  );
}

const to = (calls: Call[], url: string) => calls.filter((c) => c.url === url);

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
});

describe("the phone panel", () => {
  it("starts no request until the person asks", async () => {
    const calls = server([]);
    render(
      <QueryClientProvider client={createQueryClient()}>
        <Login />
      </QueryClientProvider>,
    );
    expect(calls).toHaveLength(0);
    expect(screen.queryByRole("heading", { name: "Sign in with your phone" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign in with your phone" }));
    expect(screen.getByRole("heading", { name: "Sign in with your phone" })).toBeTruthy();
    await waitFor(() => expect(to(calls, "/api/v1/sign-in")).toHaveLength(1));
  });

  it("starts one request, not two, when effects run twice as under StrictMode", async () => {
    const calls = server([]);
    render(
      <StrictMode>
        <QueryClientProvider client={createQueryClient()}>
          <PhoneSignIn onClose={() => {}} />
        </QueryClientProvider>
      </StrictMode>,
    );
    await screen.findByTestId("sign-in-number");
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(1));
    expect(to(calls, "/api/v1/sign-in")).toHaveLength(1);
    expect(to(calls, "/api/v1/sign-in/cancel")).toHaveLength(0);
  });

  it("shows the code as a QR code and the number beside it", async () => {
    server([() => waitingAnswer()]);
    open();
    expect(await screen.findByRole("img", { name: "QR code to sign in with the fotela app" })).toBeTruthy();
    expect(screen.getByTestId("sign-in-number").textContent).toBe("47");
    expect(screen.getByText("Pick this number on your phone")).toBeTruthy();
    const link = screen.getByRole("link", { name: "Open in fotela" }).getAttribute("href");
    expect(link).toBe(`fotela://sign-in#o=${encodeURIComponent(window.location.origin)}&c=${CODE}`);
    expect(screen.getByText(/^Ends in \d+:\d\d$/)).toBeTruthy();
  });

  it("is signed in as soon as the wait answers with an account", async () => {
    const calls = server([signedIn]);
    const client = createQueryClient();
    client.setQueryData(["session"], { setup: false, no_login: false });
    open(() => {}, client);
    // The same start-over as a password's: the session is read again.
    await waitFor(() => expect(client.getQueryState(["session"])?.isInvalidated).toBe(true));
    expect(calls.filter((c) => c.url === "/api/v1/sign-in/cancel")).toHaveLength(0);
  });

  it("asks again while the wait answers 202", async () => {
    const calls = server([waitingAnswer, waitingAnswer, signedIn]);
    open();
    await waitFor(() => expect(calls.filter((c) => c.url === "/api/v1/sign-in/wait")).toHaveLength(3));
    expect(calls.find((c) => c.url === "/api/v1/sign-in/wait")?.body).toEqual({ secret: SECRET });
  });

  it("says the phone refused on 403 refused and starts again on Try again", async () => {
    const calls = server([refused, () => waitingAnswer()]);
    open();
    expect(await screen.findByText("Your phone said no, or picked another number.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Sign in with your phone" }));
    await waitFor(() => expect(calls.filter((c) => c.url === "/api/v1/sign-in")).toHaveLength(2));
    expect(await screen.findByTestId("sign-in-number")).toBeTruthy();
  });

  it("cancels the request when the panel is closed", async () => {
    const calls = server([]);
    const view = open();
    await screen.findByTestId("sign-in-number");
    await waitFor(() => expect(calls.some((c) => c.url === "/api/v1/sign-in/wait")).toBe(true));
    view.unmount();
    await waitFor(() => expect(calls.some((c) => c.url === "/api/v1/sign-in/cancel")).toBe(true));
    expect(to(calls, "/api/v1/sign-in/cancel").map((c) => c.body)).toEqual([{ secret: SECRET }]);
  });

  it("cancels a request that answers after the panel was closed, and waits for nothing", async () => {
    const calls = server([]);
    const answered = vi.fn(globalThis.fetch);
    let held = 0;
    let release = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url === "/api/v1/sign-in") {
          held += 1;
          await gate;
        }
        return answered(url, init);
      }),
    );
    const view = open();
    // The start has been sent and its answer is held back.
    await waitFor(() => expect(held).toBe(1));
    view.unmount();
    release();
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/cancel")).toHaveLength(1));
    expect(to(calls, "/api/v1/sign-in/cancel")[0]?.body).toEqual({ secret: SECRET });
    expect(to(calls, "/api/v1/sign-in")).toHaveLength(1);
    expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(0);
  });

  it("cancels once and gives the focus back to the form when the person uses the password instead", async () => {
    const calls = server([]);
    render(
      <QueryClientProvider client={createQueryClient()}>
        <Login />
      </QueryClientProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Sign in with your phone" }));
    await screen.findByTestId("sign-in-number");
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Use your password instead" }));
    expect(screen.queryByRole("heading", { name: "Sign in with your phone" })).toBeNull();
    expect(document.activeElement).toBe(screen.getByLabelText("Login"));
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/cancel")).toHaveLength(1));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(to(calls, "/api/v1/sign-in/cancel")).toHaveLength(1);
    expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(1);
  });

  it("says the code has ended on 404 and asks no more", async () => {
    const calls = server([ended]);
    open();
    expect(await screen.findByText("This code has ended.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(1);
  });

  it("says the code has ended when the countdown reaches zero", async () => {
    server([], 1_000);
    open();
    await screen.findByTestId("sign-in-number");
    expect(await screen.findByText("This code has ended.", undefined, { timeout: 3_000 })).toBeTruthy();
  });

  it("waits 2 s after a network error before asking again, instead of asking in a tight loop", async () => {
    const calls = server([offline]);
    open();
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(1));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 500));
    });
    expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(1);
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(2), { timeout: 3_000 });
  });

  it("does not say the phone refused on a 403 that is not a refusal", async () => {
    server([() => new Response(JSON.stringify({ error: "no", code: "forbidden" }), { status: 403 })]);
    open();
    expect(await screen.findByText("This code has ended.")).toBeTruthy();
    expect(screen.queryByText("Your phone said no, or picked another number.")).toBeNull();
  });

  it("keeps the secret out of storage and the address", async () => {
    const calls = server([waitingAnswer]);
    const before = window.location.href;
    const client = createQueryClient();
    open(() => {}, client);
    await screen.findByTestId("sign-in-number");
    await waitFor(() => expect(to(calls, "/api/v1/sign-in/wait")).toHaveLength(2));
    const queries = client.getQueryCache().getAll().map((query) => JSON.stringify(query.state.data ?? null));
    const mutations = client.getMutationCache().getAll().map((mutation) => JSON.stringify(mutation.state.data ?? null));
    const places = [
      ...queries,
      ...mutations,
      JSON.stringify({ ...localStorage }),
      JSON.stringify({ ...sessionStorage }),
      window.location.href,
      JSON.stringify(window.history.state ?? null),
    ];
    for (const text of places) {
      expect(text).not.toContain(SECRET);
      expect(text).not.toContain(CODE);
    }
    expect(window.location.href).toBe(before);
  });
});
