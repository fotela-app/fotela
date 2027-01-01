import { QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, getJson } from "./client.ts";
import { asset, devices } from "./shapes.ts";
import {
  createQueryClient,
  filterQuery,
  listenForFocus,
  refreshAfterChange,
  jobEnded,
  useApplyZone,
  useChangeWatch,
  useCollection,
  useJobs,
  useVerify,
  useLibraries,
  useLogIn,
  useLoggedOut,
  useMonth,
  useMonths,
  useMoveToTrash,
  useOp,
  useRestore,
  useSession,
  useSetUp,
  useSimilarGroups,
  useSimilarState,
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

const dated = (id: string, captured: string) => ({ id, mime: "image/jpeg", version: "1", thumb: true, captured });
const monthList = { months: [{ month: "2024-10", count: 3 }, { month: "2024-09", count: 7 }] };

describe("the months", () => {
  it("are read from the months address and given newest first as the server sent them", async () => {
    const calls = serve(() => json(monthList));
    const { wrapper } = setup();
    const hook = renderHook(() => useMonths("family"), { wrapper });
    await waitFor(() => expect(hook.result.current.data).toEqual(monthList.months));
    expect(calls).toEqual(["GET /api/v1/libraries/family/months"]);
  });

  it("a month of 1,200 items is read in three requests of 500 and given as one list, in order", async () => {
    const all = Array.from({ length: 1200 }, (_, i) => dated(`a${i}`, "2024-10-01T00:00:00"));
    const calls = serve((path) => {
      const after = new URL(path, "http://x").searchParams.get("after");
      const from = after === null ? 0 : Number(after);
      const to = Math.min(from + 500, 1200);
      return json(to < 1200 ? { items: all.slice(from, to), more: true, next: String(to) } : { items: all.slice(from, to), more: false });
    });
    const { wrapper } = setup();
    const hook = renderHook(() => useMonth("family", "2024-10"), { wrapper });
    await waitFor(() => expect(hook.result.current.data?.length).toBe(1200));
    expect(hook.result.current.data?.map((i) => i.id)).toEqual(all.map((i) => i.id));
    expect(calls).toEqual([
      "GET /api/v1/libraries/family/months/2024-10?limit=500",
      "GET /api/v1/libraries/family/months/2024-10?limit=500&after=500",
      "GET /api/v1/libraries/family/months/2024-10?limit=500&after=1000",
    ]);
  });

  it("a month is cached under its own key: reading it twice asks the server once while it is fresh", async () => {
    const calls = serve(() => json({ items: [dated("a", "2024-10-01T00:00:00")], more: false }));
    const { client, wrapper } = setup();
    client.setDefaultOptions({ queries: { ...client.getDefaultOptions().queries, staleTime: 60_000 } });
    const first = renderHook(() => useMonth("family", "2024-10"), { wrapper });
    await waitFor(() => expect(first.result.current.data).toHaveLength(1));
    const second = renderHook(() => useMonth("family", "2024-10"), { wrapper });
    await waitFor(() => expect(second.result.current.data).toHaveLength(1));
    expect(calls.length).toBe(1);
    expect(client.getQueryData(["timeline", "family", "month", "2024-10"])).toHaveLength(1);
  });

  it("a month that scrolls out of the window and back within five minutes is not read again", async () => {
    const calls = serve(() => json({ items: [dated("a", "2024-10-01T00:00:00")], more: false }));
    const { wrapper } = setup();
    const first = renderHook(() => useMonth("family", "2024-10"), { wrapper });
    await waitFor(() => expect(first.result.current.data).toHaveLength(1));
    first.unmount();
    const again = renderHook(() => useMonth("family", "2024-10"), { wrapper });
    await waitFor(() => expect(again.result.current.data).toHaveLength(1));
    expect(calls.length).toBe(1);
  });

  it("moving an asset to the trash removes it from a cached month and lowers that month's count by one, without asking the server again at once", async () => {
    const calls = serve((path, init) => {
      if (init.method === "POST") return json({ submitted: 1 });
      throw new Error(path);
    });
    const { client, wrapper } = setup();
    client.setQueryData(["timeline", "family", "months"], monthList);
    client.setQueryData(["timeline", "family", "month", "2024-10"], [dated("a", "2024-10-03T10:00:00"), dated("b", "2024-10-02T10:00:00")]);
    const hook = renderHook(() => useMoveToTrash("family"), { wrapper });
    await act(async () => {
      await hook.result.current.mutateAsync("a");
    });
    expect(client.getQueryData<{ id: string }[]>(["timeline", "family", "month", "2024-10"])?.map((i) => i.id)).toEqual(["b"]);
    expect(client.getQueryData<typeof monthList>(["timeline", "family", "months"])?.months).toEqual([
      { month: "2024-10", count: 2 },
      { month: "2024-09", count: 7 },
    ]);
    expect(calls).toHaveLength(1);
  });

  it("restoring an asset re-reads the months and the month on screen", async () => {
    let restored = false;
    const calls = serve((path, init) => {
      if (init.method === "POST") {
        restored = true;
        return json({ submitted: 1 });
      }
      if (path.includes("/months/")) return json({ items: restored ? [dated("a", "2024-10-03T10:00:00")] : [], more: false });
      return json(restored ? monthList : { months: [] });
    });
    const { wrapper } = setup();
    const hook = renderHook(() => ({ months: useMonths("family"), month: useMonth("family", "2024-10"), restore: useRestore("family") }), { wrapper });
    await waitFor(() => expect(hook.result.current.month.data).toEqual([]));
    await waitFor(() => expect(hook.result.current.months.data).toEqual([]));
    await act(async () => {
      await hook.result.current.restore.mutateAsync("a");
    });
    await waitFor(() => expect(hook.result.current.month.data).toHaveLength(1));
    await waitFor(() => expect(hook.result.current.months.data).toEqual(monthList.months));
    expect(calls.filter((c) => c.startsWith("GET") && c.includes("/months")).length).toBe(4);
  });

  it("applying a time zone invalidates the months and every month", async () => {
    serve(() => json({ ok: true }));
    const { client, wrapper } = setup();
    client.setQueryData(["timeline", "family", "months"], monthList);
    client.setQueryData(["timeline", "family", "month", "2024-10"], []);
    client.setQueryData(["timeline", "family", "month", "2024-09"], []);
    const hook = renderHook(() => useApplyZone("family"), { wrapper });
    await act(async () => {
      await hook.result.current.mutateAsync({ zone: "Europe/Paris", from: null, to: null }).catch(() => undefined);
    });
    for (const key of [["months"], ["month", "2024-10"], ["month", "2024-09"]]) {
      expect(client.getQueryState(["timeline", "family", ...key])?.isInvalidated).toBe(true);
    }
  });
});

describe("the organising queries", () => {
  it("encodes a tag with a slash and a percent sign in the query string", () => {
    expect(filterQuery({ tag: "a/b%c" })).toBe("tag=a%2Fb%25c");
    expect(filterQuery({ album: "A1" })).toBe("album=A1");
    expect(filterQuery({ favorite: true })).toBe("favorite=1");
    expect(filterQuery({ undated: true })).toBe("undated=1");
  });

  it("asks for an album with limit=240 and then after the next", async () => {
    const calls = serve((path) =>
      path.includes("after=")
        ? json({ items: [], more: false })
        : json({ items: [{ id: "a", mime: "image/jpeg", version: "v", thumb: true }], more: true, next: "n/1" }),
    );
    const { wrapper } = setup();
    const { result } = renderHook(() => useCollection("main", { album: "A1" }), { wrapper });
    await waitFor(() => expect(result.current.hasNextPage).toBe(true));
    await act(async () => {
      await result.current.fetchNextPage();
    });
    expect(calls).toEqual([
      "GET /api/v1/libraries/main/assets?album=A1&limit=240",
      "GET /api/v1/libraries/main/assets?album=A1&limit=240&after=n%2F1",
    ]);
  });

  it("sends the same op_id when the same operation is retried and a new one after a success", async () => {
    const seen: string[] = [];
    let fail = true;
    serve((path, init) => {
      if (path.endsWith("/ops")) {
        seen.push(JSON.parse(init.body as string).op_id);
        if (fail) return json({ error: "x" }, 503);
        return json({ seq: 1, op_id: seen[seen.length - 1], duplicate: false });
      }
      return json({});
    });
    const { wrapper } = setup();
    const { result } = renderHook(() => useOp("main"), { wrapper });
    const one = { op: "favorite.set", args: { value: true, assets: ["a"] } };
    await act(async () => {
      await result.current.mutateAsync(one).catch(() => {});
    });
    await act(async () => {
      await result.current.mutateAsync(one).catch(() => {});
    });
    expect(seen[1]).toBe(seen[0]);
    fail = false;
    await act(async () => {
      await result.current.mutateAsync(one);
    });
    expect(seen[2]).toBe(seen[0]);
    await act(async () => {
      await result.current.mutateAsync(one);
    });
    expect(seen[3]).not.toBe(seen[0]);
  });
});

describe("the jobs of the console", () => {
  const running = { kind: "verify", started: "2026-12-04T10:00:00Z", progress: { done: 1, total: 4 } };
  const verified = (finished: string) => ({ started: "2026-12-04T10:00:00Z", finished, ok: true, summary: "0 errors" });

  it("are read every 2 seconds while one runs, and no more once none does", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: unknown = { running, last: {} };
      const calls = serve((path) => (path === "/api/admin/jobs" ? json(now) : json({})));
      const { wrapper } = setup();
      const { result } = renderHook(() => useJobs(), { wrapper });
      // Intervals are fake, and waitFor checks on one: the answers are let in by a real timeout.
      const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));
      await settle();
      expect(result.current.data?.running?.kind).toBe("verify");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      expect(calls.filter((call) => call === "GET /api/admin/jobs")).toHaveLength(2);
      now = { last: { verify: verified("2026-12-04T10:00:05Z") } };
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      await settle();
      expect(result.current.data?.running).toBeUndefined();
      const after = calls.filter((call) => call === "GET /api/admin/jobs").length;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20_000);
      });
      expect(calls.filter((call) => call === "GET /api/admin/jobs")).toHaveLength(after);
    } finally {
      vi.useRealTimers();
    }
  });

  it("are read every 2 seconds while only one beside runs, and what its end changed is read again", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const beside = { kind: "put_back", started: "2026-12-04T10:00:00Z", progress: { done: 1, total: 4 } };
      let now: unknown = { beside, last: {} };
      const calls = serve((path) => (path === "/api/admin/jobs" ? json(now) : json({ libraries: [] })));
      const { wrapper } = setup();
      const { result } = renderHook(() => ({ jobs: useJobs(), libraries: useLibraries() }), { wrapper });
      const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));
      const reads = (path: string) => calls.filter((call) => call === `GET ${path}`).length;
      await settle();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      await settle();
      expect(result.current.jobs.data?.beside?.kind).toBe("put_back");
      expect(reads("/api/admin/jobs")).toBe(2);
      expect(reads("/api/v1/libraries")).toBe(1);
      now = { last: { put_back: verified("2026-12-04T10:00:05Z") } };
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      await settle();
      expect(result.current.jobs.data?.beside).toBeUndefined();
      expect(reads("/api/v1/libraries")).toBe(2);
      const after = reads("/api/admin/jobs");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20_000);
      });
      expect(reads("/api/admin/jobs")).toBe(after);
    } finally {
      vi.useRealTimers();
    }
  });

  it("read again what a job changed when one has ended since the last reading, even one never seen running", async () => {
    let now: unknown = { last: { verify: verified("2026-12-04T10:00:05Z") } };
    const calls = serve((path) => (path === "/api/admin/jobs" ? json(now) : path === "/api/admin/verify" ? json({}, 202) : json({ libraries: [] })));
    const { wrapper } = setup();
    const { result } = renderHook(() => ({ jobs: useJobs(), libraries: useLibraries(), verify: useVerify() }), { wrapper });
    await waitFor(() => expect(result.current.jobs.data).toBeDefined());
    await waitFor(() => expect(result.current.libraries.data).toBeDefined());
    const before = calls.filter((call) => call === "GET /api/v1/libraries").length;
    now = { last: { verify: verified("2026-12-04T10:01:00Z") } };
    await act(async () => {
      await result.current.verify.mutateAsync(false);
    });
    expect(calls).toContain("POST /api/admin/verify");
    await waitFor(() => expect(calls.filter((call) => call === "GET /api/v1/libraries")).toHaveLength(before + 1));
  });

  it("say a job ended only when the last of a kind is a new one", () => {
    const one = { last: { verify: verified("a") } };
    expect(jobEnded(one, one)).toBe(false);
    expect(jobEnded({ last: {} }, one)).toBe(true);
    expect(jobEnded(one, { last: { verify: verified("b") } })).toBe(true);
    expect(jobEnded(one, { running, last: one.last })).toBe(false);
  });
});

describe("a change to the watched folders", () => {
  it("is sent to its own route, and the folders are read again", async () => {
    const sent: [string, unknown][] = [];
    serve((path, init) => {
      if (init.method === "POST") {
        sent.push([path, JSON.parse(init.body as string)]);
        return path.endsWith("/remove") ? new Response(null, { status: 204 }) : json({ dir: "/d", library: "family", delete_after_import: true }, 201);
      }
      return json({ folders: [] });
    });
    const { wrapper } = setup();
    const { result } = renderHook(() => useChangeWatch(), { wrapper });
    await act(async () => {
      await result.current.mutateAsync({ action: "add", dir: "/d", library: "family", delete_after_import: true, password: "pw" });
      await result.current.mutateAsync({ action: "change", dir: "/d", delete_after_import: false });
      await result.current.mutateAsync({ action: "remove", dir: "/d" });
    });
    expect(sent).toEqual([
      ["/api/admin/watch", { dir: "/d", library: "family", delete_after_import: true, password: "pw" }],
      ["/api/admin/watch/change", { dir: "/d", delete_after_import: false }],
      ["/api/admin/watch/remove", { dir: "/d" }],
    ]);
  });
});

describe("similar photos", () => {
  const looking = { state: "looking", step: "comparing", progress: { done: 1, total: 4, passed_over: 0 }, kept: 0 };

  it("say how far they are again while they are looked at or wait, and no more once all were", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: unknown = looking;
      const calls = serve(() => json(now));
      const { wrapper } = setup();
      const { result } = renderHook(() => useSimilarState("family", { poll: true }), { wrapper });
      // Intervals are fake, and waitFor checks on one: the answers are let in by a real timeout.
      const pass = (ms: number) =>
        act(async () => {
          await vi.advanceTimersByTimeAsync(ms);
          await new Promise((resolve) => setTimeout(resolve, 20));
        });
      await pass(0);
      expect(calls).toEqual(["GET /api/v1/libraries/family/similar/state"]);
      now = { state: "waiting", waiting: { reason: "backup" }, kept: 0 };
      await pass(3100);
      expect(result.current.data?.state).toBe("waiting");
      now = { state: "done", kept: 2, last_looked: "2026-12-31T14:05:00Z" };
      await pass(3100);
      expect(result.current.data?.state).toBe("done");
      expect(calls).toHaveLength(3);
      await pass(20_000);
      expect(calls).toHaveLength(3);
    } finally {
      vi.useRealTimers();
    }
  });

  it("say it once to a screen that does not ask to follow", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const calls = serve(() => json(looking));
      const { wrapper } = setup();
      const { result } = renderHook(() => useSimilarState("family"), { wrapper });
      await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
      expect(result.current.data?.state).toBe("looking");
      await act(() => vi.advanceTimersByTimeAsync(20_000));
      expect(calls).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("are read 50 groups at a time from the place the last answer gave, and again after a change to the library", async () => {
    const none = { lined_up: 0, same_second: 0, kept_before: 0, raw_pair: 0, not_measured: 0 };
    const calls = serve((path) => json({ groups: [], total: 60, less_certain: none, external: false, ...(path.includes("after=") ? {} : { next: "n/1" }) }));
    const { client, wrapper } = setup();
    const { result } = renderHook(() => useSimilarGroups("family", "copies", "lined_up"), { wrapper });
    await waitFor(() => expect(result.current.hasNextPage).toBe(true));
    await act(async () => {
      await result.current.fetchNextPage();
    });
    const pages = ["GET /api/v1/libraries/family/similar?kind=copies&limit=50&only=lined_up", "GET /api/v1/libraries/family/similar?kind=copies&limit=50&only=lined_up&after=n%2F1"];
    await waitFor(() => expect(result.current.hasNextPage).toBe(false));
    expect(calls).toEqual(pages);
    await act(() => refreshAfterChange(client, "family"));
    expect(calls).toEqual([...pages, ...pages]);
  });
});
