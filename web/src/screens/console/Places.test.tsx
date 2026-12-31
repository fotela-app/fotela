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
const off = (more: Record<string, unknown> = {}) => ({ on: false, offered, update: false, removing: false, ...more });
const on = (more: Record<string, unknown> = {}) => ({ on: true, file, offered, update: false, removing: false, waiting: 0, ...more });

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
    expect(buttons()).toEqual(["Turn off", "Try again"]);
    cleanup();
    openAt(PATH, routes(() => off({ damaged: "it is of another format" })));
    expect(await screen.findByText("it is of another format")).toBeTruthy();
    expect(screen.getByText("Place names are off")).toBeTruthy();
    expect(screen.getByText("The file of borders is damaged:", { exact: false })).toBeTruthy();
    expect(buttons()).toEqual(["Download again"]);
  });

  it.each([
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
