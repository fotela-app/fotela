// The answers about faces on their way to the server: one queue for the page, sent one record at a time in the
// order they were given, so that an undo always lands after what it takes back. The screen never waits for it.
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import { ApiError, onLoggedOut, sendJson } from "../api/client";
import { submitted } from "../api/shapes";
import type { FaceRecord } from "./answers";

export type Send = (slug: string, record: FaceRecord) => Promise<unknown>;

export type OutboxState = {
  /** Records not answered yet, the first of them being sent. */
  waiting: number;
  /** Why sending stopped: a record that still failed after its resends. "Try again" sends it again, with its op_id. */
  stopped: ApiError | Error | null;
  /** The server's sentence for the last record it refused; that record is dropped and the rest go on. */
  refused: string | null;
  /** When the server last answered a record (`Date.now()`), 0 before: what was read before then may not show it. */
  sentAt: number;
};

/** A network error or 5xx is sent again after 1, 2 and 4 s, with the same op_id, so a lost answer is recorded once. */
const RETRY_AFTER_MS = [1000, 2000, 4000];

const retryable = (error: unknown) => error instanceof ApiError && (error.kind === "network" || error.status >= 500 || error.status === 429);
/** Logged out: nothing more can be sent, and nothing is dropped. */
const stopsAtOnce = (error: unknown) => error instanceof ApiError && error.status === 401;

const defaultSend: Send = (slug, { op_id, op, args }) =>
  sendJson("POST", `/api/v1/libraries/${encodeURIComponent(slug)}/ops`, { op_id, op, args }, submitted);

const defaultSleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Each time the queue empties, the libraries it sent to, so that what they show is read again. */
type Drained = (slugs: string[]) => void;

export function createOutbox({ send = defaultSend, sleep = defaultSleep }: { send?: Send; sleep?: (ms: number) => Promise<void> } = {}) {
  let queue: { slug: string; record: FaceRecord }[] = [];
  let state: OutboxState = { waiting: 0, stopped: null, refused: null, sentAt: 0 };
  let going = false;
  // Cleared by clear(): a run that was going stops at its next step and records nothing more.
  let generation = 0;
  const touched = new Set<string>();
  const listeners = new Set<() => void>();
  let drained: Drained = () => {};

  const set = (next: Partial<OutboxState>) => {
    state = { ...state, waiting: queue.length, ...next };
    for (const listener of listeners) listener();
  };

  async function sendOne(slug: string, record: FaceRecord): Promise<void> {
    for (let attempt = 0; ; attempt++) {
      try {
        await send(slug, record);
        return;
      } catch (error) {
        if (!retryable(error) || attempt >= RETRY_AFTER_MS.length) throw error;
        await sleep(RETRY_AFTER_MS[attempt]!);
      }
    }
  }

  async function drain(): Promise<void> {
    if (going) return;
    going = true;
    const mine = generation;
    while (queue.length > 0 && state.stopped === null) {
      const { slug, record } = queue[0]!;
      try {
        await sendOne(slug, record);
        if (mine !== generation) return;
        queue.shift();
        touched.add(slug);
        set({ sentAt: Date.now() });
      } catch (error) {
        if (mine !== generation) return;
        if (retryable(error) || stopsAtOnce(error)) {
          set({ stopped: error instanceof Error ? error : new Error(String(error)) });
        } else {
          // Refused (the face or the person is gone, say): the rest still mean what they meant.
          queue.shift();
          touched.add(slug);
          set({ refused: error instanceof Error ? error.message : String(error), sentAt: Date.now() });
        }
      }
    }
    going = false;
    if (queue.length === 0 && touched.size > 0) {
      const slugs = [...touched];
      touched.clear();
      drained(slugs);
    }
  }

  return {
    state: () => state,
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    onDrained(callback: Drained): void {
      drained = callback;
    },
    /** Adds the records to the end of the queue, and sends. */
    enqueue(slug: string, records: readonly FaceRecord[]): void {
      if (records.length === 0) return;
      queue.push(...records.map((record) => ({ slug, record })));
      set({ refused: null });
      void drain();
    },
    /** Sends again from the record that stopped, with the same op_ids. */
    tryAgain(): void {
      if (state.stopped === null) return;
      set({ stopped: null });
      void drain();
    },
    /** Forgets everything waiting: the next person to log in sends none of it. */
    clear(): void {
      generation++;
      going = false;
      queue = [];
      touched.clear();
      set({ stopped: null, refused: null });
    },
  };
}

export type Outbox = ReturnType<typeof createOutbox>;

let outbox: Outbox = createOutbox();
let client: QueryClient | null = null;

/** What a face answer may change: the library's people, its queue and counts, the photos of a person, an asset's faces. */
function refresh(slugs: string[]): void {
  if (client === null) return;
  for (const slug of slugs) {
    void client.invalidateQueries({ queryKey: ["faces", slug] });
    void client.invalidateQueries({ queryKey: ["collection", slug] });
  }
  void client.invalidateQueries({ queryKey: ["asset"] });
}

function wire(box: Outbox): Outbox {
  box.onDrained(refresh);
  return box;
}
wire(outbox);
onLoggedOut(() => outbox.clear());

/** The page's one queue of face answers. */
export function useOutbox() {
  const queryClient = useQueryClient();
  useEffect(() => {
    client = queryClient;
  }, [queryClient]);
  const state = useSyncExternalStore(outbox.subscribe, outbox.state);
  return {
    state,
    send: (slug: string, records: readonly FaceRecord[]) => outbox.enqueue(slug, records),
    tryAgain: () => outbox.tryAgain(),
  };
}

/** For tests: a fresh queue, sending with `options`. */
export function resetOutbox(options: Parameters<typeof createOutbox>[0] = {}): void {
  outbox.clear();
  outbox = wire(createOutbox(options));
}
