// Chromium through playwright-core, and pages that remember everything that went wrong.
import { type BrowserContext, type BrowserContextOptions, chromium, type Page, type Request } from "playwright-core";

/**
 * An answer, or a request the page itself gave up (a video that was left), that is as it should be; or another origin
 * the person is sent to and comes back from.
 */
export type Allowed = { path: RegExp; status: number | "aborted" } | { elsewhere: string };

type Entry = { kind: string; text: string; path?: string; status?: number };

/**
 * Allowed on every page: the page asks whether a library has faces on every screen, and 404 is how the server says
 * that faces are not for this account (or that it has none).
 */
const ALWAYS: Allowed[] = [{ path: /^\/api\/v1\/libraries\/[^/]+\/faces$/, status: 404 }];

/**
 * What a screen of photos or settings reads again when its session has ended elsewhere and the window gets the focus
 * back: each read is answered 401, which is how the page learns it. A new query the frame keeps on screen belongs here.
 */
export const LOGGED_OUT: Allowed[] = [
  { path: /^\/api\/v1\/libraries$/, status: 401 },
  { path: /^\/api\/v1\/shared$/, status: 401 },
  { path: /^\/api\/v1\/libraries\/[^/]+\/(timeline|months(\/\d{4}-\d{2})?|faces|similar\/state)$/, status: 401 },
  { path: /^\/api\/libraries\/[^/]+\/time-zone$/, status: 401 },
  // The sidebar's albums.
  { path: /^\/api\/v1\/libraries\/[^/]+\/albums$/, status: 401 },
  // The foot of an administrator's sidebar: how the server stands.
  { path: /^\/api\/(backup|watch|admin\/server|admin\/search\/model)$/, status: 401 },
];

export type Recorder = {
  console(type: string, text: string, url?: string): void;
  pageError(text: string): void;
  violation(text: string): void;
  request(url: string): void;
  response(url: string, status: number): void;
  failed(url: string, why: string): void;
  /** What was recorded and is not allowed, one line each. */
  unexpected(allow?: Allowed[]): string[];
  clear(): void;
};

function pathOf(url: string): string {
  try {
    return new URL(url).pathname;
  } catch {
    return url;
  }
}

/** The records of one page; no browser in it, so that it can be tried alone. */
export function makeRecorder(origin: string): Recorder {
  let entries: Entry[] = [];
  const add = (entry: Entry) => entries.push(entry);
  return {
    console(type, text, url) {
      if (type === "error" || type === "warning") add({ kind: `console ${type}`, text, path: url === undefined ? undefined : pathOf(url) });
    },
    pageError: (text) => add({ kind: "page error", text }),
    violation: (text) => add({ kind: "policy violation", text }),
    request(url) {
      if (/^(data|blob|about):/.test(url)) return;
      let found: string;
      try {
        found = new URL(url).origin;
      } catch {
        found = url;
      }
      if (found !== new URL(origin).origin) add({ kind: "request elsewhere", text: url });
    },
    response(url, status) {
      if (status >= 400) add({ kind: "bad answer", text: `${status} ${pathOf(url)}`, path: pathOf(url), status });
    },
    failed: (url, why) => add({ kind: "failed request", text: `${pathOf(url)}: ${why}`, path: pathOf(url) }),
    unexpected(allow = []) {
      const left = entries.filter((entry) => {
        for (const one of [...ALWAYS, ...allow]) {
          if ("elsewhere" in one) {
            if (entry.kind === "request elsewhere" && new URL(entry.text).origin === one.elsewhere) return false;
            continue;
          }
          if (entry.kind === "bad answer" && entry.status === one.status && one.path.test(entry.path ?? "")) return false;
          if (entry.kind === "failed request" && one.status === "aborted" && entry.text.includes("ERR_ABORTED") && one.path.test(entry.path ?? "")) return false;
          // Chromium also reports an allowed answer as a console error.
          if (entry.kind.startsWith("console") && entry.path !== undefined && one.path.test(entry.path) && entry.text.includes(`status of ${one.status}`)) {
            return false;
          }
        }
        return true;
      });
      return left.map((entry) => `${entry.kind}: ${entry.text}`);
    },
    clear() {
      entries = [];
    },
  };
}

/**
 * Tells which requests were dropped because the page was left: those still open when another document was asked for,
 * and those the old one made until the new one took its place. A browser reports them as failed; nobody waits for them.
 */
export function makeLeaving<R extends object>() {
  const open = new Set<R>();
  const left = new WeakSet<R>();
  let going: R | undefined;
  return {
    asked(request: R, document: boolean) {
      if (document) {
        for (const one of open) left.add(one);
        going = request;
      } else if (going !== undefined) left.add(request);
      open.add(request);
    },
    arrived() {
      going = undefined;
    },
    finished: (request: R) => void open.delete(request),
    /** Whether `request`, which failed, was dropped by leaving. A document that failed (a download does) leaves the old one there. */
    dropped(request: R): boolean {
      open.delete(request);
      if (request === going) going = undefined;
      return left.has(request);
    },
  };
}

export type RecordingPage = Page & { expectClean(allow?: Allowed[]): void; recorder: Recorder; label: string };

export type Opened = {
  /** A browser context whose pages are held to the server at `origin`. */
  context(origin: string, options?: BrowserContextOptions): Promise<{ pw: BrowserContext; origin: string }>;
  close(): Promise<void>;
};

const HOW = "no browser could be started; install one with: npx playwright-core install chromium (or pass --channel chrome)";

export async function open(options: { channel?: string; headed?: boolean } = {}): Promise<Opened> {
  const headless = options.headed !== true;
  const tries = options.channel !== undefined ? [options.channel] : [undefined, "chrome"];
  const failures: string[] = [];
  for (const channel of tries) {
    try {
      const browser = await chromium.launch({ headless, ...(channel === undefined ? {} : { channel }) });
      return {
        context: async (origin, contextOptions) => ({ pw: await browser.newContext(contextOptions), origin }),
        close: () => browser.close(),
      };
    } catch (error) {
      failures.push(`${channel ?? "bundled chromium"}: ${(error instanceof Error ? error.message : String(error)).split("\n")[0]}`);
    }
  }
  throw new Error(`${HOW}\n${failures.join("\n")}`);
}

/** A page that records; `expectClean` throws listing what it recorded and was not allowed. */
export async function newPage(context: { pw: BrowserContext; origin: string }, name: string): Promise<RecordingPage> {
  const page = await context.pw.newPage();
  const recorder = makeRecorder(context.origin);
  page.on("console", (message) => recorder.console(message.type(), message.text(), message.location().url));
  page.on("pageerror", (error) => recorder.pageError(error.message));
  const leaving = makeLeaving<Request>();
  page.on("request", (request) => {
    recorder.request(request.url());
    leaving.asked(request, request.isNavigationRequest() && request.frame() === page.mainFrame());
  });
  page.on("framenavigated", (frame) => {
    if (frame === page.mainFrame()) leaving.arrived();
  });
  page.on("requestfinished", (request) => leaving.finished(request));
  page.on("response", (response) => recorder.response(response.url(), response.status()));
  page.on("requestfailed", (request) => {
    const why = request.failure()?.errorText ?? "failed";
    if (!leaving.dropped(request) || !why.includes("ERR_ABORTED")) recorder.failed(request.url(), why);
  });
  await page.exposeFunction("__fotelaViolation", (text: string) => recorder.violation(text));
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (event) => {
      void (window as unknown as { __fotelaViolation(text: string): Promise<void> }).__fotelaViolation(
        `${event.violatedDirective} blocked ${event.blockedURI}`,
      );
    });
  });
  return Object.assign(page, {
    recorder,
    label: name,
    expectClean(allow?: Allowed[]) {
      const left = recorder.unexpected(allow);
      if (left.length > 0) throw new Error(`${name}: ${left.length} thing(s) went wrong:\n  ${left.join("\n  ")}`);
    },
  });
}
