// The guests' requests. Every address is under /c/ on the page's own origin; the link's token travels only in the header X-Fotela-Link.
import { type Infer, list, mismatch, object, str, bool, type Shape } from "../api/shapes";

let kept: string | null = null;

/** The token of the address's fragment, read once and kept only in memory; the fragment is taken out of the address (the history entry replaced) at once. "" when there was none. */
export function takeToken(): string {
  if (kept !== null) return kept;
  kept = window.location.hash.replace(/^#/, "");
  if (window.location.hash !== "") window.history.replaceState(window.history.state, "", window.location.pathname);
  return kept;
}

/** Forgets the token kept in memory, after it was used. */
export function forgetToken(): void {
  kept = null;
}

const entered = object({ album: str, guests_see: bool, name: str });
const mineList = list(object({ id: str, "version?": str, waiting: bool }));
const albumList = list(object({ id: str, version: str }));

export type Entered = Infer<typeof entered>;
export type MineItem = Infer<typeof mineList>[number];
export type AlbumItem = Infer<typeof albumList>[number];

/** An answer that was not a success: its status and the `code` of its body, when it has one. */
export class GuestError extends Error {
  status: number;
  code: string | null;
  retryAfter: number | null;
  constructor(status: number, code: string | null, retryAfter: number | null) {
    super(`${status}${code === null ? "" : ` ${code}`}`);
    this.status = status;
    this.code = code;
    this.retryAfter = retryAfter;
  }
}

function retryAfter(value: string | null): number | null {
  if (value === null) return null;
  const seconds = Number(value);
  return Number.isFinite(seconds) && seconds >= 0 ? seconds : null;
}

function codeOf(text: string): string | null {
  try {
    const body: unknown = JSON.parse(text);
    if (typeof body === "object" && body !== null && "code" in body && typeof body.code === "string") return body.code;
  } catch {
    // an answer that is not JSON has no code
  }
  return null;
}

async function failure(response: Response): Promise<GuestError> {
  return new GuestError(response.status, codeOf(await response.text()), retryAfter(response.headers.get("Retry-After")));
}

async function read<S extends Shape>(url: string, shape: S, init?: RequestInit): Promise<Infer<S>> {
  const response = await fetch(url, init);
  if (!response.ok) throw await failure(response);
  const body: unknown = await response.json();
  const wrong = mismatch(shape, body);
  if (wrong !== null) throw new Error(`/c answer: ${wrong}`);
  return body as Infer<S>;
}

/** Gives the name to the link; the answer sets the guest's cookie. */
export function enter(token: string, name: string): Promise<Entered> {
  return read("/c/guest", entered, {
    method: "POST",
    headers: { "X-Fotela-Link": token, "Content-Type": "application/json", "X-Fotela-Request": "1" },
    body: JSON.stringify({ name }),
  });
}

/** The files this guest added through this link. */
export function mine(): Promise<MineItem[]> {
  return read("/c/mine", mineList);
}

/** The album's files, when the link lets guests see them. */
export function album(): Promise<AlbumItem[]> {
  return read("/c/album", albumList);
}

export function thumbnail(id: string): string {
  return `/c/t/${encodeURIComponent(id)}/256`;
}

/** What became of one file. */
export type Outcome =
  | { kind: "added" }
  | { kind: "already" }
  | { kind: "notTaken" }
  | { kind: "full" }
  | { kind: "noRoom" }
  | { kind: "slowed"; after: number }
  | { kind: "dropped" }
  | { kind: "failed" }
  | { kind: "reopen" }
  | { kind: "stopped" }
  | { kind: "link"; code: "link_off" | "link_ended" | "link_gone" | "gone" };

/** The most files in flight at once. */
export const AT_ONCE = 3;

let running = 0;
const queued: Array<() => void> = [];
const live = new Set<XMLHttpRequest>();
let stopped = false;

/** Empties the queue; for tests, which leave files unanswered. */
export function forgetQueue(): void {
  running = 0;
  queued.length = 0;
  live.clear();
  stopped = false;
}

/** Sends nothing more: the files in flight are cut and the ones waiting for their turn are never sent (the link stopped working). */
export function stopSending(): void {
  stopped = true;
  for (const request of live) request.abort();
  live.clear();
  for (const go of queued.splice(0)) go();
}

function turn(): Promise<void> {
  if (running < AT_ONCE) {
    running += 1;
    return Promise.resolve();
  }
  return new Promise((go) => queued.push(go));
}

function done(): void {
  if (stopped) return;
  const next = queued.shift();
  if (next) next();
  else running -= 1;
}

function outcomeOf(status: number, text: string, header: string | null): Outcome {
  const code = codeOf(text);
  if (status === 200 || status === 201) {
    let word = "";
    try {
      const body: unknown = JSON.parse(text);
      if (typeof body === "object" && body !== null) {
        const found = "outcome" in body ? body.outcome : "status" in body ? body.status : "";
        if (typeof found === "string") word = found;
      }
    } catch {
      // the word stays empty
    }
    // `already_there`: the library had it (in the trash, waiting, or through a link that reviews), so nothing was stored.
    if (word === "already_there" || word === "duplicate") return { kind: "already" };
    return { kind: "added" };
  }
  if (status === 401) return { kind: "reopen" };
  if (status === 404) return { kind: "link", code: "gone" };
  if (status === 415) return { kind: "notTaken" };
  if (status === 507) return { kind: "noRoom" };
  if (status === 429) return { kind: "slowed", after: retryAfter(header) ?? 5 };
  if (status === 403) {
    if (code === "link_off" || code === "link_ended" || code === "link_gone") return { kind: "link", code };
    return { kind: "full" };
  }
  return { kind: "failed" };
}

function post(file: File, guestName: string, onProgress: (percent: number) => void): Promise<Outcome> {
  return new Promise((resolve) => {
    const request = new XMLHttpRequest();
    request.open("POST", "/c/uploads");
    // The server takes a change without a session only from a page that says it is one (as the page's own requests do).
    request.setRequestHeader("X-Fotela-Request", "1");
    request.setRequestHeader("Fotela-Name", encodeURIComponent(file.name));
    request.setRequestHeader("Fotela-Guest-Name", encodeURIComponent(guestName));
    request.setRequestHeader("Upload-Complete", "?1");
    request.upload.onprogress = (event) => {
      if (event.lengthComputable && event.total > 0) onProgress(Math.min(100, Math.floor((event.loaded * 100) / event.total)));
    };
    const end = (outcome: Outcome) => {
      live.delete(request);
      resolve(outcome);
    };
    request.onload = () => end(outcomeOf(request.status, request.responseText, request.getResponseHeader("Retry-After")));
    request.onerror = () => end({ kind: "dropped" });
    request.onabort = () => end({ kind: "dropped" });
    request.ontimeout = () => end({ kind: "dropped" });
    live.add(request);
    request.send(file);
  });
}

/** Sends one file whole, after its turn (three at a time). `onProgress` is called with 0 when it starts and then with the percent sent. */
export async function send(file: File, guestName: string, onProgress: (percent: number) => void): Promise<Outcome> {
  await turn();
  if (stopped) return { kind: "stopped" };
  try {
    onProgress(0);
    const outcome = await post(file, guestName, onProgress);
    // The link stopped working: nothing waiting for its turn is sent.
    if (outcome.kind === "link") stopSending();
    return outcome;
  } finally {
    done();
  }
}
