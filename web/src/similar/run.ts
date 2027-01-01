// Settling many groups, 200 at a time, and taking it back.
import type { LessCertain, SimilarKind } from "../api/queries";
import type { SimilarGroup } from "../api/shapes";
import type { Rule, Take } from "./choice";

export type ManyRun = {
  slug: string;
  kind: SimilarKind;
  rule: Rule | undefined;
  total: number;
  done: number;
  settled: number;
  trashed: number;
  /** The groups the server refused, by the photos they held. */
  changed: string[][];
  phase: "running" | "finished" | "undoing" | "undone";
  stopped: boolean;
  error?: Error;
};

const missing = () => new Error("not written yet");

export function readGroups(_slug: string, _kind: SimilarKind, _only?: LessCertain): Promise<SimilarGroup[]> {
  return Promise.reject(missing());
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
  const fail = () => Promise.reject(missing());
  return { run: null, start: fail, stop: () => undefined, tryAgain: fail, undo: fail, dismiss: () => undefined };
}

/** For tests. */
export function resetRun(): void {}
