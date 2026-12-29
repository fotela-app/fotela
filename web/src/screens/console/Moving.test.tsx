import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, test, vi } from "vitest";
import { mismatch, migrateState } from "../../api/shapes";
import { fill, member, openAt, refusal, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin/imports/last?library=family";
const IMPORTS = "/admin/imports?library=family";
const FOLDER = "/srv/exports/takeout";
const sources = [{ id: "takeout", service: "Google Photos" }];

const recorded = (n = 0, had = 0) => ({ recorded: n, already_had: had, before: 0, refused: 0 });
const cut = <T,>(first: T[], count = first.length) => ({ count, first });

type Report = Record<string, unknown>;
const report = (more: Report = {}, files: Report = {}, decided: Report = {}) => ({
  applied: false,
  stopped: null,
  notes: cut<string>([]),
  files: {
    total: 30,
    new: 25,
    new_bytes: 4_000_000,
    already_there: 0,
    another_copy: 0,
    in_trash: 0,
    purged: 0,
    not_reached: 0,
    left_out: [],
    not_a_photo: cut<unknown>([]),
    unreadable: cut<unknown>([]),
    ...files,
  },
  decided: {
    captured: recorded(),
    description: recorded(),
    place: recorded(),
    favorite: recorded(),
    rating: recorded(),
    tags: recorded(),
    names: recorded(),
    in_albums: recorded(),
    ...decided,
  },
  albums: { new: cut<string>([]), stay_deleted: 0 },
  months: [],
  ...more,
});

const asked = { run: 1, source: "takeout", folder: FOLDER, library: "family", apply: false, started: "2026-12-22T10:00:00Z" };
const ran = (more: Report) => ({ ...asked, finished: "2026-12-22T10:05:00Z", stop_asked: false, ...more });
const running = (more: Report = {}) => ({ ...asked, stopping: false, bytes_read: 0, progress: { step: "listing", done: 0, total: 0 }, ...more });
const state = (more: Report = {}) => {
  const body = { sources, ...more };
  // A made-up answer of another shape than the server's would test nothing.
  expect(mismatch(migrateState, body)).toBeNull();
  return { body };
};

const main = () => within(screen.getByRole("main"));
const open = (more: Report, routes = {}, opts = {}) => openAt(PATH, { "GET /api/admin/migrate": state(more), ...routes }, opts);
const press = (name: string) => fireEvent.click(main().getByRole("button", { name }));
const openImports = (more: Report, routes = {}, opts = {}) => openAt(IMPORTS, { "GET /api/admin/migrate": state(more), ...routes }, opts);
const group = () => within(screen.getByRole("region", { name: "From another service" }));
const chooseFolder = async () => fireEvent.click(await screen.findByRole("button", { name: "Choose the folder…" }));
const POST = "POST /api/admin/migrate";
const accepted = { status: 202, body: {} };
const sentStart = (apply: boolean) => ({ url: "/api/admin/migrate", method: "POST", body: { source: "takeout", folder: FOLDER, library: "family", apply } });

describe("moving a library from another service", () => {
  it("starts with the services there are, and the dialog sends the folder, the library and the password for a look", async () => {
    const { sent, world, router } = openImports({}, { [POST]: accepted });
    expect(await screen.findByRole("region", { name: "From another service" })).toBeTruthy();
    expect(main().getByText("Albums, favourites, descriptions, dates, places and names come along.")).toBeTruthy();
    expect(main().getByText("From a Google Takeout export, unpacked on the server")).toBeTruthy();
    const site = main().getByRole("link", { name: "takeout.google.com" });
    expect([site.getAttribute("href"), site.getAttribute("rel")]).toEqual(["https://takeout.google.com", "noreferrer"]);
    expect(site.closest("details")!.open).toBe(false);
    press("Choose the folder…");
    const dialog = await screen.findByRole("dialog", { name: "Move from Google Photos" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Check the export" }));
    expect(await within(dialog).findByText("Type the folder.")).toBeTruthy();
    fill(dialog, "Folder on the server", ` ${FOLDER} `);
    fireEvent.click(within(dialog).getByRole("button", { name: "Check the export" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fill(dialog, "Your password", "pw");
    world.routes["GET /api/admin/migrate"] = state({ running: running() });
    fireEvent.click(within(dialog).getByRole("button", { name: "Check the export" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toEqual([{ ...sentStart(false), body: { ...sentStart(false).body, password: "pw" } }]);
    expect(await screen.findByText("Step 1 of 2: checking the export")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/admin/imports/last");
  });

  it("does not offer an external library to move into", async () => {
    const offered = async () => {
      const dialog = await screen.findByRole("dialog");
      await waitFor(() => expect(within(dialog).getAllByRole("option").map((one) => one.textContent)).toEqual(["Name family"]));
    };
    openImports({});
    await chooseFolder();
    await offered();
    cleanup();
    // Nor when another folder is chosen under a report, though the last move went into what is external by now.
    open({ last: { ...ran({ apply: true, report: report({ applied: true }) }), library: "trips" } });
    fireEvent.click(await screen.findByRole("button", { name: "Import again…" }));
    await offered();
  });

  it("empties and focuses a wrong password and keeps the folder", async () => {
    openImports({}, { [POST]: refusal(403, "the password is wrong") });
    await chooseFolder();
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByRole("option");
    fill(dialog, "Folder on the server", FOLDER);
    fill(dialog, "Your password", "wrong");
    fireEvent.click(within(dialog).getByRole("button", { name: "Check the export" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe(FOLDER);
  });

  it("follows a check until it shows what it found, and then stops reading", async () => {
    const { world, reads } = open({ running: running({ progress: { step: "listing", done: 8640, total: 0 } }) });
    expect(await screen.findByText("8,640 photos found so far")).toBeTruthy();
    const bar = () => main().getByRole("progressbar", { name: "Progress of the move" }) as HTMLProgressElement;
    expect(bar().getAttribute("value")).toBeNull();
    world.routes["GET /api/admin/migrate"] = state({ running: running({ progress: { step: "files", done: 10, total: 30 } }) });
    expect(await screen.findByText("10 of 30 photos and videos checked", {}, { timeout: 2000 })).toBeTruthy();
    expect(bar().value).toBe(10);
    world.routes["GET /api/admin/migrate"] = state({ last: ran({ report: report() }) });
    expect(await screen.findByText("About 25 photos and videos can come in", {}, { timeout: 2000 })).toBeTruthy();
    const after = reads["/api/admin/migrate"]!;
    await new Promise((resolve) => setTimeout(resolve, 1200));
    expect(reads["/api/admin/migrate"]).toBe(after);
  });

  it("shows what a check found, leaving out every row that counts nothing", async () => {
    const found = report(
      { albums: { new: cut(["A week by the sea"], 3), stay_deleted: 0 }, notes: cut(["2 folders are no albums"]) },
      {
        another_copy: 4,
        left_out: [
          { reason: "in Google's bin", files: 2 },
          { reason: "an edited copy; the original comes along", files: 0 },
          { reason: "too odd to say", files: 1 },
        ],
        not_a_photo: cut([{ path: "a/b.mts", reason: "not a kind fotela knows" }], 3),
      },
      { captured: recorded(12, 7), names: recorded(5) },
    );
    open({ last: ran({ free: 9_000_000_000, report: found }) });
    expect(await screen.findByText("4 MB · the library’s disk has 9 GB free")).toBeTruthy();
    expect(main().getByText("7 photos had their own")).toBeTruthy();
    expect(main().getByText("As tags, such as people/Anna")).toBeTruthy();
    expect(main().getByText("A week by the sea")).toBeTruthy();
    // Under the albums, and under the files.
    expect(main().getAllByText("and 2 more")).toHaveLength(2);
    expect(main().getByText("In Google’s bin")).toBeTruthy();
    expect(main().getByText("too odd to say").getAttribute("translate")).toBe("no");
    for (const absent of ["Descriptions", "Places", "Favourites", "Ratings", "Tags", "Already in the library", "Edited copies", "In fotela’s trash"]) {
      expect(main().queryByText(absent), absent).toBeNull();
    }
    expect(main().getByText("3 files cannot come in")).toBeTruthy();
    expect(main().getByText("a/b.mts")).toBeTruthy();
    expect(main().getByText("2 folders are no albums")).toBeTruthy();
    expect(main().getByText(`Google Photos · ${FOLDER} · into Name family`)).toBeTruthy();
  });

  it("offers a service it has no text of its own for, and shows what it says", async () => {
    // What the guide for writing a source promises: the page needs no change.
    const two = [...sources, { id: "shoebox", service: "Shoebox" }];
    const found = report({ notes: cut(["photos with no details: 1"]) }, { another_copy: 1, left_out: [{ reason: "in Shoebox's bin", files: 2 }] });
    open({ sources: two, last: { ...ran({ free: 9_000_000_000, report: found }), source: "shoebox" } });
    expect(await screen.findByText("in Shoebox's bin")).toBeTruthy();
    expect(main().getByText("photos with no details: 1")).toBeTruthy();
    expect(main().getByText(`Shoebox · ${FOLDER} · into Name family`)).toBeTruthy();
    expect(main().queryByText(/Google/)).toBeNull();
    press("Not now");
    expect(await screen.findByText("Shoebox")).toBeTruthy();
    expect(main().getAllByRole("button", { name: "Choose the folder…" })).toHaveLength(2);
  });

  it("imports what was found without asking for the password again", async () => {
    const { sent } = open({ last: ran({ report: report() }) }, { [POST]: accepted });
    expect(await screen.findByText("The check is through. Nothing is imported yet: press Import to bring them in.")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Import" }));
    await waitFor(() => expect(sent).toEqual([sentStart(true)]));
  });

  it("goes back to the Imports page on Not now", async () => {
    const { router } = open({ last: ran({ report: report() }) });
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    expect(await screen.findByRole("button", { name: "Choose the folder…" })).toBeTruthy();
    expect(router.state.location.pathname).toBe("/admin/imports");
  });

  it("shows the next end after Not now, though it ended in the same second", async () => {
    const { world, client } = open({ last: ran({ report: report() }) });
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    await screen.findByRole("link", { name: /About 25 photos and videos can come in/ });
    world.routes["GET /api/admin/migrate"] = state({ last: ran({ run: 2, report: report({}, { new: 7 }) }) });
    await client.invalidateQueries({ queryKey: ["admin", "migrate"] });
    fireEvent.click(await screen.findByRole("link", { name: /About 7 photos and videos can come in/ }));
    expect(await screen.findByRole("heading", { name: "About 7 photos and videos can come in" })).toBeTruthy();
  });

  it("shows a refusal of Import in the status card", async () => {
    open({ last: ran({ report: report() }) }, { [POST]: refusal(409, "a move is running") });
    fireEvent.click(await screen.findByRole("button", { name: "Import" }));
    expect((await screen.findByRole("alert")).textContent).toBe("a move is running");
  });

  it("asks to make room when the disk has less free than would come in, and still offers Import", async () => {
    open({ last: ran({ free: 1_000_000, report: report() }) });
    expect(await screen.findByText("4 MB would come in, and the library’s disk has 1 MB free. Make room first.")).toBeTruthy();
    expect(main().getByRole("button", { name: "Import" })).toBeTruthy();
  });

  it("says when everything seems to be in the library already, and still offers the import, which compares the photos themselves", async () => {
    const { sent } = open({ last: ran({ report: report({}, { new: 0, new_bytes: 0, already_there: 30 }) }) }, { [POST]: accepted });
    expect(await screen.findByText("Everything seems to be in the library already")).toBeTruthy();
    expect(main().getByText(/^By name and size\./)).toBeTruthy();
    expect(main().queryByText(/press Import to bring them in/)).toBeNull();
    expect(main().getByRole("button", { name: "Choose another…" })).toBeTruthy();
    press("Import");
    await waitFor(() => expect(sent).toEqual([sentStart(true)]));
  });

  it("follows an import, and stops it", async () => {
    const importing = { apply: true, bytes_read: 12_900_000_000, progress: { step: "files", done: 3120, total: 9204 } };
    const { sent, world } = open({ running: running(importing) }, { "POST /api/admin/migrate/stop": accepted });
    expect(await screen.findByText("Step 2 of 2: importing from Google Photos")).toBeTruthy();
    expect(main().getByText("3,120 of 9,204 photos and videos")).toBeTruthy();
    expect(main().getByText("12.9 GB read")).toBeTruthy();
    world.routes["GET /api/admin/migrate"] = state({ running: running({ ...importing, stopping: true, progress: { step: "decisions", done: 1, total: 2 } }) });
    press("Stop");
    expect(((await screen.findByRole("button", { name: "Stopping…" })) as HTMLButtonElement).disabled).toBe(true);
    expect(main().getByText("Last part, albums and details: 1 of 2")).toBeTruthy();
    expect(sent).toEqual([{ url: "/api/admin/migrate/stop", method: "POST", body: {} }]);
  });

  it("says that an import went on after a restart, while it runs and at its end, and of no other", async () => {
    const RUNS = /^The server restarted, and the import goes on\./;
    const ENDED = /^The server restarted during this import\./;
    const importing = { apply: true, progress: { step: "files", done: 1, total: 9 } };
    for (const resumed of [false, true]) {
      const more = resumed ? { resumed } : {};
      const shown = resumed ? 1 : 0;
      open({ running: running({ ...importing, ...more }) });
      await screen.findByText("1 of 9 photos and videos");
      expect(main().queryAllByText(RUNS)).toHaveLength(shown);
      cleanup();
      for (const stopped of [null, "the disk is full"]) {
        open({ last: ran({ apply: true, ...more, report: report({ applied: true, stopped }) }) });
        await screen.findByText(stopped === null ? "25 photos and videos came in" : "Stopped before it was through");
        expect(main().queryAllByText(ENDED)).toHaveLength(shown);
        cleanup();
      }
    }
  });

  it("goes on with an import a person stopped, saying no reason", async () => {
    const stopped = report({ applied: true, stopped: "stopped" }, { new: 3120, not_reached: 6084 });
    const { sent } = open({ last: ran({ apply: true, stop_asked: true, report: stopped }) }, { [POST]: accepted });
    expect(await screen.findByText("3,120 photos came in and stay")).toBeTruthy();
    expect(main().getByText("6,084")).toBeTruthy();
    expect(main().queryByText("stopped")).toBeNull();
    press("Go on");
    await waitFor(() => expect(sent).toEqual([sentStart(true)]));
  });

  it("says why an import stopped when no person asked it to", async () => {
    open({ last: ran({ apply: true, report: report({ applied: true, stopped: "the disk is full" }) }) });
    expect((await screen.findByText("the disk is full")).getAttribute("translate")).toBe("no");
  });

  it("looks again after a check that stopped", async () => {
    const { sent } = open({ last: ran({ report: report({ stopped: "the folder went away" }) }) }, { [POST]: accepted });
    expect(await screen.findByText("The check stopped before it was through")).toBeTruthy();
    expect(main().getByText("Nothing was imported")).toBeTruthy();
    expect(main().getByText("the folder went away")).toBeTruthy();
    press("Check again");
    await waitFor(() => expect(sent).toEqual([sentStart(false)]));
  });

  it("shows what came in, with the way to the time zones and the files left behind with why", async () => {
    const done = report(
      {
        applied: true,
        albums: { new: cut(["A week by the sea"]), stay_deleted: 0 },
        months: [{ month: "2019-07", tagged: 1240, offset_min: 60, based_on: 3, from_month: null }],
      },
      { new: 9187, not_a_photo: cut([{ path: "x/clip.mts", reason: "not a kind fotela knows" }]), unreadable: cut([{ path: "x/bad.jpg", reason: "cannot be read" }]) },
    );
    open({ last: ran({ apply: true, report: done }) });
    expect(await screen.findByText("9,187 photos and videos came in")).toBeTruthy();
    expect(main().getByRole("link", { name: /1,240 photos have a time but no time zone/ }).getAttribute("href")).toBe("/settings/time-zones?library=family");
    expect(main().getByText("Nearby photos suggest one for every month")).toBeTruthy();
    expect(main().getByText("2 files were not imported")).toBeTruthy();
    expect(main().getByText("x/clip.mts")).toBeTruthy();
    expect(main().getByText("cannot be read")).toBeTruthy();
    expect(main().getByRole("link", { name: "Show the library" }).getAttribute("href")).toBe("/photos/family");
    press("Import again…");
    const dialog = await screen.findByRole("dialog");
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe(FOLDER);
  });

  it("says that only details come along when the photos are there already, before and after", async () => {
    const more = { albums: { new: cut(["A week by the sea"]), stay_deleted: 0 } };
    const files = { new: 0, new_bytes: 0, already_there: 30 };
    const { world } = open({ last: ran({ free: 9_000, report: report(more, files) }) }, { [POST]: accepted });
    expect(await screen.findByText("The photos seem to be in the library, and their details can come along")).toBeTruthy();
    world.routes["GET /api/admin/migrate"] = state({ last: ran({ apply: true, finished: "2026-12-22T11:00:00Z", report: report({ ...more, applied: true }, files) }) });
    press("Import");
    expect(await screen.findByText("No new photos; their details came along")).toBeTruthy();
  });

  it("does not promise a time zone for months that have no suggestion", async () => {
    const month = (name: string, offset_min: number | null) => ({ month: name, tagged: 2, offset_min, based_on: 0, from_month: null });
    open({ last: ran({ apply: true, report: report({ applied: true, months: [month("2019-07", 60), month("2019-08", null)] }) }) });
    expect(await screen.findByText("Nearby photos suggest one for some of the months")).toBeTruthy();
  });

  it("offers another folder after a move that stopped or broke off", async () => {
    for (const end of [{ failed: "the index cannot be written" }, { report: report({ stopped: "gone" }) }, { apply: true, report: report({ applied: true, stopped: "gone" }) }]) {
      open({ last: ran(end) });
      fireEvent.click(await screen.findByRole("button", { name: "Choose another…" }));
      expect(await screen.findByRole("dialog", { name: "Move from Google Photos" })).toBeTruthy();
      cleanup();
    }
  });

  it("says when nothing new came in", async () => {
    open({ last: ran({ apply: true, report: report({ applied: true }, { new: 0 }) }) });
    expect(await screen.findByText("Nothing new came in")).toBeTruthy();
    expect(main().queryByText("Worth a look")).toBeNull();
  });

  it("shows a folder the server refused in its words", async () => {
    open({ last: ran({ refused: "no photo in it has a JSON file beside it" }) });
    expect(await screen.findByText("That folder cannot be used")).toBeTruthy();
    expect(main().getByText("no photo in it has a JSON file beside it").getAttribute("translate")).toBe("no");
    press("Choose another…");
    expect(await screen.findByRole("dialog", { name: "Move from Google Photos" })).toBeTruthy();
  });

  it("tries the same again after a move that broke off", async () => {
    const { sent } = open({ last: ran({ apply: true, failed: "the index cannot be written" }) }, { [POST]: accepted });
    expect(await screen.findByText("It broke off")).toBeTruthy();
    expect(main().getByText("the index cannot be written")).toBeTruthy();
    press("Try again");
    await waitFor(() => expect(sent).toEqual([sentStart(true)]));
  });

  it("offers no folder to choose when login is off, and says why", async () => {
    openImports({}, {}, { noLogin: true });
    await screen.findByRole("region", { name: "From another service" });
    expect(group().getByText(/login is off \(--no-login\)/)).toBeTruthy();
    expect(main().queryByRole("button", { name: "Choose the folder…" })).toBeNull();
    cleanup();
    // An end that offers another folder to whoever is logged in.
    open({ last: ran({ report: report({}, { new: 0, new_bytes: 0, already_there: 30 }) }) }, {}, { noLogin: true });
    await screen.findByText("Everything seems to be in the library already");
    expect(main().queryByRole("button", { name: "Choose another…" })).toBeNull();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    for (const openPage of [openImports, open]) {
      const { reads } = openPage({}, {}, { account: member });
      expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
      expect(reads["/api/admin/migrate"]).toBeUndefined();
      cleanup();
    }
  });
});

// What whoever runs the server has fixed: the screen shows it and says so, and offers no way to change it.
describe("with every setting fixed", () => {
  const NOTE = "Set by whoever runs this server.";
  const NAMES = ["listen", "backup", "search", "folders", "libraries"];
  const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });
  /** The buttons whose names say they change something fixed. */
  const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

  test("moving in says who decides and starts nothing", async () => {
    openAt(IMPORTS, world({ "GET /api/admin/migrate": state({}) }));
    await screen.findByRole("region", { name: "From another service" });
    expect(await group().findByText(NOTE)).toBeTruthy();
    expect(buttons(/choose/i)).toEqual([]);
  });
});
