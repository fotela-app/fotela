// One file, one request: the upload interface (docs/architecture/uploads.md §30.1) as the page uses it.

/** What became of one file. */
export type Answer =
  /** In the library now; `already`: it was there before (or in the trash, and is back). */
  | { kind: "in"; assetId: string; already: boolean }
  /** The first half of a Live Photo: kept until the other comes. */
  | { kind: "held" }
  /** The server does not want it, and why, in its own words. */
  | { kind: "refused"; why: string }
  /** Not now; `behind`: too much waits to be moved to the storage of the originals. */
  | { kind: "busy"; seconds: number; behind: boolean }
  | { kind: "loggedOut" }
  | { kind: "notAllowed" }
  | { kind: "full" }
  | { kind: "tooLarge" }
  | { kind: "failed" }
  /** No answer came: the connection, or a file that can no longer be read. */
  | { kind: "lost" }
  | { kind: "stopped" };

export type Sending = { answer: Promise<Answer>; stop(): void };

function read(request: XMLHttpRequest): Answer {
  const status = request.status;
  let body: { error?: unknown } | null = null;
  try {
    body = JSON.parse(request.responseText) as { error?: unknown } | null;
  } catch {
    // an answer that is not JSON says only its status
  }
  if (status >= 200 && status < 300) {
    const outcome = request.getResponseHeader("Fotela-Outcome");
    if (outcome === "held") return { kind: "held" };
    const assetId = request.getResponseHeader("Fotela-Asset");
    return assetId === null ? { kind: "failed" } : { kind: "in", assetId, already: outcome === "duplicate" };
  }
  if (status === 401) return { kind: "loggedOut" };
  if (status === 403 || status === 404) return { kind: "notAllowed" };
  if (status === 413) return { kind: "tooLarge" };
  if (status === 422) return { kind: "refused", why: typeof body?.error === "string" ? body.error : "" };
  if (status === 503 || status === 429) {
    const seconds = Number(request.getResponseHeader("Retry-After") ?? Number.NaN);
    return { kind: "busy", seconds: Number.isFinite(seconds) && seconds > 0 ? seconds : 10, behind: request.getResponseHeader("Fotela-Code") === "storage_behind" };
  }
  if (status === 507) return { kind: "full" };
  // A proxy that got no answer from the server, or not one it understood.
  if (status === 502 || status === 504) return { kind: "lost" };
  return { kind: "failed" };
}

/**
 * Sends one file whole. `group` marks the two halves of a Live Photo. No `Upload-Complete` header: only a client that
 * sends one is told with a `104` that it may resume, and nginx takes a `104` for the final answer (§30.8).
 */
export function send(slug: string, file: File, group: string | null, onSent: (bytes: number) => void): Sending {
  const request = new XMLHttpRequest();
  const answer = new Promise<Answer>((resolve) => {
    request.open("POST", `/api/v1/libraries/${encodeURIComponent(slug)}/uploads`);
    request.setRequestHeader("X-Fotela-Request", "1");
    request.setRequestHeader("Fotela-Name", encodeURIComponent(file.name));
    if (group !== null) {
      request.setRequestHeader("Fotela-Group", group);
      request.setRequestHeader("Fotela-Parts", "2");
    }
    request.upload.onprogress = (event) => onSent(Math.min(event.loaded, file.size));
    request.onload = () => resolve(read(request));
    request.onerror = () => resolve({ kind: "lost" });
    request.ontimeout = () => resolve({ kind: "lost" });
    request.onabort = () => resolve({ kind: "stopped" });
    request.send(file);
  });
  return { answer, stop: () => request.abort() };
}

/** Whether the file can still be read: one moved or changed since it was chosen fails as a lost connection does. */
export async function readable(file: File): Promise<boolean> {
  try {
    await file.slice(0, 1).arrayBuffer();
    return true;
  } catch {
    return false;
  }
}
