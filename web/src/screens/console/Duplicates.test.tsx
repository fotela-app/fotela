import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mismatch, similarSettings, type SimilarState } from "../../api/shapes";
import { member, openAt, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin/duplicates?library=family";

const done: SimilarState = { state: "done", kept: 0 };
const library = (slug: string, state: SimilarState = done, external = false) => ({ slug, name: `Name ${slug}`, external, state });
const settings = (more: Record<string, unknown> = {}) => ({ asked: true, on: true, speed: "low", external: false, has_external: false, libraries: [library("family")], ...more });

const routes = (answer: () => unknown): Record<string, Route> => ({ "GET /api/admin/similar": () => ({ body: answer() }) });
const main = () => within(screen.getByRole("main"));
const sw = (name: string) => main().getByRole("switch", { name }) as HTMLInputElement;
const speed = (name: string) => main().getByRole("radio", { name }) as HTMLInputElement;
const ON = "Look for duplicates in the background";
const EXTERNAL = "Include external libraries";
const post = (body: unknown) => [{ url: "/api/admin/similar", method: "POST", body }];

describe("the duplicates section", () => {
  it("is held to the shape the server answers", () => {
    expect(mismatch(similarSettings, settings())).toBeNull();
  });

  it("turning it on sends only that", async () => {
    let now = settings({ on: false });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/similar": () => {
        now = settings();
        return { body: now };
      },
    });
    expect(await screen.findByText("What was found is kept, and nothing is listed until it is turned on again.")).toBeTruthy();
    expect(main().queryByRole("radiogroup")).toBeNull();
    expect(main().queryByText("Libraries")).toBeNull();
    expect(sent).toEqual([]);
    fireEvent.click(sw(ON));
    await waitFor(() => expect(sent).toEqual(post({ on: true })));
    expect(await main().findByRole("radiogroup", { name: "Speed" })).toBeTruthy();
    expect(main().getByText("Name family")).toBeTruthy();
  });

  it("a speed is sent as chosen and what it means is said", async () => {
    let now = settings();
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/similar": () => {
        now = settings({ speed: "full" });
        return { body: now };
      },
    });
    expect(await screen.findByText("Two threads, with a rest after each photo.")).toBeTruthy();
    expect(speed("Low").checked).toBe(true);
    expect(main().getByText("Cropped copies and similar shots also need search", { exact: false })).toBeTruthy();
    fireEvent.click(speed("Full"));
    await waitFor(() => expect(sent).toEqual(post({ speed: "full" })));
    expect(speed("Full").checked).toBe(true);
    expect(await main().findByText("All of the processor. It no longer waits for finding faces.")).toBeTruthy();
  });

  it("external libraries are offered only where there is one", async () => {
    openAt(PATH, routes(() => settings()));
    await screen.findByRole("switch", { name: ON });
    expect(main().queryByRole("switch", { name: EXTERNAL })).toBeNull();
    cleanup();
    let now = settings({ has_external: true });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/similar": () => {
        now = settings({ has_external: true, external: true });
        return { body: now };
      },
    });
    await screen.findByRole("switch", { name: EXTERNAL });
    fireEvent.click(sw(EXTERNAL));
    await waitFor(() => expect(sent).toEqual(post({ external: true })));
    expect(sw(EXTERNAL).checked).toBe(true);
  });

  it("a refused change goes back and says why", async () => {
    let refuse: () => void = () => {};
    const held = new Promise<void>((resolve) => (refuse = resolve));
    openAt(PATH, {
      ...routes(() => settings()),
      "POST /api/admin/similar": async () => {
        await held;
        return { status: 409, body: { error: "nothing can be changed on this server now" } };
      },
    });
    await screen.findByRole("switch", { name: ON });
    fireEvent.click(speed("Normal"));
    await waitFor(() => expect(speed("Normal").checked).toBe(true));
    expect(screen.queryByRole("alert")).toBeNull();
    refuse();
    expect((await screen.findByRole("alert")).textContent).toContain("nothing can be changed on this server now");
    expect(speed("Low").checked).toBe(true);
  });

  it("each library says how it stands and leads to its groups and its kept ones", async () => {
    const found = { copies: 94, shots: 31, raw_pairs: 0, bytes: 1 };
    openAt(
      PATH,
      routes(() =>
        settings({
          libraries: [
            library("family", { state: "done", kept: 1200, found }),
            library("archive", { state: "off", kept: 0, external_left_out: true, found: { ...found, copies: 0, shots: 0 } }, true),
          ],
        }),
      ),
    );
    const family = within(await screen.findByRole("group", { name: "Name family" }));
    expect(family.getByText("Name family").getAttribute("translate")).toBe("no");
    expect(family.getByRole("status").textContent).toBe("Up to date");
    expect(family.getByRole("link", { name: "94 duplicates" }).getAttribute("href")).toBe("/duplicates/family");
    expect(family.getByRole("link", { name: "31 similar shots" }).getAttribute("href")).toBe("/duplicates/family?list=shots");
    const kept = family.getByRole("link", { name: /^Kept groups/ });
    expect(kept.getAttribute("href")).toBe("/duplicates/family/kept");
    expect(kept.textContent).toBe("Kept groupsGroups where every photo was kept1,200");
    expect(family.queryByText("External library")).toBeNull();
    const archive = within(screen.getByRole("group", { name: "Name archive" }));
    expect(archive.getByText("External library")).toBeTruthy();
    expect(archive.getByRole("status").textContent).toBe("External libraries are left out");
    expect(archive.queryAllByRole("link")).toEqual([]);
  });

  it("it is read again while it looks, and not once it is done", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const looking = (n: number): SimilarState => ({ state: "looking", kept: 0, progress: { done: n, total: 2000, passed_over: 0 } });
      let now = settings({ libraries: [library("family", looking(100))] });
      const { reads } = openAt(PATH, routes(() => now));
      expect(await screen.findByText("Looking for copies: 100 of 2,000")).toBeTruthy();
      now = settings({ libraries: [library("family", looking(900))] });
      await vi.advanceTimersByTimeAsync(5100);
      expect(await screen.findByText("Looking for copies: 900 of 2,000")).toBeTruthy();
      now = settings();
      await vi.advanceTimersByTimeAsync(5100);
      await waitFor(() => expect(screen.queryByRole("progressbar")).toBeNull());
      const read = reads["/api/admin/similar"];
      await vi.advanceTimersByTimeAsync(20_000);
      expect(reads["/api/admin/similar"]).toBe(read);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a member has no such page", async () => {
    const { reads } = openAt(PATH, routes(() => settings()), { account: member });
    await screen.findByText("There is nothing at this address.");
    expect(reads["/api/admin/similar"]).toBeUndefined();
  });
});
