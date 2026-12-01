import { QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, getJson } from "./client.ts";
import { asset, devices } from "./shapes.ts";
import {
  createQueryClient,
  listenForFocus,
  useLibraries,
  useLogIn,
  useLoggedOut,
  useSession,
  useSetUp,
  useTimeline,
} from "./queries.ts";

type Handler = (path: string, init: RequestInit) => Response | Promise<Response>;

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, statusText: "Text" });
}

function serve(handler: Handler) {
  const calls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init: RequestInit) => {
      calls.push(`${init.method} ${path}`);
      return handler(path, init);
    }),
  );
  return calls;
}

function setup() {
  const client = createQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  return { client, wrapper };
}

const lib = (slug: string) => ({ library_id: "L" + slug, slug, name: slug, level: "owner", uploads: true, dated: 1, undated: 0, trashed: 0 });
const who = (id: string) => ({ setup: true, no_login: false, account: { account_id: id, login: id, name: id, role: "member" } });

afterEach(() => vi.unstubAllGlobals());

describe("the query client", () => {
  it("keeps reading when the internet is gone, and retries a network error once", () => {
    const client = createQueryClient();
    const q = client.getDefaultOptions().queries;
    expect(q?.networkMode).toBe("always");
    expect(client.getDefaultOptions().mutations?.networkMode).toBe("always");
    expect(client.getDefaultOptions().mutations?.retry).toBe(false);
    expect(q?.staleTime).toBe(0);
    expect(q?.refetchOnWindowFocus).toBe(true);
  });

  it("a window focus event reads an active query again, and all loaded pages of a timeline", async () => {
    listenForFocus();
    const pages: Record<string, unknown> = {
      "": { items: [{ id: "a", mime: "image/jpeg", version: "1", thumb: true }], more: true, next: "n1" },
      n1: { items: [{ id: "b", mime: "image/jpeg", version: "1", thumb: true }], more: false },
    };
    const calls = serve((path) => {
      if (path.includes("/timeline")) return json(pages[new URL(path, "http://x").searchParams.get("after") ?? ""]);
      return json({ libraries: [lib("family")] });
    });
    const { wrapper } = setup();
    const libs = renderHook(() => useLibraries(), { wrapper });
    const timeline = renderHook(() => useTimeline("family", false), { wrapper });
    await waitFor(() => expect(timeline.result.current.data?.pages.length).toBe(1));
    await act(async () => {
      await timeline.result.current.fetchNextPage();
    });
    await waitFor(() => expect(timeline.result.current.data?.pages.length).toBe(2));
    await waitFor(() => expect(libs.result.current.data).toEqual([lib("family")]));
    expect(calls).toContain("GET /api/v1/libraries/family/timeline?undated=0&limit=240&after=n1");
    const before = calls.length;
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(calls.length).toBe(before + 3));
    expect(calls.slice(before).filter((c) => c.includes("/timeline")).sort()).toEqual([
      "GET /api/v1/libraries/family/timeline?undated=0&limit=240",
      "GET /api/v1/libraries/family/timeline?undated=0&limit=240&after=n1",
    ]);
    expect(calls.slice(before)).toContain("GET /api/v1/libraries");
  });
});

describe("a 401", () => {
  it("leaves no query but the session, drops what was on its way, and says nobody", async () => {
    let release: (r: Response) => void = () => {};
    serve((path) => {
      if (path === "/api/v1/libraries") return json({ libraries: [lib("family")] });
      if (path === "/api/v1/devices") return new Promise<Response>((resolve) => (release = resolve));
      if (path === "/api/v1/session") return json(who("A"));
      return json({ error: "Log in first" }, 401);
    });
    const { client, wrapper } = setup();
    const hook = renderHook(
      () => {
        useLoggedOut();
        return { libs: useLibraries(), session: useSession() };
      },
      { wrapper },
    );
    await waitFor(() => expect(hook.result.current.libs.data).toBeDefined());
    await waitFor(() => expect(hook.result.current.session.data).toBeDefined());
    // a request still on its way when the 401 comes
    const onItsWay = client.fetchQuery({ queryKey: ["devices"], queryFn: () => getJson("/api/v1/devices", devices) });
    onItsWay.catch(() => {});
    const refused = await getJson("/api/v1/assets/x", asset).catch((e: unknown) => e);
    expect((refused as ApiError).loggedOut).toBe(true);
    await waitFor(() => expect(client.getQueryData(["session"])).toEqual({ setup: false, no_login: false }));
    release(json({ devices: [{ device_id: "d", name: "n", created: "c" }] }));
    await new Promise((r) => setTimeout(r, 30));
    // What is looked at is told, not only the cache emptied behind it.
    expect(hook.result.current.session.data).toEqual({ setup: false, no_login: false });
    expect(hook.result.current.libs.data).toBeUndefined();
    expect(client.getQueryData(["libraries"])).toBeUndefined();
    expect(client.getQueryData(["devices"])).toBeUndefined();
    hook.unmount();
    expect(client.getQueryCache().getAll().filter((q) => q.state.data !== undefined).map((q) => q.queryKey)).toEqual([["session"]]);
  });

  it("clears everything when the answer to any request is a 401", async () => {
    let signedIn = true;
    serve((path) => {
      if (!signedIn) return json({ error: "Log in first" }, 401);
      if (path === "/api/v1/libraries") return json({ libraries: [lib("family")] });
      return json(who("A"));
    });
    const { client, wrapper } = setup();
    const hook = renderHook(
      () => {
        useLoggedOut();
        return { libs: useLibraries(), session: useSession() };
      },
      { wrapper },
    );
    await waitFor(() => expect(hook.result.current.libs.data).toBeDefined());
    await waitFor(() => expect(hook.result.current.session.data?.account?.account_id).toBe("A"));
    signedIn = false;
    await act(async () => {
      await client.refetchQueries({ queryKey: ["libraries"] });
    });
    await waitFor(() => expect(client.getQueryData(["session"])).toEqual({ setup: false, no_login: false }));
    expect(client.getQueryData(["libraries"])).toBeUndefined();
  });
});

describe("the session", () => {
  it("drops the previous person's libraries when a different account shows up", async () => {
    let current = "A";
    serve((path) => (path === "/api/v1/session" ? json(who(current)) : json({ libraries: [lib("annas")] })));
    const { client, wrapper } = setup();
    const hook = renderHook(() => ({ libs: useLibraries(), session: useSession() }), { wrapper });
    await waitFor(() => expect(hook.result.current.libs.data).toBeDefined());
    await waitFor(() => expect(hook.result.current.session.data?.account?.account_id).toBe("A"));
    hook.unmount();
    expect(client.getQueryData(["libraries"])).toBeDefined();
    current = "B";
    await client.refetchQueries({ queryKey: ["session"] });
    await waitFor(() => expect(client.getQueryData(["libraries"])).toBeUndefined());
    expect((client.getQueryData(["session"]) as { account: { account_id: string } }).account.account_id).toBe("B");
  });

  it("reads again, as the new person, what is on the screen when the account changes", async () => {
    let current = "A";
    const releases: (() => void)[] = [];
    let hold = false;
    serve((path) => {
      if (path === "/api/v1/session") return json(who(current));
      const answer = json({ libraries: [lib(current === "A" ? "annas" : "bens")] });
      return hold ? new Promise<Response>((resolve) => releases.push(() => resolve(answer))) : answer;
    });
    const { client, wrapper } = setup();
    const hook = renderHook(() => ({ libs: useLibraries(), session: useSession() }), { wrapper });
    await waitFor(() => expect(hook.result.current.libs.data?.[0]?.slug).toBe("annas"));
    await waitFor(() => expect(hook.result.current.session.data?.account?.account_id).toBe("A"));
    current = "B";
    hold = true;
    await act(async () => {
      await client.refetchQueries({ queryKey: ["session"] });
    });
    // Before the new answer is there, the old one is already gone from the screen.
    await waitFor(() => expect(hook.result.current.session.data?.account?.account_id).toBe("B"));
    expect(hook.result.current.libs.data).toBeUndefined();
    await act(async () => {
      for (const release of releases) release();
    });
    await waitFor(() => expect(hook.result.current.libs.data?.[0]?.slug).toBe("bens"));
  });

  it("reads what is on the screen again after accounts were set up from it", async () => {
    let setUp = false;
    serve((path, init) => {
      if (path === "/api/setup" && init.method === "POST") {
        setUp = true;
        return json({ account: who("A").account });
      }
      if (path === "/api/v1/session") return json(setUp ? who("A") : { setup: true, no_login: false });
      return json({ libraries: [lib("family")] });
    });
    const { wrapper } = setup();
    const hook = renderHook(() => ({ libs: useLibraries(), session: useSession(), setUp: useSetUp() }), { wrapper });
    await waitFor(() => expect(hook.result.current.libs.data).toBeDefined());
    await act(async () => {
      await hook.result.current.setUp.mutateAsync({ login: "a", name: "A", password: "a password" });
    });
    await waitFor(() => expect(hook.result.current.session.data?.account?.account_id).toBe("A"));
    await waitFor(() => expect(hook.result.current.libs.data).toEqual([lib("family")]));
  });

  it("keeps the libraries when the same account is seen again", async () => {
    serve((path) => (path === "/api/v1/session" ? json(who("A")) : json({ libraries: [lib("x")] })));
    const { client, wrapper } = setup();
    const hook = renderHook(() => ({ libs: useLibraries(), session: useSession() }), { wrapper });
    await waitFor(() => expect(hook.result.current.session.data).toBeDefined());
    await waitFor(() => expect(hook.result.current.libs.data).toBeDefined());
    await client.refetchQueries({ queryKey: ["session"] });
    expect(client.getQueryData(["libraries"])).toBeDefined();
  });

  it("logging in removes everything but the session and reads the session again", async () => {
    let signedIn = false;
    const calls = serve((path, init) => {
      if (path === "/api/v1/session" && init.method === "POST") {
        signedIn = true;
        return json(who("B"));
      }
      if (path === "/api/v1/session") return json(signedIn ? who("B") : { setup: true, no_login: false });
      return json({ libraries: [lib("old")] });
    });
    const { client, wrapper } = setup();
    client.setQueryData(["libraries"], { libraries: [lib("old")] });
    const hook = renderHook(() => ({ session: useSession(), logIn: useLogIn() }), { wrapper });
    await waitFor(() => expect(hook.result.current.session.data).toBeDefined());
    await act(async () => {
      await hook.result.current.logIn.mutateAsync({ login: "b", password: "secret" });
    });
    await waitFor(() => expect(hook.result.current.session.data?.account?.account_id).toBe("B"));
    expect(client.getQueryData(["libraries"])).toBeUndefined();
    expect(calls.filter((c) => c === "GET /api/v1/session").length).toBe(2);
    expect(JSON.stringify(client.getQueryCache().getAll().map((q) => q.queryKey))).not.toContain("secret");
  });
});
