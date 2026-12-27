// How the page talks to the server: typed requests, errors, reachability.
import { useSyncExternalStore } from "react";
import type { Infer, Shape } from "./shapes.ts";

export class ApiError extends Error {
  kind: "network" | "answer";
  status: number;
  retryAfter: number | null;
  loggedOut: boolean;
  /** The answer's `code` (docs/reference/app-contract.md), when it had one. */
  code: string | null = null;

  constructor(
    message: string,
    kind: "network" | "answer",
    status = 0,
    retryAfter: number | null = null,
    loggedOut = false,
  ) {
    super(message);
    this.name = "ApiError";
    this.kind = kind;
    this.status = status;
    this.retryAfter = retryAfter;
    this.loggedOut = loggedOut;
  }
}

// ---- reachability ----------------------------------------------------------

let reachable = true;
const reachListeners = new Set<() => void>();

function setReachable(value: boolean) {
  if (reachable === value) return;
  reachable = value;
  for (const listener of reachListeners) listener();
}

function subscribeReachable(listener: () => void) {
  reachListeners.add(listener);
  return () => {
    reachListeners.delete(listener);
  };
}

/** False after a network error, true after any answer. */
export function useReachable(): boolean {
  return useSyncExternalStore(subscribeReachable, () => reachable);
}

// ---- logged out ------------------------------------------------------------

const loggedOutListeners = new Set<() => void>();

export function onLoggedOut(listener: () => void): () => void {
  loggedOutListeners.add(listener);
  return () => {
    loggedOutListeners.delete(listener);
  };
}

/** For a request not made here (an upload) that was answered 401: the page learns that nobody is logged in. */
export function sessionEnded(): void {
  for (const listener of loggedOutListeners) listener();
}

// ---- leaving for another origin --------------------------------------------

let leaving = false;

/**
 * Sends the page to `url`, on another origin, and nothing more to this one: the server has stopped
 * answering here, so every later request waits for ever instead of failing on the screen while the
 * next page loads.
 */
export function leaveFor(url: string): void {
  leaving = true;
  window.location.assign(url);
}

// ---- originals -------------------------------------------------------------

/**
 * Whether an original that could not be shown only cannot be fetched at the moment. An image or a video that fails does
 * not say why, so its first byte is asked for.
 */
export async function isStorageAway(url: string): Promise<boolean> {
  try {
    const answer = await fetch(url, { credentials: "same-origin", headers: { Range: "bytes=0-0" } });
    // Read to its end, which is a byte or a small picture: a request that is broken off is an error in the browser's log.
    await answer.arrayBuffer();
    return answer.headers.get("Fotela-Code") === "storage_away";
  } catch {
    return false;
  }
}

// ---- requests --------------------------------------------------------------

async function request(method: string, path: string, init: RequestInit): Promise<Response> {
  if (leaving) return new Promise<never>(() => {});
  let response: Response;
  try {
    response = await fetch(path, { ...init, method, credentials: "same-origin" });
  } catch (error) {
    if ((error as { name?: unknown } | null)?.name === "AbortError") throw error;
    setReachable(false);
    throw new ApiError(error instanceof Error ? error.message : "network", "network");
  }
  setReachable(true);
  if (response.ok) return response;
  const loggedOut = response.status === 401 && !(method === "POST" && path === "/api/v1/session");
  let message = `${response.status} ${response.statusText}`;
  let code: string | null = null;
  try {
    const body: unknown = await response.json();
    const sentence = (body as { error?: unknown } | null)?.error;
    if (typeof sentence === "string" && sentence !== "") message = sentence;
    const said = (body as { code?: unknown } | null)?.code;
    if (typeof said === "string" && said !== "") code = said;
  } catch {
    // not JSON
  }
  const seconds = Number(response.headers.get("Retry-After") ?? Number.NaN);
  const error = new ApiError(
    message,
    "answer",
    response.status,
    Number.isFinite(seconds) ? seconds : null,
    loggedOut,
  );
  error.code = code;
  if (loggedOut) for (const listener of loggedOutListeners) listener();
  throw error;
}

async function readBody(response: Response): Promise<unknown> {
  try {
    return await response.json();
  } catch {
    throw new ApiError(`${response.status} ${response.statusText}`, "answer", response.status);
  }
}

// The shape gives the type only: version 1 may add fields, so answers are not checked.
export async function getJson<S extends Shape>(path: string, _shape: S): Promise<Infer<S>> {
  const response = await request("GET", path, { headers: { accept: "application/json" } });
  return (await readBody(response)) as Infer<S>;
}

// The write routes take JSON only and want a header a cross-site form cannot set.
export async function sendJson<S extends Shape>(
  method: "POST" | "DELETE",
  path: string,
  body: unknown,
  shape: S | null,
  options: Pick<RequestInit, "signal" | "keepalive"> = {},
): Promise<Infer<S> | null> {
  const response = await request(method, path, {
    ...options,
    headers: {
      accept: "application/json",
      "content-type": "application/json",
      "X-Fotela-Request": "1",
    },
    body: JSON.stringify(body),
  });
  if (response.status === 204 || shape === null) {
    // Read to its end: an answer left unread keeps its request open until the next page.
    await response.arrayBuffer();
    return null;
  }
  return (await readBody(response)) as Infer<S>;
}
