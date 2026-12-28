import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { counts, member, openAt, refusal, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

// The library of the address is not the one the photos show.
const FAMILY = "/admin/libraries/family?library=trips";
const TRIPS = "/admin/libraries/trips?library=family";
const state = { "GET /api/admin/server": { body: serverState({ libraries: [counts("family"), counts("trips")] }) } };

/** A group of the page, by its title. */
const group = async (name: string) => within((await screen.findByRole("heading", { name, level: 2 })).closest("section")!);
/** The dialog of a scan's two choices. */
const options = async () => {
  fireEvent.click(await screen.findByRole("button", { name: "Scan with options…" }));
  return within(await screen.findByRole("dialog", { name: "Scan Name trips", hidden: true }));
};
const main = () => within(screen.getByRole("main"));

describe("a library's page", () => {
  it("says that there is nothing there for a library the server's list has not", async () => {
    openAt("/admin/libraries/pets", state);
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Details" })).toBeNull();
  });

  it("is that of the address's library, with its name, its counts and the way back", async () => {
    openAt(FAMILY, state);
    const heading = await screen.findByRole("heading", { name: "Name family", level: 1 });
    // A person gave it: the browser is not to translate it.
    expect(heading.closest("[translate=no]")).toBeTruthy();
    expect(screen.getByRole("heading", { name: "12 photos and videos" })).toBeTruthy();
    expect(main().getByText("2.5 MB").hasAttribute("data-format")).toBe(true);
    expect(main().getByRole("link", { name: "Libraries" }).getAttribute("href")).toBe("/admin/libraries?library=trips");
    const details = await group("Details");
    expect(details.getByText("family").getAttribute("translate")).toBe("no");
    expect(details.getByText("Journal records")).toBeTruthy();
    expect(details.getByText("40").hasAttribute("data-format")).toBe(true);
  });

  it("has a folder with scans when the library is external, and none when fotela keeps it", async () => {
    openAt(TRIPS, state);
    const folder = await group("Folder");
    expect(folder.getByRole("button", { name: "Scan now" })).toBeTruthy();
    expect(folder.getByText("A scan adds new photos, follows moved ones and marks missing ones.")).toBeTruthy();
    expect(main().getByText(/external library$/)).toBeTruthy();
    cleanup();
    openAt(FAMILY, state);
    await screen.findByRole("heading", { name: "Who can see it" });
    expect(screen.queryByRole("heading", { name: "Folder" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Scan/ })).toBeNull();
    expect(main().queryByText(/external library/)).toBeNull();
  });

  it("says of an external library on an encrypted server that its photos are not encrypted", async () => {
    const encrypted = { "GET /api/admin/server": { body: serverState({ mode: "encrypted" }) } };
    const said = /External library: its photos stay in a folder on the server and are not encrypted\. Everything fotela adds to them is\.$/;
    openAt(TRIPS, encrypted);
    await screen.findByRole("button", { name: "Scan now" });
    expect(main().getByText(said)).toBeTruthy();
    cleanup();
    openAt(FAMILY, encrypted);
    await screen.findByRole("heading", { name: "Who can see it" });
    await waitFor(() => expect(main().getByText(/· encrypted$/)).toBeTruthy());
    expect(main().queryByText(said)).toBeNull();
  });

  it("says it is loading until the server has answered", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(FAMILY, { "GET /api/admin/server": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    await act(async () => answer({ body: serverState() }));
    expect(await screen.findByRole("heading", { name: "Details" })).toBeTruthy();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(FAMILY, state, { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/admin/server"]).toBeUndefined();
    expect(reads["/api/admin/jobs"]).toBeUndefined();
    expect(reads["/api/v1/libraries/family/access"]).toBeUndefined();
  });
});

describe("scanning an external library", () => {
  const SCAN = "POST /api/admin/libraries/trips/scan";

  it("starts a plain scan at once, and follows it", async () => {
    const { sent, reads } = openAt(TRIPS, { ...state, [SCAN]: { status: 202, body: {} } });
    fireEvent.click(await screen.findByRole("button", { name: "Scan now" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/trips/scan", method: "POST", body: { full: false, accept_empty: false } }]));
    await waitFor(() => expect(reads["/api/admin/jobs"]).toBe(2));
  });

  it("starts a scan with what was chosen in the dialog", async () => {
    const { sent } = openAt(TRIPS, { ...state, [SCAN]: { status: 202, body: {} } });
    const dialog = await options();
    fireEvent.click(dialog.getByLabelText("Read every file again"));
    fireEvent.click(dialog.getByLabelText("Accept an empty folder"));
    fireEvent.click(dialog.getByRole("button", { name: "Scan", hidden: true }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/trips/scan", method: "POST", body: { full: true, accept_empty: true } }]));
    expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
  });

  it("shows a scan that runs with its progress, reads it every 2 seconds, and stops once it has ended", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const running = { kind: "scan", library: "trips", started: "2026-12-04T10:00:00Z", progress: { done: 3, total: 10 } };
    const { world, reads } = openAt(TRIPS, { ...state, "GET /api/admin/jobs": { body: { running, last: {} } } });
    const bar = await screen.findByRole("progressbar", { name: "Progress of the scan" });
    expect(bar.getAttribute("value")).toBe("3");
    expect(screen.queryByRole("button", { name: "Scan now" })).toBeNull();
    const before = reads["/api/admin/jobs"]!;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(reads["/api/admin/jobs"]).toBe(before + 1);
    const last = { library: "trips", started: "2026-12-04T10:00:00Z", finished: "2026-12-04T10:00:09Z", ok: true, summary: "10 files scanned (10 read): 10 new assets" };
    world.routes["GET /api/admin/jobs"] = { body: { last: { scan: last } } };
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(await screen.findByText("10 files scanned (10 read): 10 new assets")).toBeTruthy();
    // What the scan changed is read again: the counts.
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(2));
    const after = reads["/api/admin/jobs"]!;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(reads["/api/admin/jobs"]).toBe(after);
  });

  it("shows the last scan of the library with what it could not read", async () => {
    const last = {
      library: "trips",
      started: "2026-12-04T10:00:00Z",
      finished: "2026-12-04T10:00:09Z",
      ok: false,
      summary: "2 files scanned (1 read): 1 new assets; 1 could not be read",
      findings: [{ path: "x:1:b.jpg", reason: "cannot be opened: Permission denied" }],
    };
    openAt(TRIPS, { ...state, "GET /api/admin/jobs": { body: { last: { scan: last } } } });
    expect(await screen.findByText("Did not complete cleanly")).toBeTruthy();
    expect(screen.getByText("x:1:b.jpg").getAttribute("translate")).toBe("no");
    expect(screen.getByText("cannot be opened: Permission denied")).toBeTruthy();
  });

  it("shows nothing of the last scan of another library", async () => {
    const last = { library: "family", started: "2026-12-04T10:00:00Z", finished: "2026-12-04T10:00:09Z", ok: true, summary: "done" };
    const { reads } = openAt(TRIPS, { ...state, "GET /api/admin/jobs": { body: { last: { scan: last } } } });
    await screen.findByRole("button", { name: "Scan now" });
    await waitFor(() => expect(reads["/api/admin/jobs"]).toBeGreaterThan(0));
    expect(screen.queryByText("Last scan")).toBeNull();
  });

  it("shows the sentence of a refused scan and keeps what was chosen", async () => {
    openAt(TRIPS, { ...state, [SCAN]: refusal(409, "a verify is running") });
    const dialog = await options();
    fireEvent.click(dialog.getByLabelText("Read every file again"));
    fireEvent.click(dialog.getByRole("button", { name: "Scan", hidden: true }));
    expect((await (await group("Folder")).findByRole("alert")).textContent).toBe("a verify is running");
    expect(((await options()).getByLabelText("Read every file again") as HTMLInputElement).checked).toBe(true);
  });

  it.each([
    [{ kind: "backup" }, "A backup is running. Another job can start once it ends."],
    [{ kind: "scan", library: "archive" }, "A scan of archive is running. Another job can start once it ends."],
  ])("says another job runs when one does", async (job, said) => {
    openAt(TRIPS, { ...state, "GET /api/admin/jobs": { body: { running: { ...job, started: "t", progress: { done: 0, total: 0 } }, last: {} } } });
    expect(await screen.findByText(said)).toBeTruthy();
    expect(screen.queryByRole("progressbar", { name: "Progress of the scan" })).toBeNull();
  });
});

describe("who can see a library", () => {
  const ACCESS = "GET /api/v1/libraries/family/access";
  const access = {
    accounts: [
      { account_id: "A1", name: "Anna", level: "owner" },
      { account_id: "A2", name: "Tom", level: "reader" },
    ],
    groups: [{ group_id: "G1", name: "Cousins", level: "writer" }],
  };

  it("names each account and group with its level, and shares from the dialog", async () => {
    openAt(FAMILY, { ...state, [ACCESS]: { body: access } });
    const who = await group("Who can see it");
    await who.findByText("Anna");
    const row = (name: string) => who.getByText(name, { selector: "[translate=no]" }).closest("div.flex-wrap") as HTMLElement;
    expect(within(row("Anna")).getByText("Owner")).toBeTruthy();
    expect(within(row("Tom")).getByText("Can view")).toBeTruthy();
    expect(within(row("Cousins")).getByText("Can add and organise")).toBeTruthy();
    fireEvent.click(who.getByRole("button", { name: "Share Name family" }));
    expect(await screen.findByRole("dialog", { name: "Share Name family", hidden: true })).toBeTruthy();
  });

  it("says that only administrators see a library nobody has", async () => {
    openAt(FAMILY, { ...state, [ACCESS]: { body: { accounts: [], groups: [] } } });
    expect(await (await group("Who can see it")).findByText("Only administrators, until it is shared.")).toBeTruthy();
  });

  it("says it is loading in its row, and an error there, with the rest of the page", async () => {
    let answer: Route = { body: {} };
    let send: () => void = () => {};
    openAt(FAMILY, { ...state, [ACCESS]: () => new Promise((resolve) => ((send = () => resolve(answer as { body: unknown })), undefined)) });
    const who = await group("Who can see it");
    expect(who.getByText("Loading")).toBeTruthy();
    answer = refusal(400, "the access cannot be read");
    await act(async () => send());
    expect((await who.findByRole("alert")).textContent).toBe("the access cannot be read");
    expect(screen.getByRole("heading", { name: "Details" })).toBeTruthy();
  });

  it("is not said of a library the person's list has not", async () => {
    const { reads } = openAt(FAMILY, { ...state, "GET /api/v1/libraries": { body: { libraries: [] } } });
    await screen.findByRole("heading", { name: "Details" });
    await waitFor(() => expect(reads["/api/v1/libraries"]).toBeGreaterThan(0));
    expect(screen.queryByRole("heading", { name: "Who can see it" })).toBeNull();
    expect(reads["/api/v1/libraries/family/access"]).toBeUndefined();
  });
});

describe("what is worth a look", () => {
  const FLAGGED = "GET /api/libraries/family/time-zone";
  const flagged = { body: { months: [{ month: "2020-05", count: 40 }], other: 2 } };
  const one = (level: string) => ({ body: { libraries: [{ library_id: "Lfamily", slug: "family", name: "Name family", level, uploads: true, dated: 1, undated: 0, trashed: 0 }] } });

  it("leads to the time zones of that library", async () => {
    openAt(FAMILY, { ...state, [FLAGGED]: flagged });
    const link = await (await group("Worth a look")).findByRole("link", { name: /42 photos have no time zone/ });
    expect(link.getAttribute("href")).toBe("/settings/time-zones?library=family");
    expect(within(link).getByText("Their times may be hours off")).toBeTruthy();
  });

  it("is not asked of a library the administrator may only view", async () => {
    const { reads } = openAt(FAMILY, { ...state, [FLAGGED]: flagged, "GET /api/v1/libraries": one("reader") });
    await screen.findByRole("heading", { name: "Who can see it" });
    expect(reads["/api/libraries/family/time-zone"]).toBeUndefined();
    expect(screen.queryByRole("heading", { name: "Worth a look" })).toBeNull();
  });
});
