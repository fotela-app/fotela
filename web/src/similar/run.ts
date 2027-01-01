// Settling many groups, 200 at a time, and taking it back. The run is held in a module-level store, so it
// goes on while the person looks at another page.
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { planBatch, runBatch } from "../api/batch";
import { ApiError, sendJson } from "../api/client";
import { opId } from "../api/opId";
import { keepSimilar, readSimilarPage, refreshAfterChange, type KeepGroup, type LessCertain, type SimilarKind } from "../api/queries";
import { similarCleared, type SimilarAnswer, type SimilarGroup } from "../api/shapes";
import { keepOf, type Rule, type Take } from "./choice";

export type ManyRun = {
  slug: string;
  kind: SimilarKind;
  rule: Rule | undefined;
  total: number;
  done: number;
  settled: number;
  trashed: number;
  /** Whether a kept photo may have gained something, which Undo leaves. */
  merged: boolean;
  /** The groups the server refused, by the photos they held. */
  changed: string[][];
  phase: "running" | "finished" | "undoing" | "undone";
  stopped: boolean;
  error?: Error;
};

const PER_REQUEST = 200;
const IDS_PER_CLEAR = 1000;
const RETRY_AFTER_MS = [1000, 2000, 4000];

export async function readGroups(slug: string, kind: SimilarKind, only?: LessCertain): Promise<SimilarGroup[]> {
  const groups = new Map<string, SimilarGroup>();
  let after: string | undefined;
  do {
    const page = await readSimilarPage(slug, kind, only, after, PER_REQUEST);
    for (const group of page.groups) if (!groups.has(group.id)) groups.set(group.id, group);
    after = page.next;
  } while (after !== undefined);
  return [...groups.values()];
}

type Job = {
  client: QueryClient;
  /** Made once, so that a request sent again is the same request. */
  requests: KeepGroup[][];
  /** The first request not answered. */
  next: number;
  /** Whether that request was sent and its answer lost, so that the server may have done it. */
  inDoubt: boolean;
  /** The photos of each group, by its op_id. */
  photos: Map<string, string[]>;
  trashed: string[];
  distinct: string[];
  stopping: boolean;
  undoing: boolean;
};

let run: ManyRun | null = null;
let job: Job | null = null;
const listeners = new Set<() => void>();

function set(next: ManyRun | null) {
  run = next;
  for (const listener of listeners) listener();
}

function patch(change: Partial<ManyRun>) {
  if (run !== null) set({ ...run, ...change });
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

const busy = () => run?.phase === "running" || run?.phase === "undoing";

const asError = (error: unknown) => (error instanceof Error ? error : new Error(String(error)));

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** `null` when the run was stopped, or forgotten, while waiting to send again. */
async function answered(current: Job, groups: KeepGroup[]): Promise<SimilarAnswer | null> {
  for (let attempt = 0; ; attempt++) {
    try {
      const answer = await keepSimilar(run!.slug, groups);
      current.inDoubt = false;
      return answer;
    } catch (error) {
      const again = error instanceof ApiError && (error.kind === "network" || error.status >= 500);
      current.inDoubt ||= again;
      if (!again || attempt >= RETRY_AFTER_MS.length) throw error;
      await sleep(RETRY_AFTER_MS[attempt]!);
      if (current.stopping || job !== current) return null;
    }
  }
}

function take(current: Job, sent: KeepGroup[], answer: SimilarAnswer) {
  let { settled, trashed, merged } = run!;
  const changed = [...run!.changed];
  for (const one of answer.groups) {
    const group = sent.find((g) => g.op_id === one.op_id);
    if (group === undefined) continue;
    if (!one.kept) {
      changed.push(current.photos.get(one.op_id)!);
      continue;
    }
    settled += 1;
    trashed += group.trash.length;
    merged ||= group.merge;
    current.trashed.push(...group.trash);
    if (one.distinct_id !== undefined) current.distinct.push(one.distinct_id);
  }
  patch({ done: run!.done + sent.length, settled, trashed, merged, changed });
}

async function send(current: Job) {
  let error: Error | undefined;
  while (!current.stopping && current.next < current.requests.length) {
    const groups = current.requests[current.next]!;
    let answer: SimilarAnswer | null;
    try {
      answer = await answered(current, groups);
    } catch (failure) {
      error = asError(failure);
      break;
    }
    if (job !== current) return;
    if (answer === null) break;
    current.next += 1;
    take(current, groups, answer);
  }
  if (job !== current) return;
  const slug = run!.slug;
  patch({ phase: "finished", stopped: current.stopping && current.next < current.requests.length, error });
  void refreshAfterChange(current.client, slug);
}

/** Both steps every time: what was done already is not done twice. */
async function takeBack(current: Job) {
  const slug = run!.slug;
  current.undoing = true;
  patch({ phase: "undoing", error: undefined });
  let error: Error | undefined;
  try {
    if (current.inDoubt) {
      // Asked once more, the server says what it did, which is what there is to take back.
      current.stopping = false;
      const groups = current.requests[current.next]!;
      const answer = await answered(current, groups);
      if (answer === null) return;
      current.next += 1;
      take(current, groups, answer);
    }
    const restored = await runBatch(planBatch(slug, "asset.restore", {}, current.trashed));
    if (restored.status === "stopped") throw restored.error;
    for (let i = 0; i < current.distinct.length; i += IDS_PER_CLEAR) {
      const ids = current.distinct.slice(i, i + IDS_PER_CLEAR);
      await sendJson("POST", `/api/v1/libraries/${encodeURIComponent(slug)}/similar/kept/clear`, { ids }, similarCleared);
    }
  } catch (failure) {
    error = asError(failure);
  }
  if (job !== current) return;
  patch({ phase: error === undefined ? "undone" : "finished", error });
  void refreshAfterChange(current.client, slug);
}

type Running = {
  run: ManyRun | null;
  start(o: { slug: string; kind: SimilarKind; rule?: Rule; takes: Take[]; merge: boolean }): Promise<void>;
  stop(): void;
  tryAgain(): Promise<void>;
  undo(): Promise<void>;
  dismiss(): void;
};

/** The one run of the page, which goes on when the person looks at another page of it. */
export function useManyRun(): Running {
  const client = useQueryClient();
  const current = useSyncExternalStore(subscribe, () => run);
  return {
    run: current,
    async start({ slug, kind, rule, takes, merge }) {
      if (busy()) return;
      const photos = new Map<string, string[]>();
      const groups = takes.map(({ group, pick }) => {
        const id = opId();
        photos.set(id, group.photos.map((photo) => photo.asset_id));
        return keepOf(group, pick, merge, id);
      });
      const requests: KeepGroup[][] = [];
      for (let i = 0; i < groups.length; i += PER_REQUEST) requests.push(groups.slice(i, i + PER_REQUEST));
      job = { client, requests, next: 0, inDoubt: false, photos, trashed: [], distinct: [], stopping: false, undoing: false };
      set({ slug, kind, rule, total: groups.length, done: 0, settled: 0, trashed: 0, merged: false, changed: [], phase: "running", stopped: false });
      await send(job);
    },
    stop() {
      if (job !== null && run?.phase === "running") job.stopping = true;
    },
    async tryAgain() {
      if (job === null || busy() || run?.error === undefined) return;
      // After an undo that failed, going on with the run would work against it.
      if (job.undoing) return takeBack(job);
      job.stopping = false;
      patch({ phase: "running", stopped: false, error: undefined });
      await send(job);
    },
    async undo() {
      if (job === null || run?.phase !== "finished") return;
      await takeBack(job);
    },
    dismiss() {
      if (busy()) return;
      job = null;
      set(null);
    },
  };
}

/** For tests: forget any run. */
export function resetRun(): void {
  job = null;
  set(null);
}
