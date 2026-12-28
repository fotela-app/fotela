import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { uptimeText } from "./System";
import { member, openAt, refusal, resources, serverState } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const PATH = "/admin/system?library=family";

const section = async (name: string) => within((await screen.findByRole("heading", { name })).closest("section")!);

describe("the system page", () => {
  it("says it is loading until the server has answered", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/admin/server": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    await act(async () => answer({ body: serverState() }));
    expect(await screen.findByRole("heading", { name: "System", level: 1 })).toBeTruthy();
  });

  it("shows how busy the processor is from its load, and the memory used of the total and fotela's own", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    const computer = await section("This computer");
    // A load of 1.25 over 4 cores.
    const figure = computer.getByText("31% busy");
    expect(figure.getAttribute("title")).toContain("Load 1.25, 0.9, 0.5");
    expect(figure.getAttribute("title")).toContain("A load of 4 keeps every core busy.");
    expect(computer.getByText("Load 1.25, 0.9, 0.5").className).toBe("sr-only");
    expect(computer.getByText("4 cores")).toBeTruthy();
    expect(computer.getByText("fotela uses 3.5% of it")).toBeTruthy();
    expect(computer.getByText("10 GB of 16 GB")).toBeTruthy();
    expect(computer.getByText("fotela uses 180 MB")).toBeTruthy();
    expect(computer.getByText("Read again every 10 seconds.")).toBeTruthy();
    const processor = computer.getByRole("progressbar", { name: "Processor in use" });
    expect([processor.getAttribute("value"), processor.getAttribute("max")]).toEqual(["1.25", "4"]);
    expect(computer.getByRole("progressbar", { name: "Memory in use" }).getAttribute("aria-valuetext")).toBe("10 GB used of 16 GB");
  });

  it("shows the cores, and says fotela's share comes in a few seconds, where there is no load to show", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ resources: resources({ process_cpu_percent: null, load_average: null, process_memory: null }) }) } });
    const computer = await section("This computer");
    expect(computer.getByText("4 cores")).toBeTruthy();
    expect(computer.getByText("How much of it fotela uses shows in a few seconds.")).toBeTruthy();
    expect(computer.queryByText(/^Load /)).toBeNull();
    expect(computer.queryByRole("progressbar", { name: "Processor in use" })).toBeNull();
    expect(computer.queryByText(/^fotela uses .* MB/)).toBeNull();
  });

  it("says what waits for the storage of the originals, and nothing of one where there is none", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    await screen.findByRole("heading", { name: "This computer" });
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
    expect(screen.getByText(/^It refuses the key\./)).toBeTruthy();
    expect(screen.getByText("fotela keeps trying, and its log says more.")).toBeTruthy();
    expect(screen.getByText(/^Until it is back, .* cannot be opened or downloaded\./)).toBeTruthy();
    expect(screen.getByText(/^Since /)).toBeTruthy();
    expect(screen.queryByText("Every original is there.")).toBeNull();
    expect(document.querySelector('[aria-description="The storage of the originals is not available"]')?.getAttribute("href")).toContain("/admin/system");
    await show({ ...none, trouble: "a word of a later server" });
    expect(await screen.findByText(/^Something is wrong with it\./)).toBeTruthy();
    await show({ ...none, damaged: 2 });
    expect(await screen.findByText(/^2 originals are damaged both here and there/)).toBeTruthy();
  });

  it("reads the server again every 10 seconds while the section is open", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const { world, reads } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect(await screen.findByText("fotela uses 3.5% of it")).toBeTruthy();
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
    expect(await screen.findByText("fotela uses 12% of it")).toBeTruthy();
  });

  it("says how long the server has run in its two largest units", () => {
    expect(uptimeText(3 * 86_400 + 4 * 3600 + 59)).toBe("3 days, 4 hours");
    expect(uptimeText(86_400 + 30)).toBe("1 day");
    expect(uptimeText(5 * 3600 + 12 * 60)).toBe("5 hours, 12 minutes");
    expect(uptimeText(61)).toBe("1 minute");
    expect(uptimeText(59)).toBe("Less than a minute");
  });

  it("says its version and how long it has run, then the data directory and the lock", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect(await screen.findByRole("heading", { name: "fotela 0.0.1" })).toBeTruthy();
    expect(screen.getByText("Up 3 days, 4 hours.")).toBeTruthy();
    const files = await section("Where fotela keeps its files");
    expect(files.getByText("/srv/fotela").getAttribute("translate")).toBe("no");
    expect(files.getByText(/^A file lock/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Licences of the software in this page" })).toBeTruthy();
  });

  it("names each helper found, and says what a person sees for one that is not", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect((await screen.findByText("fotela-raw (included)")).getAttribute("translate")).toBe("no");
    expect(screen.getByText("ffmpeg (found on this computer)")).toBeTruthy();
    expect(screen.getByText("None found: HEIC photos show a placeholder instead of a thumbnail.")).toBeTruthy();
    expect(screen.getByText("None found: this server cannot make backups.")).toBeTruthy();
    expect(screen.getAllByText("Not found")).toHaveLength(2);
  });

  it("shows what recovery did at the start, in the server's words, or that nothing needed it", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect(await screen.findByText("Nothing needed repair when it started.")).toBeTruthy();
    world.routes["GET /api/admin/server"] = { body: serverState({ recovery: ["removed 2 staging files of an import that stopped"] }) };
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "server"] });
    });
    const note = await screen.findByText("removed 2 staging files of an import that stopped");
    expect(note.getAttribute("lang")).toBe("en");
    expect(screen.queryByText("Nothing needed repair when it started.")).toBeNull();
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

// What whoever runs the server has fixed: the page says so in place of the figures.
it("with the computer hidden says so, and shows neither a path nor a figure of the computer", async () => {
  const none = { cpu_cores: 0, load_average: null, process_cpu_percent: null, memory_total: 0, memory_available: 0, process_memory: null, disk_total: 0, disk_available: 0 };
  openAt(PATH, { "GET /api/admin/server": { body: serverState({ fixed: ["computer"], data_dir: null, resources: resources(none) }) } });
  expect(await screen.findByText("Whoever runs this server keeps the figures of its computer to themselves.")).toBeTruthy();
  for (const gone of ["This computer", "Processor", "Memory", "Data directory", "Where fotela keeps its files"]) expect(screen.queryByText(gone)).toBeNull();
});
