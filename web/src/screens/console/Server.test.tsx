import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, test, vi } from "vitest";
import { uptimeText } from "./Server";
import { member, openAt, refusal, resources, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const PATH = "/admin/address?library=family";

describe("the server section", () => {
  it("says it is loading until the server has answered", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/admin/server": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    await act(async () => answer({ body: serverState() }));
    expect(await screen.findByRole("heading", { name: "Server", level: 1 })).toBeTruthy();
  });

  it("shows how busy the processor is from its load, memory used of the total and fotela's own, and the disk free with a bar", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    const section = within((await screen.findByRole("heading", { name: "This computer" })).closest("section")!);
    // A load of 1.25 over 4 cores.
    expect(section.getByText("31%")).toBeTruthy();
    expect(section.getByText("4 cores")).toBeTruthy();
    expect(section.getByText("Load 1.25, 0.9, 0.5")).toBeTruthy();
    expect(section.getByText("fotela uses 3.5% of it.")).toBeTruthy();
    expect(section.getByText("10 GB")).toBeTruthy();
    expect(section.getByText("of 16 GB")).toBeTruthy();
    expect(section.getByText("fotela uses 180 MB.")).toBeTruthy();
    expect(section.getByText("600 GB used of 1 TB")).toBeTruthy();
    expect(section.getByText("400 GB")).toBeTruthy();
    const disk = section.getByRole("meter", { name: "Disk space in use" });
    expect([disk.getAttribute("value"), disk.getAttribute("max")]).toEqual(["600000000000", "1000000000000"]);
    expect(section.getByRole("meter", { name: "Memory in use" }).getAttribute("aria-valuetext")).toBe("10 GB used of 16 GB");
  });

  it("says what waits for the storage of the originals, and nothing of one where there is none", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    await screen.findByRole("heading", { name: "What fotela keeps" });
    expect(screen.queryByText("Storage of the originals")).toBeNull();
    const show = async (originals: unknown) => {
      world.routes["GET /api/admin/server"] = { body: serverState({ originals }) };
      await act(async () => {
        await client.refetchQueries({ queryKey: ["admin", "server"] });
      });
    };
    await show({ waiting: 0, waiting_bytes: 0, late: false, to_delete: 0, away: false, damaged: 0 });
    expect(await screen.findByText("Every original is there.")).toBeTruthy();
    expect(screen.queryByText("Behind")).toBeNull();
    await show({ waiting: 3, waiting_bytes: 12_000_000, oldest: "2026-12-26T10:00:00Z", late: true, to_delete: 0, away: false, damaged: 0 });
    expect(await screen.findByText(/^3 originals \(12 MB\) are still to be moved there/)).toBeTruthy();
    expect(screen.getByText("Behind")).toBeTruthy();
    const none = { waiting: 0, waiting_bytes: 0, late: false, to_delete: 0, away: false, damaged: 0 };
    await show({ ...none, away: true, trouble: "key", trouble_since: "2026-12-26T10:00:00Z" });
    expect(await screen.findByText("Not available")).toBeTruthy();
    expect(screen.getByText(/It refuses the key\..*cannot be opened or downloaded\./)).toBeTruthy();
    expect(screen.queryByText("Every original is there.")).toBeNull();
    expect(document.querySelector('[aria-description="The storage of the originals is not available"]')?.getAttribute("href")).toContain("/admin/system");
    await show({ ...none, trouble: "a word of a later server" });
    expect(await screen.findByText(/^Something is wrong with it\./)).toBeTruthy();
    await show({ ...none, damaged: 2 });
    expect(await screen.findByText(/^2 originals are damaged both here and there/)).toBeTruthy();
  });

  it("shows what fotela keeps, and a size not measured yet as being measured", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    const storage = () => within(screen.getByRole("heading", { name: "What fotela keeps" }).closest("section")!);
    await screen.findByRole("heading", { name: "What fotela keeps" });
    expect(storage().getByText("52 GB").hasAttribute("data-format")).toBe(true);
    expect(storage().getByText("1.5 GB")).toBeTruthy();
    expect(storage().getByText("90 MB")).toBeTruthy();
    // The three together, beside the heading.
    expect(storage().getByText("53.6 GB")).toBeTruthy();
    world.routes["GET /api/admin/server"] = { body: serverState({ resources: resources({ thumbnails_bytes: null, index_bytes: null, process_cpu_percent: null, load_average: null }) }) };
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "server"] });
    });
    await waitFor(() => expect(storage().getAllByText("Being measured")).toHaveLength(2));
    expect(screen.getByText("How much of it fotela uses shows in a few seconds.")).toBeTruthy();
    expect(screen.queryByText(/^Load /)).toBeNull();
  });

  it("reads the server again every 10 seconds while the section is open", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const { world, reads } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect(await screen.findByText("fotela uses 3.5% of it.")).toBeTruthy();
    const before = reads["/api/admin/server"]!;
    world.routes["GET /api/admin/server"] = { body: serverState({ resources: resources({ process_cpu_percent: 12 }) }) };
    await act(async () => {
      await vi.advanceTimersByTimeAsync(9_000);
    });
    expect(reads["/api/admin/server"]).toBe(before);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_100);
    });
    expect(reads["/api/admin/server"]).toBe(before + 1);
    expect(await screen.findByText("fotela uses 12% of it.")).toBeTruthy();
  });

  it("says how long the server has run in its two largest units", () => {
    expect(uptimeText(3 * 86_400 + 4 * 3600 + 59)).toBe("3 days, 4 hours");
    expect(uptimeText(86_400 + 30)).toBe("1 day");
    expect(uptimeText(5 * 3600 + 12 * 60)).toBe("5 hours, 12 minutes");
    expect(uptimeText(61)).toBe("1 minute");
    expect(uptimeText(59)).toBe("Less than a minute");
  });

  it("says it runs, with its version and how long, then the data directory, the lock, the login and the emptying of the trash", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ empty_trash: true }) } });
    expect(await screen.findByText("fotela 0.0.1")).toBeTruthy();
    const page = within(screen.getByRole("main"));
    expect(page.getByRole("heading", { name: "Running" })).toBeTruthy();
    expect(page.getByText("up 3 days, 4 hours")).toBeTruthy();
    expect(page.getByText("/srv/fotela").getAttribute("translate")).toBe("no");
    expect(page.getByText(/^A file lock/)).toBeTruthy();
    expect(page.getByText("People log in with their accounts.")).toBeTruthy();
    expect(page.getByText(/^Every day, what has been in the trash/)).toBeTruthy();
  });

  it("names each helper found, and says what a person sees for one that is not", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect((await screen.findByText("fotela-raw (included)")).getAttribute("translate")).toBe("no");
    expect(screen.getByText("ffmpeg (found on this computer)")).toBeTruthy();
    expect(screen.getByText("None found: HEIC photos show a placeholder instead of a thumbnail.")).toBeTruthy();
    expect(screen.getByText("None found: this server cannot make backups.")).toBeTruthy();
  });

  it("shows what recovery did at the start, in the server's words, or that nothing needed it", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect(await screen.findByText("Nothing needed repair.")).toBeTruthy();
    world.routes["GET /api/admin/server"] = { body: serverState({ recovery: ["removed 2 staging files of an import that stopped"] }) };
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "server"] });
    });
    const note = await screen.findByText("removed 2 staging files of an import that stopped");
    expect(note.getAttribute("lang")).toBe("en");
    expect(screen.queryByText("Nothing needed repair.")).toBeNull();
  });

  it("says when login is off, in the status and beside the login", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ login: "off" }) } });
    expect(await screen.findByRole("heading", { name: "Running, with login off" })).toBeTruthy();
    expect(screen.getByText(/^Login is off \(--no-login\)/)).toBeTruthy();
  });

  it("says where the server listens and where each value came from", async () => {
    openAt(PATH, {
      "GET /api/admin/server": { body: serverState({ origins: { value: ["http://nas.local:8470"], from: "saved" }, trust_proxy: { value: [], from: "default" } }) },
    });
    const section = (await screen.findByRole("heading", { name: "Where the server listens" })).closest("section")!;
    expect(within(section).getByText("127.0.0.1:8470")).toBeTruthy();
    expect(within(section).getByText("http://nas.local:8470").getAttribute("translate")).toBe("no");
    expect(within(section).getByText(/^Saved on the server\./)).toBeTruthy();
    expect(within(section).queryByText(/^Set on the command line/)).toBeNull();
  });

  it("is read-only and names the flag when the server was started with one", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ listen: { value: "127.0.0.1:8470", from: "flag", flag: "--port" } }) } });
    expect(await screen.findByText("Set on the command line with --port.")).toBeTruthy();
    expect(screen.getByText("--port").getAttribute("translate")).toBe("no");
    expect(screen.getByText(/^The server was started with --port, so where it listens is the command line's/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change where it listens" })).toBeNull();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } }, { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/admin/server"]).toBeUndefined();
  });

  it("leaves the section and reads the session again when the server answers 403", async () => {
    const { router, reads } = openAt(PATH, { "GET /api/admin/server": refusal(403, "no") });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
    await waitFor(() => expect(reads["/api/v1/session"]).toBeGreaterThan(1));
  });

  it("offers to try again when the first reading fails, and keeps what is shown when a later one does", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": refusal(500, "x") });
    expect(await screen.findByRole("button", { name: "Try again" })).toBeTruthy();
    world.routes["GET /api/admin/server"] = { body: serverState() };
    await act(async () => {
      screen.getByRole("button", { name: "Try again" }).click();
    });
    expect(await screen.findByText("fotela 0.0.1")).toBeTruthy();
    world.routes["GET /api/admin/server"] = refusal(500, "x");
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "server"] });
      // The query tells its observers on a timeout of its own.
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(client.getQueryState(["admin", "server"])?.status).toBe("error");
    expect(screen.getByText("fotela 0.0.1")).toBeTruthy();
  });
});

// What whoever runs the server has fixed: the screen shows it and says so, and offers no way to change it.
describe("with every setting fixed", () => {
  const NOTE = "Set by whoever runs this server.";
  const NAMES = ["listen", "backup", "search", "folders", "libraries"];
  const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });
  /** The buttons whose names say they change something fixed. */
  const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

  test("where the server listens is shown and cannot be changed", async () => {
    openAt("/admin/address", world());
    expect(await screen.findByText("127.0.0.1:8470")).toBeTruthy();
    expect(screen.getByText(NOTE)).toBeTruthy();
    expect(buttons(/change/i)).toEqual([]);
  });
});

test("with the computer hidden the page shows what fotela keeps, and neither a path nor a figure of the computer", async () => {
  const none = { cpu_cores: 0, load_average: null, process_cpu_percent: null, memory_total: 0, memory_available: 0, process_memory: null, disk_total: 0, disk_available: 0 };
  openAt("/admin/address", { "GET /api/admin/server": { body: serverState({ fixed: ["computer"], data_dir: null, resources: resources(none) }) } });
  expect(await screen.findByText("What fotela keeps")).toBeTruthy();
  expect(screen.getByText("on disk").parentElement?.textContent).toMatch(/53\.6|53\.59/);
  for (const gone of ["This computer", "Processor", "Memory", "Data directory"]) expect(screen.queryByText(gone)).toBeNull();
});
