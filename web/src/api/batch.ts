// A selection of any size, sent in chunks of 1,000 with progress, retries, stop and resume.
import { opId } from "./opId.ts";
import { ApiError, sendJson } from "./client.ts";
import { batched } from "./shapes.ts";
import type { Batched } from "./shapes.ts";

export const MAX_BATCH = 1000;

export type BatchOp = "tag.add" | "tag.remove" | "favorite.set" | "album.add" | "album.remove" | "asset.trash" | "asset.restore";
export type Chunk = { opId: string; assets: string[] };
export type BatchPlan = { slug: string; op: BatchOp; args: Record<string, unknown>; chunks: Chunk[]; total: number };

/** Repeated ids dropped (first kept), split into chunks of MAX_BATCH in order, each with its own opId(), made now. */
export function planBatch(slug: string, op: BatchOp, args: Record<string, unknown>, ids: readonly string[]): BatchPlan {
  const unique = [...new Set(ids)];
  const chunks: Chunk[] = [];
  for (let i = 0; i < unique.length; i += MAX_BATCH) {
    chunks.push({ opId: opId(), assets: unique.slice(i, i + MAX_BATCH) });
  }
  return { slug, op, args, chunks, total: unique.length };
}

export type BatchOutcome = {
  /** "done": every chunk answered; "stopped": a chunk could not be sent (see error). */
  status: "done" | "stopped";
  /** Assets changed in the chunks answered by this run: each chunk's size less its left_out. */
  changed: number;
  /** Every left_out of the chunks answered by this run, in order. */
  leftOut: string[];
  /** The index of the first chunk not answered: where "Try again" starts. plan.chunks.length when done. */
  next: number;
  error?: ApiError | Error;
};

export type Send = (slug: string, body: { op_id: string; op: string; args: Record<string, unknown> }) => Promise<Batched>;

const defaultSend: Send = async (slug, body) => {
  const answer = await sendJson("POST", `/api/v1/libraries/${encodeURIComponent(slug)}/batch`, body, batched);
  if (answer === null) throw new Error("the batch answer was empty");
  return answer;
};

const defaultSleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

const RETRY_AFTER_MS = [1000, 2000, 4000];

function worthRetrying(error: unknown): boolean {
  return error instanceof ApiError && (error.kind === "network" || error.status >= 500);
}

export async function runBatch(
  plan: BatchPlan,
  options: { from?: number; onProgress?: (done: number, total: number) => void; send?: Send; sleep?: (ms: number) => Promise<void> } = {},
): Promise<BatchOutcome> {
  const send = options.send ?? defaultSend;
  const sleep = options.sleep ?? defaultSleep;
  const from = options.from ?? 0;
  let done = 0;
  for (let i = 0; i < Math.min(from, plan.chunks.length); i++) done += plan.chunks[i]!.assets.length;
  let changed = 0;
  const leftOut: string[] = [];
  for (let i = from; i < plan.chunks.length; i++) {
    const chunk = plan.chunks[i]!;
    const body = { op_id: chunk.opId, op: plan.op, args: { ...plan.args, assets: chunk.assets } };
    let answer: Batched | undefined;
    let failure: ApiError | Error | undefined;
    for (let attempt = 0; ; attempt++) {
      try {
        answer = await send(plan.slug, body);
        break;
      } catch (error) {
        failure = error instanceof Error ? error : new Error(String(error));
        if (!worthRetrying(error) || attempt >= RETRY_AFTER_MS.length) break;
        await sleep(RETRY_AFTER_MS[attempt]!);
      }
    }
    if (answer === undefined) return { status: "stopped", changed, leftOut, next: i, error: failure };
    changed += chunk.assets.length - answer.left_out.length;
    leftOut.push(...answer.left_out);
    done += chunk.assets.length;
    options.onProgress?.(done, plan.total);
  }
  return { status: "done", changed, leftOut, next: plan.chunks.length };
}
