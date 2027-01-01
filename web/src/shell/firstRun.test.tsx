import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { t } from "../i18n";
import { createAppRouter } from "../router";
import { setPhotosLater } from "./later";

vi.mock("../screens/welcome/Welcome", () => ({ Welcome: () => <main>the wizard</main> }));

const lib = (slug: string, over = {}) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level: "owner", uploads: true, dated: 0, undated: 0, trashed: 0, ...over });
const account = (role: string) => ({ setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role } });
const folder = { dir: "/in", library: "family", delete_after_import: false, reachable: true, problem: null, imported: 0, duplicates: 0, skipped: [], failed: [], waiting: 0, notifications: null, last_scan: null };
const running = { source: "immich", dir: "/export", library: "family", apply: true, started: "2026-12-29T10:00:00Z", stopping: false, bytes_read: 0, progress: { step: "read", done: 0, total: 0 } };

type World = { role?: string; libraries?: unknown[]; folders?: unknown[]; moving?: unknown; watchStatus?: number; asked?: boolean; similarStatus?: number };

function open(path: string, { role = "administrator", libraries = [lib("family")], folders = [], moving, watchStatus = 200, asked = true, similarStatus = 200 }: World = {}) {
  const calls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      calls.push(url);
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      if (url === "/api/v1/session") return json(account(role));
      if (url === "/api/v1/libraries") return json({ libraries });
      if (url === "/api/watch") return watchStatus === 200 ? json({ folders }) : json({ error: "no" }, watchStatus);
      if (url === "/api/admin/migrate") return json({ sources: [], ...(moving === undefined ? {} : { running: moving }) });
      if (url === "/api/admin/similar") {
        return similarStatus === 200 ? json({ asked, on: false, speed: "low", external: false, has_external: false, libraries: [] }) : json({ error: "no" }, similarStatus);
      }
      if (url.endsWith("/months")) return json({ months: [] });
      return json({ error: "unknown" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { calls, router };
}

/** The photos of an empty library are on the screen: the start page has gone on to them. */
async function photos(router: ReturnType<typeof open>["router"]) {
  await vi.waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  await screen.findByRole("heading", { level: 1, name: t("shell.photos") });
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

describe("a server without photos", () => {
  it("takes an administrator from the start page to the wizard's photos step", async () => {
    const { router } = open("/");
    await screen.findByText("the wizard");
    expect(router.state.location.pathname).toBe("/welcome");
    expect(router.state.location.search).toEqual({ step: "photos" });
  });

  it("an administrator of a server the image set up is asked first, and then led to the photos", async () => {
    const first = open("/", { asked: false });
    await screen.findByText("the wizard");
    expect(first.router.state.location.search).toEqual({ step: "duplicates" });
    cleanup();
    const then = open("/", { asked: true });
    await screen.findByText("the wizard");
    expect(then.router.state.location.search).toEqual({ step: "photos" });
  });

  it("leads to the photos step where the question cannot be read", async () => {
    const { router } = open("/", { similarStatus: 500 });
    await screen.findByText("the wizard");
    expect(router.state.location.search).toEqual({ step: "photos" });
  });

  it("a server with photos is led nowhere", async () => {
    const { router, calls } = open("/", { asked: false, libraries: [lib("family", { dated: 1 })] });
    await photos(router);
    expect(calls).not.toContain("/api/admin/similar");
  });

  it("a member is not asked and the settings are not read for them", async () => {
    const { router, calls } = open("/", { role: "member", asked: false });
    await photos(router);
    await screen.findByText(t("timeline.emptyUpload"));
    expect(screen.queryByText("the wizard")).toBeNull();
    expect(calls).not.toContain("/api/admin/similar");
  });

  it.each([
    ["a photo", { dated: 1 }],
    ["a photo without a date", { undated: 1 }],
    ["a photo in the trash", { trashed: 1 }],
  ])("is not one with %s in any library, and no import is asked about", async (_, count) => {
    const { router, calls } = open("/", { libraries: [lib("family"), lib("trips", count)] });
    await photos(router);
    // The sidebar's row of administration reads the watched folders too, so only this says it.
    expect(calls).not.toContain("/api/admin/migrate");
  });

  it.each([
    ["a folder is watched", { folders: [folder] }],
    ["an import is running", { moving: running }],
    ["the watched folders cannot be read", { watchStatus: 500 }],
  ])("leaves the start page going to the photos where %s", async (_, world) => {
    const { router } = open("/", world);
    await photos(router);
  });

  it("shows a member today's line in the empty library and no way to the wizard", async () => {
    const { router, calls } = open("/", { role: "member" });
    await photos(router);
    await screen.findByText(t("timeline.emptyUpload"));
    expect(screen.queryByRole("link", { name: t("timeline.bringIn") })).toBeNull();
    expect(calls).not.toContain("/api/watch");
    expect(calls).not.toContain("/api/admin/migrate");
  });

  it("leaves an administrator at an empty library they opened, which offers the way to the wizard", async () => {
    const { router } = open("/photos/family");
    const link = await screen.findByRole("link", { name: t("timeline.bringIn") });
    expect(router.state.location.pathname).toBe("/photos/family");
    expect(link.getAttribute("href")).toBe("/welcome?step=photos&library=family");
    screen.getByRole("heading", { level: 2, name: t("timeline.noPhotosTitle") });
    screen.getByText(t("timeline.noPhotos"));
    screen.getByRole("button", { name: t("upload.upload") });
    expect(screen.getByRole("status").textContent).toBe(t("timeline.noPhotosTitle"));
  });

  it.each([{ undated: 3 }, { trashed: 3 }])("does not say there are no photos where the library has %o", async (count) => {
    open("/photos/family", { libraries: [lib("family", count)] });
    await screen.findByText(t("timeline.emptyUpload"));
    expect(screen.queryByText(t("timeline.noPhotosTitle"))).toBeNull();
  });

  it("offers nothing in an empty library that takes nothing in, and does not lead from the start to the wizard for it", async () => {
    const { router } = open("/", { libraries: [lib("family", { uploads: false })] });
    await photos(router);
    await screen.findByText(t("timeline.empty"));
    expect(screen.queryByRole("link", { name: t("timeline.bringIn") })).toBeNull();
    expect(screen.queryByRole("button", { name: t("upload.upload") })).toBeNull();
    expect(screen.queryByTestId("upload-files")).toBeNull();
  });

  // Last: within a page the answer is remembered even when the storage is cleared.
  it("leaves the start page going to the photos after they were put off for later", async () => {
    setPhotosLater();
    const { router, calls } = open("/");
    await photos(router);
    expect(calls).not.toContain("/api/admin/migrate");
  });
});
