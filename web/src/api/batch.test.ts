import { describe, expect, it, vi } from "vitest";
import { ApiError } from "./client.ts";
import { MAX_BATCH, planBatch, runBatch } from "./batch.ts";
import type { Send } from "./batch.ts";

const ids = (n: number, from = 0) => Array.from({ length: n }, (_, i) => `a${from + i}`);
const answer = (op_id: string, left_out: string[] = [], duplicate = false) => ({ op_id, duplicate, left_out });
const network = () => new ApiError("down", "network");
const sleeper = () => vi.fn(async (_ms: number) => {});

describe("planBatch", () => {
  it("drops repeats and splits 2,500 ids into chunks of 1,000, 1,000 and 490, each with its own id", () => {
    const all = [...ids(2490), ...ids(10)];
    const plan = planBatch("main", "tag.add", { tag: "x" }, all);
    expect(plan.chunks.map((c) => c.assets.length)).toEqual([MAX_BATCH, MAX_BATCH, 490]);
    expect(plan.total).toBe(2490);
    expect(new Set(plan.chunks.map((c) => c.opId)).size).toBe(3);
    expect(plan.chunks[0]!.assets[0]).toBe("a0");
  });
});

describe("runBatch", () => {
  it("reports progress after each chunk", async () => {
    const plan = planBatch("main", "asset.trash", {}, ids(2500));
    const send: Send = async (_s, body) => answer(body.op_id);
    const seen: [number, number][] = [];
    const out = await runBatch(plan, { send, sleep: sleeper(), onProgress: (d, t) => seen.push([d, t]) });
    expect(seen).toEqual([[1000, 2500], [2000, 2500], [2500, 2500]]);
    expect(out).toMatchObject({ status: "done", changed: 2500, next: 3, leftOut: [] });
  });

  it("sends the same op_id again after two network failures and goes on", async () => {
    const plan = planBatch("main", "favorite.set", { value: true }, ids(1500));
    const bodies: string[] = [];
    let n = 0;
    const send: Send = async (_s, body) => {
      bodies.push(JSON.stringify(body));
      if (++n <= 2) throw network();
      return answer(body.op_id);
    };
    const sleep = sleeper();
    const out = await runBatch(plan, { send, sleep });
    expect(out.status).toBe("done");
    expect(bodies.slice(0, 3).every((b) => b === bodies[0])).toBe(true);
    expect(JSON.parse(bodies[0]!).op_id).toBe(plan.chunks[0]!.opId);
    expect(bodies).toHaveLength(4);
    expect(sleep.mock.calls.map((c) => c[0])).toEqual([1000, 2000]);
  });

  it("stops after four failures with next at that chunk", async () => {
    const plan = planBatch("main", "tag.add", { tag: "x" }, ids(1500));
    let n = 0;
    const send: Send = async (_s, body) => {
      if (n++ < 1) return answer(body.op_id);
      throw new ApiError("bad gateway", "answer", 502);
    };
    const sleep = sleeper();
    const out = await runBatch(plan, { send, sleep });
    expect(out.status).toBe("stopped");
    expect(out.next).toBe(1);
    expect(out.changed).toBe(1000);
    expect(out.error).toBeInstanceOf(ApiError);
    expect(n).toBe(5);
    expect(sleep.mock.calls.map((c) => c[0])).toEqual([1000, 2000, 4000]);
  });

  it("stops at once on a 400 without retrying", async () => {
    const plan = planBatch("main", "tag.add", { tag: "" }, ids(10));
    const send = vi.fn<Send>(async () => {
      throw new ApiError("refused", "answer", 400);
    });
    const sleep = sleeper();
    const out = await runBatch(plan, { send, sleep });
    expect(out).toMatchObject({ status: "stopped", next: 0, changed: 0 });
    expect(send).toHaveBeenCalledTimes(1);
    expect(sleep).not.toHaveBeenCalled();
  });

  it("resumes from next and sends only the rest with their original ids", async () => {
    const plan = planBatch("main", "tag.add", { tag: "x" }, ids(2500));
    let fail = true;
    const sent: { op_id: string; assets: unknown }[] = [];
    const send: Send = async (_s, body) => {
      if (fail && body.op_id === plan.chunks[1]!.opId) throw new ApiError("no", "answer", 403);
      sent.push({ op_id: body.op_id, assets: body.args.assets });
      return answer(body.op_id);
    };
    const first = await runBatch(plan, { send, sleep: sleeper() });
    expect(first.next).toBe(1);
    fail = false;
    sent.length = 0;
    const seen: number[] = [];
    const second = await runBatch(plan, { send, sleep: sleeper(), from: first.next, onProgress: (d) => seen.push(d) });
    expect(sent.map((s) => s.op_id)).toEqual([plan.chunks[1]!.opId, plan.chunks[2]!.opId]);
    expect(sent[0]!.assets).toEqual(plan.chunks[1]!.assets);
    expect(seen).toEqual([2000, 2500]);
    expect(second).toMatchObject({ status: "done", next: 3, changed: 1500 });
  });

  it("adds up changed and left_out, and counts a duplicate answer like a first one", async () => {
    const plan = planBatch("main", "album.add", { album_id: "A" }, ids(1500));
    const send: Send = async (_s, body) =>
      body.op_id === plan.chunks[0]!.opId ? answer(body.op_id, ["a1", "a2"]) : answer(body.op_id, ["a1200"], true);
    const out = await runBatch(plan, { send, sleep: sleeper() });
    expect(out.changed).toBe(1500 - 3);
    expect(out.leftOut).toEqual(["a1", "a2", "a1200"]);
  });
});
