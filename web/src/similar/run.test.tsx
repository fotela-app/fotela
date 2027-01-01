import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import type { SimilarGroup } from "../api/shapes";
import { pickBy, type Rule, type Take } from "./choice";
import { readGroups, resetRun, useManyRun } from "./run";

type Sent = { op_id: string; keep: string[]; trash: string[] };
let requests: Sent[][] = [];
let restored: string[] = [];
let cleared: string[][] = [];
/** What the next requests to keep meet, in turn: no server, or a wait until it is let go. */
let meets: ("lost" | Promise<void>)[] = [];
let refused = new Set<string>();
let restoreFails = false;
let clearFails = false;

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  requests = [];
  restored = [];
  cleared = [];
  meets = [];
  refused = new Set();
  restoreFails = false;
  clearFails = false;
  resetRun();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const body = JSON.parse(String(init?.body)) as { groups: Sent[]; ids: string[]; op_id: string; args: { assets: string[] } };
      if (path.endsWith("/similar/keep")) {
        requests.push(body.groups);
        const meet = meets.shift();
        if (meet === "lost") throw new TypeError("down");
        await meet;
        return json({
          groups: body.groups.map((g) =>
            refused.has(g.keep[0]!) ? { op_id: g.op_id, kept: false, why: "changed" } : { op_id: g.op_id, kept: true, ...(g.trash.length === 0 || g.keep.length > 1 ? { distinct_id: `D-${g.keep[0]}` } : {}) },
          ),
        });
      }
      if (path.endsWith("/similar/kept/clear")) {
        cleared.push(body.ids);
        if (clearFails) return json({ error: "not now" }, 403);
        return json({ cleared: body.ids.length });
      }
      if (restoreFails) return json({ error: "not now" }, 403);
      restored.push(...body.args.assets);
      return json({ op_id: body.op_id, duplicate: false, left_out: [] });
    }),
  );
});
afterEach(() => {
  cleanup();
  resetRun();
  vi.useRealTimers();
});

const group = (n: number): SimilarGroup => {
  const photo = (asset_id: string, matches: string[]) => ({
    asset_id, v: "v", bytes: 1, mime: "image/jpeg", position: false, video: false, named_faces: 0,
    matches: matches.map((id) => ({ asset_id: id, how: "fingerprint" })),
  });
  const first = `a${n}`;
  return { id: first, kind: "copies", photos: [photo(first, [`b${n}`]), photo(`b${n}`, [])], choices: { recommended: first, largest: first, smallest: first, best: first }, reason: "most_detail", less_certain: [], decided: 0 };
};
const takes = (count: number, rule: Rule = "recommended"): Take[] => Array.from({ length: count }, (_, i) => ({ group: group(i), pick: pickBy(group(i), rule)! }));

function open() {
  const client = createQueryClient();
  return renderHook(useManyRun, { wrapper: ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider> });
}
type Hook = ReturnType<typeof open>["result"];

const start = (hook: Hook, list: Take[]) => act(() => hook.current.start({ slug: "main", kind: "copies", rule: "recommended", takes: list, merge: true }));

/** Starts a run whose first request waits until `release` is called. */
function startHeld(hook: Hook, list: Take[]) {
  let release = () => {};
  meets = [new Promise<void>((resolve) => (release = resolve))];
  let ended = Promise.resolve();
  act(() => {
    ended = hook.current.start({ slug: "main", kind: "copies", takes: list, merge: true });
  });
  return () =>
    act(async () => {
      release();
      await ended;
    });
}

describe("settling many groups", () => {
  it("450 groups go in three requests and each group once", async () => {
    const { result } = open();
    await start(result, takes(450));
    expect(requests.map((r) => r.length)).toEqual([200, 200, 50]);
    expect(new Set(requests.flat().map((g) => g.op_id)).size).toBe(450);
    expect(new Set(requests.flat().map((g) => g.keep[0])).size).toBe(450);
    expect(result.current.run).toMatchObject({ phase: "finished", done: 450, settled: 450, trashed: 450, stopped: false });
  });

  it("a lost answer is asked for again with the same ids", async () => {
    vi.useFakeTimers();
    const { result } = open();
    meets = ["lost", "lost", "lost", "lost"];
    let ended = Promise.resolve();
    act(() => {
      ended = result.current.start({ slug: "main", kind: "copies", takes: takes(201), merge: true });
    });
    for (const [wait, sent] of [[999, 1], [1, 2], [2000, 3], [4000, 4]] as const) {
      await act(() => vi.advanceTimersByTimeAsync(wait));
      expect(requests).toHaveLength(sent);
    }
    await act(() => ended);
    expect(result.current.run).toMatchObject({ phase: "finished", done: 0, stopped: false });
    expect(result.current.run?.error).toBeDefined();
    await act(() => result.current.tryAgain());
    expect(requests).toHaveLength(6);
    for (const again of requests.slice(1, 5)) expect(again).toEqual(requests[0]);
    expect(result.current.run).toMatchObject({ phase: "finished", done: 201, settled: 201 });
    expect(result.current.run?.error).toBeUndefined();
  });

  it("stopping leaves the rest unsent", async () => {
    const { result } = open();
    const release = startHeld(result, takes(450));
    act(() => result.current.stop());
    expect(result.current.run?.phase).toBe("running");
    await release();
    expect(requests).toHaveLength(1);
    expect(result.current.run).toMatchObject({ phase: "finished", stopped: true, done: 200, total: 450 });
  });

  it("a refused group is reported and the others are settled", async () => {
    refused.add("a1");
    const { result } = open();
    await start(result, takes(3));
    expect(result.current.run).toMatchObject({ settled: 2, trashed: 2, done: 3, changed: [["a1", "b1"]] });
  });

  it("undo restores every photo and takes back every decision, after keeping all photos too", async () => {
    const { result } = open();
    await start(result, takes(1100));
    await act(() => result.current.undo());
    expect(restored).toEqual(Array.from({ length: 1100 }, (_, i) => `b${i}`));
    expect(result.current.run?.phase).toBe("undone");

    restored = [];
    await start(result, takes(1100, "all"));
    await act(() => result.current.undo());
    expect(restored).toEqual([]);
    expect(cleared.map((ids) => ids.length)).toEqual([1000, 100]);
    expect(cleared.flat()).toEqual(Array.from({ length: 1100 }, (_, i) => `D-a${i}`));
    expect(result.current.run?.phase).toBe("undone");
  });

  it("undo takes back what was settled though its answer was lost", async () => {
    vi.useFakeTimers();
    const { result } = open();
    meets = ["lost", "lost", "lost", "lost"];
    let ended = Promise.resolve();
    act(() => {
      ended = result.current.start({ slug: "main", kind: "copies", takes: takes(201), merge: true });
    });
    await act(() => vi.advanceTimersByTimeAsync(7000));
    await act(() => ended);
    expect(result.current.run?.error).toBeDefined();
    await act(() => result.current.undo());
    expect(requests).toHaveLength(5);
    expect(requests[4]).toEqual(requests[0]);
    expect(restored).toEqual(Array.from({ length: 200 }, (_, i) => `b${i}`));
    expect(result.current.run?.phase).toBe("undone");
  });

  it("an undo that failed can be pressed again", async () => {
    const { result } = open();
    await start(result, [...takes(1), { group: group(1), pick: pickBy(group(1), "all")! }]);
    restoreFails = true;
    await act(() => result.current.undo());
    expect(result.current.run).toMatchObject({ phase: "finished" });
    expect(result.current.run?.error?.message).toBe("not now");
    expect(cleared).toEqual([]);
    restoreFails = false;
    clearFails = true;
    await act(() => result.current.undo());
    expect(result.current.run?.phase).toBe("finished");
    clearFails = false;
    await act(() => result.current.undo());
    expect(restored).toEqual(["b0", "b0"]);
    expect(cleared).toEqual([["D-a1"], ["D-a1"]]);
    expect(result.current.run?.phase).toBe("undone");
    expect(requests).toHaveLength(1);
  });

  it("a second run does not begin while one runs", async () => {
    const { result } = open();
    const release = startHeld(result, takes(1));
    await start(result, takes(5));
    act(() => result.current.dismiss());
    expect(result.current.run).toMatchObject({ phase: "running", total: 1 });
    await release();
    expect(requests).toHaveLength(1);
    act(() => result.current.dismiss());
    expect(result.current.run).toBeNull();
  });

  it("reading the groups goes to the last page and holds each group once", async () => {
    const asked: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (path: string) => {
      asked.push(path);
      return json(path.includes("after=") ? { groups: [group(2), group(3)] } : { groups: [group(1), group(2)], next: "n" });
    }));
    expect((await readGroups("main", "copies")).map((g) => g.id)).toEqual(["a1", "a2", "a3"]);
    expect(asked).toEqual(["/api/v1/libraries/main/similar?kind=copies&limit=200", "/api/v1/libraries/main/similar?kind=copies&limit=200&after=n"]);
  });
});
