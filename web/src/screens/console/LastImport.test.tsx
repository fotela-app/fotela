import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mismatch, migrateState } from "../../api/shapes";
import { formatEndDay } from "../../i18n";
import { fill, openAt } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PAGE = "/admin/imports/last?library=family";
const IMPORTS = "/admin/imports?library=family";
const FINISHED = "2026-12-22T10:05:00Z";

const none = { recorded: 0, already_had: 0, before: 0, refused: 0 };
const cut = { count: 0, first: [] as unknown[] };
const report = (applied: boolean, stopped: string | null = null) => ({
  applied,
  stopped,
  notes: cut,
  files: { total: 30, new: 25, new_bytes: 4_000_000, already_there: 0, another_copy: 0, in_trash: 0, purged: 0, not_reached: 0, left_out: [], not_a_photo: cut, unreadable: cut },
  decided: { captured: none, description: none, place: none, favorite: none, rating: none, tags: none, names: none, in_albums: none },
  albums: { new: cut, stay_deleted: 0 },
  months: [],
});

const asked = { run: 1, source: "takeout", folder: "/srv/exports/takeout", library: "family", apply: false, started: "2026-12-22T10:00:00Z" };
const ran = (more: Record<string, unknown>) => ({ ...asked, finished: FINISHED, stop_asked: false, ...more });
const running = (more: Record<string, unknown> = {}) => ({ ...asked, stopping: false, bytes_read: 0, progress: { step: "files", done: 10, total: 30 }, ...more });
const state = (more: Record<string, unknown> = {}) => {
  const body = { sources: [{ id: "takeout", service: "Google Photos" }], ...more };
  // A made-up answer of another shape than the server's would test nothing.
  expect(mismatch(migrateState, body)).toBeNull();
  return { body };
};

const open = (path: string, more: Record<string, unknown>, routes = {}) => openAt(path, { "GET /api/admin/migrate": state(more), ...routes });
const main = () => within(screen.getByRole("main"));
const group = async () => within(await screen.findByRole("region", { name: "From another service" }));
const title = (name: string) => screen.findByRole("heading", { level: 1, name });

describe("the page of one import from another service", () => {
  it("is where the dialog leads once a look has started", async () => {
    const { world, router } = open(IMPORTS, {}, { "POST /api/admin/migrate": { status: 202, body: {} } });
    fireEvent.click((await group()).getByRole("button", { name: "Choose the folder…" }));
    const dialog = await screen.findByRole("dialog", { name: "Move from Google Photos" });
    await within(dialog).findByRole("option");
    fill(dialog, "Folder on the server", asked.folder);
    fill(dialog, "Your password", "pw");
    world.routes["GET /api/admin/migrate"] = state({ running: running() });
    fireEvent.click(within(dialog).getByRole("button", { name: "Check the export" }));
    expect(await title("Check the export")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/admin/imports/last");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows a running import, as the Imports page does, and both can stop it", async () => {
    for (const path of [IMPORTS, PAGE]) {
      const { sent } = open(path, { running: running({ apply: true }) }, { "POST /api/admin/migrate/stop": { status: 202, body: {} } });
      expect(await screen.findByText("10 of 30 photos and videos")).toBeTruthy();
      expect((main().getByRole("progressbar", { name: "Progress of the move" }) as HTMLProgressElement).value).toBe(10);
      fireEvent.click(main().getByRole("button", { name: "Stop" }));
      await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/migrate/stop", method: "POST", body: {} }]));
      cleanup();
    }
  });

  it("is led to by the name in the row of the running import, where no other can be started and no last one is listed", async () => {
    const two = [{ id: "takeout", service: "Google Photos" }, { id: "shoebox", service: "Shoebox" }];
    const { router } = open(IMPORTS, { sources: two, running: running({ apply: true }), last: ran({ report: report(false) }) });
    const rows = await group();
    expect(rows.getAllByRole("button", { name: "Choose the folder…" }).map((one) => (one as HTMLButtonElement).disabled)).toEqual([true]);
    expect(rows.queryByRole("link", { name: /Checked on/ })).toBeNull();
    fireEvent.click(rows.getByRole("link", { name: "Google Photos" }));
    expect(await title("Importing")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/admin/imports/last");
  });

  it("goes back on Not now, and the row there leads to the report again", async () => {
    const { router } = open(PAGE, { last: ran({ report: report(false) }) });
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    const row = (await group()).getByRole("link", { name: /can come in/ });
    expect(row.textContent).toContain(`Checked on ${formatEndDay(FINISHED)}, not imported yet`);
    expect(router.state.location.pathname).toBe("/admin/imports");
    fireEvent.click(row);
    expect(await screen.findByRole("heading", { name: "About 25 photos and videos can come in" })).toBeTruthy();
  });

  it.each([
    ["an import that broke off", { apply: true, failed: "the index cannot be written" }, "The last import", "It broke off", true],
    ["a folder that was refused", { refused: "no photo in it" }, "Checked on", "That folder cannot be used", true],
    ["an import that was through", { apply: true, report: report(true) }, "The last import", "25 photos and videos came in", false],
    ["an import that stopped before it was through", { apply: true, report: report(true, "the disk is full") }, "The last import", "Stopped before it was through", true],
    ["a look that was stopped", { report: report(false, "stopped") }, "Checked on", "The check stopped before it was through", false],
  ])("has a row on the Imports page that says so after %s", async (_, end, label, hint, attention) => {
    open(IMPORTS, { last: ran(end) });
    const row = (await group()).getByRole("link", { name: new RegExp(hint) });
    expect(row.textContent).toContain(label);
    expect(row.getAttribute("href")).toBe("/admin/imports/last?library=family");
    expect(row.querySelector(".text-attention") !== null).toBe(attention);
  });

  it.each([
    ["a look that ended", { last: ran({ report: report(false) }) }, "Check the export"],
    ["a running import", { running: running({ apply: true }) }, "Importing"],
    ["an import that ended", { last: ran({ apply: true, report: report(true) }) }, "The last import"],
  ])("is titled by the step it is at, with the way back to Imports: %s", async (_, more, name) => {
    open(PAGE, more);
    expect(await title(name)).toBeTruthy();
    const back = main().getAllByRole("link", { name: "Imports" });
    expect(back.map((one) => one.getAttribute("href"))).toEqual(["/admin/imports?library=family"]);
  });

  it("says that nothing has been imported since the server started, with a link to Imports", async () => {
    const { router } = open(PAGE, {});
    expect(await screen.findByRole("heading", { name: "Nothing has been imported since the server started." })).toBeTruthy();
    const links = main().getAllByRole("link", { name: "Imports" });
    fireEvent.click(links[links.length - 1]!);
    expect(await group()).toBeTruthy();
    expect(router.state.location.pathname).toBe("/admin/imports");
  });
});
