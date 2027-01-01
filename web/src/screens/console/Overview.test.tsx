import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { counts, member, openAt, resources, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin?library=family";

const last = (complete: boolean, more: Record<string, unknown> = {}) => ({
  backup_id: "b1",
  time: new Date(Date.now() - 2 * 3600_000).toISOString(),
  complete,
  ...more,
});
const backup = (more: Record<string, unknown> = {}) => ({ supported: true, settable: true, external_libraries: [], dir: "/backups", last: last(true), ...more });
const running = { started: "2026-12-01T10:00:00Z", step: "originals", files_done: 1, files_total: 2, bytes_done: 41e9, bytes_total: 100e9 };
/** A server with a complete backup, and whatever else is said. */
const world = (more: Record<string, Route> = {}): Record<string, Route> => ({ "GET /api/backup": { body: backup() }, ...more });
const server = (more: Record<string, unknown> = {}): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState(more) } });

const pack = { id: "eg2", name: "EmbeddingGemma 2", family: "eg2", dim: 768, licence: "Apache-2.0", size: 942_000_000, installed: false, removable: false };
const neverSetUp: Route = { body: { ready: false, model: "eg2", speed: "low", packs: [pack], speeds: [], helper: { where: "this" } } };

/** The page itself: the sidebar says some of the same words. */
const page = () => within(screen.getByRole("main"));
const heading = (name: string) => waitFor(() => page().getByRole("heading", { name }));
const group = (name: string) => within(page().getByRole("heading", { name }).closest("section")!);
const hrefs = (name: string) => group(name).getAllByRole("link").map((link) => link.getAttribute("href"));

describe("how the server stands", () => {
  it("says all is well with a complete backup and a search never set up, which it only offers", async () => {
    openAt(PATH, world({ "GET /api/admin/search/model": neverSetUp }));
    await heading("All is well");
    expect(screen.getByRole("main").textContent).toContain("Backed up 2 hours ago. Nothing needs a look.");
    const offered = group("You could also").getByRole("link", { name: /Set up search/ });
    expect(offered.textContent).toContain("A download of 942 MB");
    expect(offered.getAttribute("href")).toBe("/admin/search?library=family");
    // Two libraries: the server is not new, so nothing else is offered.
    expect(group("You could also").getAllByRole("link")).toHaveLength(1);
  });

  it("does not offer to set search up while its model is being downloaded", async () => {
    openAt(PATH, world({ "GET /api/admin/search/model": { body: { ...(neverSetUp as { body: object }).body, download: { model: "eg2", done: 1, total: 942_000_000 } } } }));
    await heading("All is well");
    expect(page().queryByText("Set up search")).toBeNull();
  });

  it("shows an incomplete backup as a row that leads to Backup", async () => {
    openAt(PATH, world({ "GET /api/backup": { body: backup({ last: last(false, { problem_count: 3 }) }) } }));
    await heading("1 thing needs a look");
    expect(page().getByText("The rest is running.")).toBeTruthy();
    const [row] = page().getAllByRole("link", { name: /The last backup is not complete/ });
    expect(row!.getAttribute("href")).toBe("/admin/backup?library=family");
    expect(row!.textContent).toContain("3 files could not be copied");
    // The page's own row below a phone's width says the same beside its dot.
    const phone = group("Care").getByRole("link", { name: "Backup" });
    expect(phone.getAttribute("aria-description")).toBe("The last backup is not complete");
    expect(phone.querySelector(".bg-danger")).toBeTruthy();
  });

  it("counts several things and says the backup is complete beside them", async () => {
    openAt(PATH, world({ "GET /api/watch": { body: { folders: [], problem: "bad" } }, ...server({ originals: { waiting: 0, waiting_bytes: 0, late: true, to_delete: 0, away: false, damaged: 1 } }) }));
    await heading("3 things need a look");
    expect(screen.getByRole("main").textContent).toContain("Backed up 2 hours ago. The rest is running.");
  });

  it("does not say all is well where the watched folders could not be read, and reads them again when asked", async () => {
    const { world: now, reads } = openAt(PATH, world({ "GET /api/watch": { status: 500, body: { error: "broke", code: "x" } } }));
    await heading("Some of this could not be read");
    expect(page().queryByText("All is well")).toBeNull();
    now.routes["GET /api/watch"] = { body: { folders: [] } };
    const before = reads["/api/watch"]!;
    await act(async () => page().getByRole("button", { name: "Try again" }).click());
    await heading("All is well");
    expect(reads["/api/watch"]).toBe(before + 1);
  });

  it("does not say the rest is running beside something wrong where a reading failed", async () => {
    openAt(PATH, world({ "GET /api/backup": { body: backup({ last: last(false) }) }, "GET /api/watch": { status: 500, body: { error: "broke", code: "x" } } }));
    await heading("1 thing needs a look");
    expect(await page().findByText("Some of this could not be read")).toBeTruthy();
    expect(page().getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(page().queryByText("The rest is running.")).toBeNull();
  });

  it("says it is reading until all four readings are there", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    openAt(PATH, world({ "GET /api/watch": () => new Promise((resolve) => (answer = resolve)) }));
    await heading("Reading how the server stands…");
    expect(page().queryByText("All is well")).toBeNull();
    await act(async () => answer({ body: { folders: [] } }));
    await heading("All is well");
  });

  it("says that it runs with login off, and how to use accounts", async () => {
    openAt(PATH, world(server({ login: "off", libraries: [counts("family")] })), { noLogin: true });
    await heading("Running, with login off");
    expect(page().getByText("Anyone who reaches this server can see and change everything.")).toBeTruthy();
    expect(group("This server").getByText("Login is off")).toBeTruthy();
    expect(group("This server").getByText("Start the server without --no-login to use accounts")).toBeTruthy();
    expect(page().queryByText("You could also")).toBeNull();
  });

  it("says that it backs up, with how far it is, and where that leads", async () => {
    openAt(PATH, world({ "GET /api/backup": { body: backup({ running }) } }));
    await heading("Backing up");
    expect(page().getByText("Nothing needs a look.")).toBeTruthy();
    const row = group("Happening now").getByRole("link", { name: /Backup to \/backups/ });
    expect(row.getAttribute("href")).toBe("/admin/backup?library=family");
    expect(row.textContent).toContain("41% · 41 GB of 100 GB");
    expect(within(row).getByRole("progressbar", { name: "Progress of the backup" }).getAttribute("value")).toBe("41000000000");
  });
});

describe("what runs", () => {
  it("has a row for the job and for what goes on beside it, each leading to its page, and a running backup once", async () => {
    const job = (kind: string, more: Record<string, unknown> = {}) => ({ kind, started: "2026-12-01T10:00:00Z", progress: { done: 5, total: 10 }, ...more });
    const { world: now, client } = openAt(
      PATH,
      world({ "GET /api/admin/jobs": { body: { running: job("scan", { library: "trips" }), beside: job("put_back"), last: {} } } }),
    );
    await waitFor(() => expect(hrefs("Happening now")).toEqual(["/admin/libraries/trips?library=family", "/admin/backup?library=family"]));
    expect(group("Happening now").getByText("Scanning Name trips")).toBeTruthy();
    expect(group("Happening now").getByText("Putting back missing files")).toBeTruthy();
    now.routes["GET /api/backup"] = { body: backup({ running }) };
    now.routes["GET /api/admin/jobs"] = { body: { running: job("backup"), last: {} } };
    await act(async () => {
      await client.refetchQueries();
    });
    await waitFor(() => expect(hrefs("Happening now")).toEqual(["/admin/backup?library=family"]));
  });

  it("has no group when nothing runs", async () => {
    openAt(PATH, world());
    await heading("All is well");
    expect(page().queryByText("Happening now")).toBeNull();
  });
});

describe("the rest of the page", () => {
  it("offers to bring photos and invite the family on a new server", async () => {
    openAt(PATH, world(server({ libraries: [counts("family", { assets: 999 })] })));
    await heading("All is well");
    expect(hrefs("You could also")).toEqual(["/admin/imports?library=family", "/family"]);
  });

  it("offers nothing for a search that is fixed, and no group when there is nothing to offer", async () => {
    openAt(PATH, world({ "GET /api/admin/search/model": neverSetUp, ...server({ fixed: ["search"] }) }));
    await heading("All is well");
    expect(page().queryByText("You could also")).toBeNull();
  });

  it("leads to every page of administration, to the family and to what the server is", async () => {
    openAt(PATH, world());
    await heading("All is well");
    expect([...hrefs("Photos"), ...hrefs("Care"), ...hrefs("Server")].map((href) => href!.split("?")[0])).toEqual([
      "/admin/libraries",
      "/admin/imports",
      "/admin/search",
      "/admin/faces",
      "/admin/duplicates",
      "/admin/places",
      "/admin/backup",
      "/admin/maintenance",
      "/admin/address",
      "/admin/system",
    ]);
    expect(hrefs("This server")).toEqual(["/family", "/admin/system?library=family"]);
    expect(group("This server").getByRole("link", { name: /fotela 0\.0\.1/ }).textContent).toContain("up 3 days, 4 hours");
  });

  it("shows the disk as free of its total, and what fotela keeps beside what is not its own", async () => {
    openAt(PATH, world());
    await heading("All is well");
    const disk = group("Disk");
    expect(disk.getByText("400 GB free of 1 TB")).toBeTruthy();
    const sizes = () => disk.getAllByRole("definition").map((one) => one.textContent);
    expect(disk.getAllByRole("term").map((one) => one.textContent)).toEqual(["Originals", "Thumbnails, faces and index", "Not fotela’s"]);
    // 600 GB used, of which fotela's are 52 GB and 1.59 GB.
    expect(sizes()).toEqual(["52 GB", "1.6 GB", "546.4 GB"]);
  });

  it("says in words that the disk is almost full, from nine tenths on", async () => {
    openAt(PATH, world(server({ resources: resources({ disk_total: 1e12, disk_available: 1e11 }) })));
    expect(await screen.findByText("Almost full: 100 GB free of 1 TB")).toBeTruthy();
    cleanup();
    openAt(PATH, world(server({ resources: resources({ disk_total: 1e12, disk_available: 1.01e11 }) })));
    expect(await screen.findByText("101 GB free of 1 TB")).toBeTruthy();
  });

  it("counts only the originals not moved yet where they are kept in a storage, and says what is not measured", async () => {
    openAt(
      PATH,
      world(
        server({
          originals: { waiting: 1, waiting_bytes: 3e9, late: false, to_delete: 0, away: false, damaged: 0 },
          resources: resources({ thumbnails_bytes: null }),
        }),
      ),
    );
    await heading("All is well");
    const disk = group("Disk");
    expect(disk.getAllByRole("term")[0]!.textContent).toBe("Originals not moved yet");
    expect(disk.getAllByRole("definition").map((one) => one.textContent)).toEqual(["3 GB", "Being measured", "Being measured"]);
  });

  it("shows no figure of the computer when it is hidden", async () => {
    const none = { cpu_cores: 0, load_average: null, process_cpu_percent: null, memory_total: 0, memory_available: 0, process_memory: null, disk_total: 0, disk_available: 0 };
    openAt(PATH, world(server({ fixed: ["computer"], data_dir: null, resources: resources(none) })));
    await heading("All is well");
    const kept = group("What fotela keeps here");
    expect(kept.getAllByRole("term").map((one) => one.textContent)).toEqual(["Originals", "Thumbnails, faces and index"]);
    expect(kept.getByText("53.6 GB")).toBeTruthy();
    expect(screen.getByRole("main").textContent).not.toMatch(/free|Not fotela|Disk|cannot be read|Memory|Processor/);
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(PATH, world(), { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/admin/server"]).toBeUndefined();
  });
});
