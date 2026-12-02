// Runs a batch with runBatch and holds its state in a module-level store, so the bar and the result line
// (rendered in two places) see the same run.
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { planBatch, runBatch, type BatchOp, type BatchOutcome, type BatchPlan } from "../api/batch";
import { refreshAfterChange } from "../api/queries";
import { selection } from "./selection";

export type BatchRun = {
  verb: "favourite" | "unfavourite" | "tag" | "untag" | "addToAlbum" | "removeFromAlbum" | "trash";
  done: number;
  total: number;
  /** Set when finished or stopped. */
  outcome?: BatchOutcome;
  /** File names of left-out assets the page knew (from selection.item(id)?.name). */
  leftOutNames: string[];
};

let run: BatchRun | null = null;
let plan: BatchPlan | null = null;
let going = false;
const listeners = new Set<() => void>();

function set(next: BatchRun | null) {
  run = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

async function execute(client: QueryClient, current: BatchPlan, verb: BatchRun["verb"], from: number, prior: BatchOutcome | null) {
  going = true;
  let before = 0;
  for (let i = 0; i < Math.min(from, current.chunks.length); i++) before += current.chunks[i]!.assets.length;
  set({ verb, done: before, total: current.total, leftOutNames: [] });
  const outcome = await runBatch(current, {
    from,
    onProgress: (done, total) => set({ verb, done, total, leftOutNames: [] }),
  });
  const merged: BatchOutcome = {
    ...outcome,
    changed: (prior?.changed ?? 0) + outcome.changed,
    leftOut: [...(prior?.leftOut ?? []), ...outcome.leftOut],
  };
  const leftOutNames = merged.leftOut.flatMap((id) => {
    const name = selection.item(id)?.name;
    return name === undefined ? [] : [name];
  });
  const done = merged.status === "done" ? current.total : (run?.done ?? before);
  set({ verb, done, total: current.total, outcome: merged, leftOutNames });
  going = false;
  void refreshAfterChange(client, current.slug);
  if (merged.status === "done") selection.clear();
}

export function useBatch() {
  const client = useQueryClient();
  const current = useSyncExternalStore(subscribe, () => run);
  return {
    run: current,
    async start(verb: BatchRun["verb"], slug: string, op: BatchOp, args: Record<string, unknown>, ids: string[]): Promise<void> {
      if (going || ids.length === 0) return;
      plan = planBatch(slug, op, args, ids);
      await execute(client, plan, verb, 0, null);
    },
    /** Resend the chunks not answered, with their same ids. */
    async tryAgain(): Promise<void> {
      if (going || plan === null || run?.outcome?.status !== "stopped") return;
      await execute(client, plan, run.verb, run.outcome.next, run.outcome);
    },
    dismiss(): void {
      if (going) return;
      plan = null;
      set(null);
    },
  };
}

/** For tests: forget any run. */
export function resetBatch(): void {
  going = false;
  plan = null;
  set(null);
}
