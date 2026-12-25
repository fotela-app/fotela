// What whoever runs the server has fixed: each screen shows it and says so, and offers no way to change it.
import { cleanup, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { openAt, resources, type Route, serverState } from "./world.test-helper";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const NOTE = "Set by whoever runs this server.";
const NAMES = ["listen", "backup", "search", "folders", "libraries"];
const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });

const watch: Route = {
  body: {
    folders: [
      { dir: "/srv/in", library: "family", delete_after_import: false, reachable: true, notifications: true, last_scan: null, waiting: 0, imported: 0, duplicates: 0, skipped: [], failed: [], problem: null },
    ],
  },
};
const pack = (id: string, more: Record<string, unknown>) => ({ id, name: `Model ${id}`, family: "siglip2", dim: 768, licence: "Apache-2.0", size: 400_000_000, installed: false, removable: false, ...more });
const search: Route = {
  body: {
    ready: true, model: "one", speed: "low", speeds: ["paused", "low"], helper: { where: "this" },
    packs: [pack("one", { installed: true }), pack("two", { installed: true, removable: true }), pack("three", {})],
  },
};

/** The buttons whose names say they change something fixed. */
const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

describe("with every setting fixed", () => {
  test("where the server listens is shown and cannot be changed", async () => {
    openAt("/settings/server", world());
    expect(await screen.findByText("127.0.0.1:8470")).toBeTruthy();
    expect(screen.getByText(NOTE)).toBeTruthy();
    expect(buttons(/change/i)).toEqual([]);
  });

  test("a watched folder is shown, and none is added, changed or removed", async () => {
    openAt("/settings/watched-folders", world({ "GET /api/watch": watch }));
    expect(await screen.findByText(NOTE)).toBeTruthy();
    expect(screen.getByText("/srv/in")).toBeTruthy();
    expect(buttons(/add|remove/i)).toEqual([]);
    for (const choice of screen.getAllByRole("radio")) expect((choice as HTMLInputElement).matches(":disabled")).toBe(true);
  });

  test("the libraries are shown, and none is made", async () => {
    openAt("/settings/libraries", world());
    expect(await screen.findByText(NOTE)).toBeTruthy();
    expect(screen.getByText("Name family")).toBeTruthy();
    expect(buttons(/create|new library/i)).toEqual([]);
  });

  test("the search models and where search runs are shown, and how fast photos are looked at can still be chosen", async () => {
    openAt("/settings/search", world({ "GET /api/admin/search/model": search }));
    expect(await screen.findByText("Model three")).toBeTruthy();
    expect((await screen.findAllByText(NOTE)).length).toBeGreaterThan(0);
    expect(buttons(/download|delete|use/i)).toEqual([]);
    expect(screen.getAllByRole("radio").length).toBe(2);
  });

  test("moving in says who decides and starts nothing", async () => {
    openAt("/settings/from-another-service", world({ "GET /api/admin/migrate": { body: { sources: [{ id: "takeout", service: "Google Photos" }] } } }));
    expect(await screen.findByText(NOTE)).toBeTruthy();
    expect(buttons(/choose/i)).toEqual([]);
  });

  test("the backup folder is shown and not changed, a backup can be made, and none is copied into a folder", async () => {
    const backups = { looking: false, backups: [{ backup_id: "B1", time: "2026-12-01T10:00:00Z", complete: true }] };
    openAt(
      "/settings/backup",
      world({
        "GET /api/backup": { body: { supported: true, settable: true, external_libraries: [], dir: "/mnt/backup", password: false, external: false, last: { backup_id: "B1", time: "2026-12-01T10:00:00Z", complete: true } } },
        "GET /api/backup/backups": { body: backups },
      }),
    );
    expect(await screen.findByText(NOTE)).toBeTruthy();
    expect(screen.getByText("/mnt/backup")).toBeTruthy();
    expect(buttons(/change/i)).toEqual([]);
    expect(buttons(/back up now/i).length).toBe(1);
    fireEvent.click(await screen.findByRole("button", { name: /restore/i }));
    const [back, copy] = within(await screen.findByRole("dialog")).getAllByRole("radio") as HTMLInputElement[];
    expect([back?.disabled, copy?.disabled]).toEqual([false, true]);
  });
});

test("with only folders fixed a library is made without a folder elsewhere being offered", async () => {
  openAt("/settings/libraries", world({}, ["folders"]));
  fireEvent.click(await screen.findByRole("button", { name: /create|new library/i }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getAllByRole("textbox").length).toBe(2);
});

test("with the computer hidden the page shows what fotela keeps, and neither a path nor a figure of the computer", async () => {
  const none = { cpu_cores: 0, load_average: null, process_cpu_percent: null, memory_total: 0, memory_available: 0, process_memory: null, disk_total: 0, disk_available: 0 };
  openAt("/settings/server", { "GET /api/admin/server": { body: serverState({ fixed: ["computer"], data_dir: null, resources: resources(none) }) } });
  expect(await screen.findByText("What fotela keeps")).toBeTruthy();
  expect(screen.getByText("on disk").parentElement?.textContent).toMatch(/53\.6|53\.59/);
  for (const gone of ["This computer", "Processor", "Memory", "Data directory"]) expect(screen.queryByText(gone)).toBeNull();
});
