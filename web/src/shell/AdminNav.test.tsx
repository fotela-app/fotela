import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { member, openAt, type Route } from "../screens/console/world.test-helper";

vi.mock("../screens/Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../screens/Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const done = { supported: true, settable: true, external_libraries: [], dir: "/backups", last: { backup_id: "b1", time: "2026-12-01T10:00:00Z", complete: true } };
const complete: Record<string, Route> = { "GET /api/backup": { body: done } };

const nav = () => screen.findByRole("navigation", { name: "Administration" });
const sidebar = () => within(document.querySelector<HTMLElement>("[data-sidebar]")!);
/** The row at the foot of the sidebar, once the frame is drawn. */
const row = async () => {
  await waitFor(() => expect(sidebar().getByRole("link", { name: /^Administration/ })).toBeTruthy());
  return sidebar().getByRole("link", { name: /^Administration/ });
};

describe("administration's sidebar", () => {
  it("has the way back to the photos, then Overview and the pages under their headings", async () => {
    openAt("/admin/nothing?library=trips", {});
    const links = within(await nav()).getAllByRole("link");
    expect(links.map((link) => link.textContent)).toEqual(["Photos", "Overview", "Libraries", "Imports", "Search", "Faces", "Duplicates", "Place names", "Backup", "Checks and trash", "Address", "System"]);
    expect(links.map((link) => link.getAttribute("href")?.split("?")[0])).toEqual(["/photos/trips", "/admin", "/admin/libraries", "/admin/imports", "/admin/search", "/admin/faces", "/admin/duplicates", "/admin/places", "/admin/backup", "/admin/maintenance", "/admin/address", "/admin/system"]);
    expect(links.slice(1).every((link) => link.getAttribute("href")!.endsWith("?library=trips"))).toBe(true);
    expect(within(await nav()).getAllByRole("heading").map((one) => one.textContent)).toEqual(["Photos", "Care", "Server"]);
  });

  it.each([
    ["/admin", "Overview"],
    ["/admin/libraries?library=trips", "Libraries"],
    ["/admin/libraries/family", "Libraries"],
    ["/admin/imports/last?library=trips", "Imports"],
    ["/admin/system", "System"],
  ])("at %s marks %s alone, and the row at its foot", async (path, name) => {
    openAt(path, {});
    const current = () => Promise.resolve(nav()).then((one) => within(one).getAllByRole("link").filter((link) => link.getAttribute("aria-current") === "page"));
    await waitFor(async () => expect((await current()).map((link) => link.textContent)).toEqual([name]));
    expect((await row()).getAttribute("aria-current")).toBe("page");
  });

  it("puts a dot on a page with something wrong, saying what, and a green one on a complete backup", async () => {
    openAt("/admin/nothing", {
      ...complete,
      "GET /api/watch": { body: { folders: [], problem: "watch.json cannot be read" } },
    });
    const links = within(await nav());
    const page = (name: string) => links.getByRole("link", { name });
    await waitFor(() => expect(page("Imports").getAttribute("aria-description")).toBe("The watched folders are not followed"));
    expect(page("Imports").querySelector(".bg-attention")).toBeTruthy();
    await waitFor(() => expect(page("Backup").getAttribute("aria-description")).toBe("Backed up"));
    expect(page("Backup").querySelector(".bg-good")).toBeTruthy();
    expect(page("System").getAttribute("aria-description")).toBeNull();
  });
});

describe("the row that leads to administration", () => {
  it("has a green dot once all four readings are in and nothing is wrong", async () => {
    openAt("/admin/nothing", complete);
    const link = await row();
    await waitFor(() => expect(link.querySelector(".bg-good")).toBeTruthy());
    expect(link.textContent).toMatch(/^AdministrationBacked up /);
  });

  it.each(["GET /api/admin/server", "GET /api/admin/search/model", "GET /api/watch"])("has no green dot and names no trouble where %s failed", async (route) => {
    const { reads } = openAt("/admin/nothing", { ...complete, [route]: { status: 500, body: { error: "broke", code: "x" } } });
    const link = await row();
    await waitFor(() => expect(link.textContent).toMatch(/^AdministrationBacked up /));
    await waitFor(() => expect(Object.keys(reads)).toContain(route.slice(4)));
    await new Promise((settled) => setTimeout(settled, 50));
    expect(link.querySelector(".bg-good, .bg-attention, .bg-danger")).toBeNull();
    expect(link.textContent).toMatch(/^AdministrationBacked up /);
  });

  it("says only what it leads to where nothing could be read", async () => {
    openAt("/admin/nothing", { "GET /api/backup": { status: 500, body: { error: "broke", code: "x" } } });
    const link = await row();
    await waitFor(() => expect(link.textContent).toBe("AdministrationOverview"));
  });

  it("says how far a backup that runs has come, without the share while the size is not known", async () => {
    const running = { started: "2026-12-01T10:00:00Z", step: "originals", files_done: 1, files_total: 3, bytes_done: 41, bytes_total: 100 };
    openAt("/admin/nothing", { "GET /api/backup": { body: { ...done, running } } });
    await waitFor(async () => expect((await row()).textContent).toBe("AdministrationBacking up, 41%"));
    cleanup();
    openAt("/admin/nothing", { "GET /api/backup": { body: { ...done, running: { ...running, bytes_done: 0, bytes_total: 0 } } } });
    await waitFor(async () => expect((await row()).textContent).toBe("AdministrationBacking up"));
  });

  it("counts two things that are wrong, in the colour of the worse", async () => {
    openAt("/admin/nothing", {
      "GET /api/backup": { body: { ...done, last: { ...done.last, complete: false } } },
      "GET /api/watch": { body: { folders: [], problem: "watch.json cannot be read" } },
    });
    const link = await row();
    await waitFor(() => expect(link.textContent).toBe("Administration2 things need a look"));
    expect(link.querySelector(".bg-danger")).toBeTruthy();
    expect(link.getAttribute("href")).toContain("/admin");
  });

  it("reads search once, not again and again, while something of it is under way", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const search = { ready: false, model: "eg2", speed: "low", packs: [], speeds: ["low"], helper: { where: "this" }, checking: true };
      const { reads } = openAt("/admin/nothing", { ...complete, "GET /api/admin/search/model": { body: search } });
      await row();
      await waitFor(() => expect(reads["/api/admin/search/model"]).toBe(1));
      await vi.advanceTimersByTimeAsync(10_000);
      expect(reads["/api/admin/search/model"]).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("is not there for a member, who has no link to administration and asks nothing of it", async () => {
    const { reads } = openAt("/admin/backup", {}, { account: member });
    await screen.findByText("There is nothing at this address.");
    await waitFor(() => expect(reads["/api/v1/libraries"]).toBe(1));
    await new Promise((settled) => setTimeout(settled, 50));
    expect(screen.queryAllByRole("link").filter((link) => link.getAttribute("href")?.startsWith("/admin"))).toEqual([]);
    expect(Object.keys(reads).filter((url) => /^\/api\/(admin\/|backup|watch)/.test(url))).toEqual([]);
  });

  it("is there with login off, where no account is offered", async () => {
    openAt("/admin/nothing", {}, { noLogin: true });
    expect(await row()).toBeTruthy();
    expect(sidebar().getByText("Login is off")).toBeTruthy();
    expect(sidebar().queryByRole("link", { name: /^Account/ })).toBeNull();
  });
});
