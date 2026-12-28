// A made-up server for the console's tests, and the page opened on one of its sections.
import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { createAppRouter } from "../../router";

export const admin = { account_id: "A1", login: "anna", name: "Anna", role: "administrator" };
export const member = { ...admin, role: "member" };

export const lib = (slug: string) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level: "owner", uploads: true, dated: 1, undated: 0, trashed: 0 });

export const counts = (slug: string, more: Record<string, number> = {}) => ({
  slug,
  library_id: `L${slug}`,
  name: `Name ${slug}`,
  assets: 12,
  trashed: 0,
  blobs: 13,
  bytes: 2_500_000,
  albums: 1,
  journal_seq: 40,
  ...more,
});

export const serverState = (more: Record<string, unknown> = {}) => ({
  version: "0.0.1",
  data_dir: "/srv/fotela",
  mode: "plain",
  lock: "flock",
  listen: { value: "127.0.0.1:8470", from: "saved" },
  origins: { value: [], from: "saved" },
  trust_proxy: { value: [], from: "saved" },
  share_listen: { value: null, from: "default" },
  share_origins: { value: [], from: "default" },
  login: "accounts",
  helpers: { heif: null, raw: "fotela-raw (included)", video: "ffmpeg (found on this computer)", backup: null },
  empty_trash: false,
  folder_dialog: false,
  fixed: [],
  recovery: [],
  uptime_seconds: 3 * 86_400 + 4 * 3600,
  resources: resources(),
  libraries: [counts("family"), counts("trips")],
  ...more,
});

/** Figures that read well: 4 cores, 16 GiB with 6 GiB free, a 1 TB disk with 400 GB free. */
export const resources = (more: Record<string, unknown> = {}) => ({
  cpu_cores: 4,
  load_average: [1.25, 0.9, 0.5],
  process_cpu_percent: 3.5,
  memory_total: 16 * 1024 ** 3,
  memory_available: 6 * 1024 ** 3,
  process_memory: 180 * 1024 ** 2,
  disk_total: 1_000_000_000_000,
  disk_available: 400_000_000_000,
  originals_bytes: 52_000_000_000,
  thumbnails_bytes: 1_500_000_000,
  index_bytes: 90_000_000,
  ...more,
});

/** A search that can be used, with no model listed. */
const readySearch = { ready: true, model: "eg2", speed: "low", serving: "eg2", packs: [], speeds: ["paused", "low", "normal", "full"], helper: { where: "this" } };

type Answer = { status?: number; body?: unknown };
export type Route = Answer | ((body: unknown) => Answer | Promise<Answer>);

export type Sent = { url: string; method: string; body: unknown };

/**
 * Opens the page at `path` on a server that answers `routes` ("GET /api/…", "POST /api/…"), the session,
 * the libraries, and what the foot of the sidebar asks. `world.routes` may be changed between two readings.
 */
export function openAt(path: string, routes: Record<string, Route>, opts: { account?: unknown; noLogin?: boolean } = {}) {
  const sent: Sent[] = [];
  const reads: Record<string, number> = {};
  const world = { routes: { ...routes } };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body = init?.body === undefined ? undefined : JSON.parse(String(init.body));
      if (method === "GET") reads[url] = (reads[url] ?? 0) + 1;
      else sent.push({ url, method, body });
      const key = `${method} ${url}`;
      const fallback: Record<string, Route> = {
        "GET /api/v1/session": { body: opts.noLogin ? { setup: false, no_login: true } : { setup: false, no_login: false, account: opts.account ?? admin } },
        "GET /api/v1/libraries": { body: { libraries: [lib("family"), lib("trips")] } },
        "GET /api/backup": { body: { supported: true, settable: true, external_libraries: ["trips"] } },
        "GET /api/admin/jobs": { body: { last: {} } },
        // What the foot of the sidebar also asks, with nothing wrong in it.
        "GET /api/admin/server": { body: serverState() },
        "GET /api/admin/search/model": { body: readySearch },
        "GET /api/watch": { body: { folders: [] } },
      };
      const route = world.routes[key] ?? fallback[key];
      if (route === undefined) return new Response(JSON.stringify({ error: `no route ${key}` }), { status: 404, statusText: "Text" });
      const answer = typeof route === "function" ? await route(body) : route;
      const status = answer.status ?? 200;
      return new Response(status === 204 ? null : JSON.stringify(answer.body ?? {}), { status, statusText: "Text" });
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { sent, reads, world, client, router };
}

export const refusal = (status: number, error: string): Answer => ({ status, body: { error, code: "x" } });

export const fill = (where: HTMLElement, label: string, value: string) => fireEvent.change(within(where).getByLabelText(label), { target: { value } });
