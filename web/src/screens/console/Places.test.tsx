import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mismatch, placesState } from "../../api/shapes";
import { member, openAt, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin/places?library=family";

const offered = { id: "2026-12-16.1", download: 82_247_010, size: 124_567_552 };
const file = { id: "2026-12-16.1", release: "2026-12-16.0", size: 124_567_552 };
const marksOffered = { id: "landmarks-2026-12-16.1", download: 275_000_000, size: 530_000_000 };
const marksFile = { id: "landmarks-2026-12-16.1", release: "2026-12-16.0", size: 530_000_000 };
const marksOff = (more: Record<string, unknown> = {}) => ({ on: false, offered: marksOffered, update: false, removing: false, ...more });
const marksOn = (more: Record<string, unknown> = {}) => ({ on: true, file: marksFile, offered: marksOffered, update: false, removing: false, waiting: 0, ...more });
const off = (more: Record<string, unknown> = {}) => ({ on: false, offered, update: false, removing: false, landmarks: marksOff(), ...more });
const on = (more: Record<string, unknown> = {}) => ({ on: true, file, offered, update: false, removing: false, waiting: 0, landmarks: marksOff(), ...more });

const routes = (answer: () => unknown): Record<string, Route> => ({ "GET /api/admin/places": () => ({ body: answer() }) });
const main = () => within(screen.getByRole("main"));
const buttons = () => main().queryAllByRole("button").map((button) => button.textContent);

describe("the place names section", () => {
  it("is held to the shape the server answers", () => {
    expect(mismatch(placesState, off({ failed: "the download failed", damaged: "it is of another format", removing: true }))).toBeNull();
    expect(mismatch(placesState, on({ update: true, download: { done: 1, total: 2 }, waiting: 1200 }))).toBeNull();
  });

  it("says while off what turning on downloads, and sends nothing before the press", async () => {
    let now: unknown = off();
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/on": () => {
        now = on();
        return { body: now };
      },
    });
    expect(await screen.findByText("Place names are off")).toBeTruthy();
    expect(screen.getByText("Turning them on downloads a file of 82.2 MB from fotela's releases on GitHub. It takes 124.6 MB on the disk.")).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Overture Maps Foundation" })).toBeNull();
    expect(sent).toEqual([]);
    fireEvent.click(main().getByRole("button", { name: "Turn on" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/places/on", method: "POST", body: {} }]));
    expect(await screen.findByText("Place names are on")).toBeTruthy();
  });

  it("shows how far a download is, and cancels it", async () => {
    let now: unknown = off({ download: { done: 20_000_000, total: 80_000_000 } });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/cancel": () => {
        now = off();
        return { body: now };
      },
    });
    const bar = await screen.findByRole("progressbar", { name: "Downloading: 20 MB of 80 MB" });
    expect(bar.getAttribute("value")).toBe("20000000");
    expect(screen.getByRole("link", { name: "Overture Maps Foundation" })).toBeTruthy();
    expect(buttons()).toEqual(["Cancel"]);
    fireEvent.click(main().getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/places/cancel", method: "POST", body: {} }]));
    expect(await main().findByRole("button", { name: "Turn on" })).toBeTruthy();
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("says how many photos are left, then none, and whose the borders are", async () => {
    openAt(PATH, routes(() => on({ waiting: 1200 })));
    expect(await screen.findByText("1,200 photos are still to be looked up.")).toBeTruthy();
    expect(screen.getByText("Borders of 2026-12-16.0")).toBeTruthy();
    expect(screen.getByText("124.6 MB on the disk")).toBeTruthy();
    const links = [
      ["OpenStreetMap contributors", "https://www.openstreetmap.org/copyright"],
      ["Overture Maps Foundation", "https://overturemaps.org"],
    ] as const;
    for (const [name, href] of links) {
      const link = screen.getByRole("link", { name });
      expect(link.getAttribute("href")).toBe(href);
      expect(link.getAttribute("target")).toBe("_blank");
      expect(link.getAttribute("rel")).toBe("noreferrer");
    }
    expect(screen.getByRole("link", { name: "Overture Maps Foundation" }).parentElement?.textContent).toBe(
      "Borders: © OpenStreetMap contributors, Overture Maps Foundation. Open Database Licence.",
    );
    cleanup();
    openAt(PATH, routes(() => on({ waiting: 1 })));
    expect(await screen.findByText("1 photo is still to be looked up.")).toBeTruthy();
    cleanup();
    openAt(PATH, routes(() => on()));
    expect(await screen.findByText("Every photo with a position has been looked up.")).toBeTruthy();
    cleanup();
    openAt(PATH, routes(() => on({ waiting: undefined })));
    expect(await screen.findByText("Place names are on")).toBeTruthy();
    expect(screen.queryByText(/looked up\./)).toBeNull();
  });

  it("reads again while on until the photos are counted, and then no more once none is left", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: unknown = on({ waiting: undefined });
      const { reads } = openAt(PATH, routes(() => now));
      expect(await screen.findByText("Place names are on")).toBeTruthy();
      expect(screen.queryByText(/looked up\./)).toBeNull();
      now = on({ waiting: 1200 });
      await vi.advanceTimersByTimeAsync(1100);
      expect(await screen.findByText("1,200 photos are still to be looked up.")).toBeTruthy();
      now = on();
      await vi.advanceTimersByTimeAsync(3100);
      expect(await screen.findByText("Every photo with a position has been looked up.")).toBeTruthy();
      const read = reads["/api/admin/places"];
      await vi.advanceTimersByTimeAsync(10_000);
      expect(reads["/api/admin/places"]).toBe(read);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads the state again when turning off fails, and says that it failed", async () => {
    let now: unknown = on();
    openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/off": () => {
        now = off();
        return { status: 500, body: { error: "the border file could not be deleted; the server's log says why" } };
      },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Turn off" }));
    expect(await screen.findByText("Place names are off")).toBeTruthy();
    expect(screen.getByRole("alert")).toBeTruthy();
  });

  it("asks before turning off, and says while the names are still being removed", async () => {
    let now: unknown = on();
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/off": () => {
        now = off({ removing: true });
        return { body: now };
      },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    let dialog = await screen.findByRole("dialog", { name: "Turn place names off?" });
    expect(within(dialog).getByText("The file and the names are deleted, which frees 124.6 MB. Your photos and their positions stay as they are.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sent).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Turn off" }));
    dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/places/off", method: "POST", body: {} }]));
    expect(await screen.findByText("The names are still being removed.")).toBeTruthy();
    expect(screen.getByText("Place names are off")).toBeTruthy();
  });

  it("offers newer borders with their size, and fetches them only when pressed", async () => {
    let now: unknown = on({ update: true });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/on": () => {
        now = on({ update: true, download: { done: 0, total: 82_247_010 } });
        return { body: now };
      },
    });
    expect(await screen.findByText("Newer borders are available (82.2 MB).")).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(main().getByRole("button", { name: "Update" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/places/on", method: "POST", body: {} }]));
    expect(await screen.findByRole("progressbar")).toBeTruthy();
    expect(main().queryByRole("button", { name: "Update" })).toBeNull();
  });

  it("says why a download failed and why a file is damaged, and offers another try", async () => {
    const reason = "the download failed: the server answered 404";
    const { sent } = openAt(PATH, { ...routes(() => off({ failed: reason })), "POST /api/admin/places/on": { body: off({ failed: reason }) } });
    expect(await screen.findByText(reason)).toBeTruthy();
    expect(buttons()).toEqual(["Try again"]);
    fireEvent.click(main().getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/places/on", method: "POST", body: {} }]));
    cleanup();
    openAt(PATH, routes(() => on({ update: true, failed: reason })));
    expect(await screen.findByText(reason)).toBeTruthy();
    expect(buttons()).toEqual(["Turn off", "Try again", "Turn on"]);
    cleanup();
    openAt(PATH, routes(() => off({ damaged: "it is of another format" })));
    expect(await screen.findByText("it is of another format")).toBeTruthy();
    expect(screen.getByText("Place names are off")).toBeTruthy();
    expect(screen.getByText("The file of borders is damaged:", { exact: false })).toBeTruthy();
    expect(buttons()).toEqual(["Download again"]);
  });

  it("says what landmarks download, and turns them on only when pressed", async () => {
    let now: unknown = on();
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/landmarks/on": () => {
        now = on({ landmarks: marksOff({ download: { done: 96_000_000, total: 275_000_000 } }) });
        return { body: now };
      },
      "POST /api/admin/places/landmarks/cancel": () => {
        now = on();
        return { body: now };
      },
    });
    const group = within(await screen.findByRole("region", { name: "Landmarks" }));
    expect(group.getByText("Downloads 275 MB from fotela's releases on GitHub, and takes 530 MB on the disk.")).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(group.getByRole("button", { name: "Turn on" }));
    expect(await group.findByRole("progressbar", { name: "Downloading: 96 MB of 275 MB" })).toBeTruthy();
    expect(screen.getByText("Place names are on")).toBeTruthy();
    fireEvent.click(group.getByRole("button", { name: "Cancel" }));
    expect(await group.findByRole("button", { name: "Turn on" })).toBeTruthy();
    expect(sent.map((one) => one.url)).toEqual(["/api/admin/places/landmarks/on", "/api/admin/places/landmarks/cancel"]);
  });

  it("shows the landmark file, how many photos are left, and whose the data is", async () => {
    openAt(PATH, routes(() => on({ landmarks: marksOn({ waiting: 1204 }) })));
    const group = within(await screen.findByRole("region", { name: "Landmarks" }));
    expect(group.getByText("Landmarks of 2026-12-16.0")).toBeTruthy();
    expect(group.getByText("530 MB on the disk · 1,204 photos are still to be looked up")).toBeTruthy();
    const notices = screen.getByRole("link", { name: "Notices and licences" });
    expect(notices.getAttribute("href")).toBe("https://github.com/fotela-app/fotela/releases/tag/landmarks-2026-12-16.1");
    expect(notices.parentElement?.textContent).toBe(
      "Borders and landmarks: © OpenStreetMap contributors, Overture Maps Foundation. Open Database Licence. Sights: Overture Maps Foundation, Foursquare and others. Notices and licences",
    );
  });

  it("asks before turning landmarks off, and leaves the towns", async () => {
    let now: unknown = on({ landmarks: marksOn() });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/places/landmarks/off": () => {
        now = on({ landmarks: marksOff({ removing: true }) });
        return { body: now };
      },
    });
    const group = within(await screen.findByRole("region", { name: "Landmarks" }));
    fireEvent.click(group.getByRole("button", { name: "Turn off" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Turn landmarks off?" }));
    expect(dialog.getByText("The file and the names of landmarks are deleted, which frees 530 MB. The towns stay as they are.")).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(dialog.getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/places/landmarks/off", method: "POST", body: {} }]));
    expect(await group.findByText("The names are still being removed.")).toBeTruthy();
    expect(screen.getByText("Place names are on")).toBeTruthy();
  });

  it("says that turning place names off takes the landmarks too", async () => {
    openAt(PATH, routes(() => on({ landmarks: marksOn() })));
    fireEvent.click((await screen.findAllByRole("button", { name: "Turn off" }))[0] as HTMLElement);
    const dialog = within(await screen.findByRole("dialog", { name: "Turn place names off?" }));
    expect(dialog.getByText(/The files and the names, landmarks too, are deleted, which frees 654\.6 MB\./)).toBeTruthy();
  });

  it("says what is wrong with landmarks beside them, and not of place names", async () => {
    openAt(PATH, routes(() => on({ landmarks: marksOff({ damaged: "it is of another format" }) })));
    const group = within(await screen.findByRole("region", { name: "Landmarks" }));
    expect(group.getByText("The file of landmarks is damaged:", { exact: false }).textContent).toContain("it is of another format");
    expect(group.getByRole("button", { name: "Download again" })).toBeTruthy();
    cleanup();
    openAt(PATH, routes(() => on({ landmarks: marksOn({ update: true, failed: "the download failed" }) })));
    expect(await screen.findByText("Newer landmarks are available (275 MB).")).toBeTruthy();
    expect(screen.getByText("the download failed")).toBeTruthy();
    expect(buttons()).toEqual(["Turn off", "Turn off", "Try again"]);
  });

  it("says nothing of landmarks while place names are off", async () => {
    openAt(PATH, routes(() => off()));
    expect(await screen.findByText("Place names are off")).toBeTruthy();
    expect(screen.queryByText("Landmarks")).toBeNull();
  });

  it("reads again while landmarks are looked up, and then no more", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      let now: unknown = on({ landmarks: marksOn({ waiting: undefined }) });
      const { reads } = openAt(PATH, routes(() => now));
      expect(await screen.findByText("530 MB on the disk")).toBeTruthy();
      now = on({ landmarks: marksOn({ waiting: 1 }) });
      await vi.advanceTimersByTimeAsync(1100);
      expect(await screen.findByText("530 MB on the disk · 1 photo is still to be looked up")).toBeTruthy();
      now = on({ landmarks: marksOn() });
      await vi.advanceTimersByTimeAsync(3100);
      expect(await screen.findByText("530 MB on the disk")).toBeTruthy();
      const read = reads["/api/admin/places"];
      await vi.advanceTimersByTimeAsync(10_000);
      expect(reads["/api/admin/places"]).toBe(read);
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    ["with landmarks", on({ landmarks: marksOn({ update: true, failed: "the download failed" }) })],
    ["with landmarks to download", on()],
    ["off", off()],
    ["downloading", off({ download: { done: 1, total: 2 } })],
    ["on with newer borders", on({ update: true, failed: "the download failed" })],
    ["damaged", off({ damaged: "it is of another format" })],
  ])("has no button and says who set it where it is fixed: %s", async (_, state) => {
    openAt(PATH, { ...routes(() => state), "GET /api/admin/server": { body: serverState({ fixed: ["places"] }) } });
    expect(await screen.findByText("Set by whoever runs this server.")).toBeTruthy();
    expect(screen.getByRole("heading", { name: /^Place names are/ })).toBeTruthy();
    expect(buttons()).toEqual([]);
  });

  it("is not shown to a member", async () => {
    const { reads } = openAt(PATH, routes(() => off()), { account: member });
    await screen.findByText("There is nothing at this address.");
    expect(reads["/api/admin/places"]).toBeUndefined();
  });
});
