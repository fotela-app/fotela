import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SimilarGroup, SimilarPhoto } from "../api/shapes";
import { resetRun } from "../similar/run";
import { lib, member, openAt, type Route } from "./console/world.test-helper";

// The other parts of the page, each reduced to what it is given and what it calls.
vi.mock("../similar/ManyBar", () => ({
  ManyBar: ({ ticked, filter, onUntick }: { ticked: readonly SimilarGroup[]; filter: React.ReactNode; onUntick: () => void }) => (
    <div>
      <p>many: {ticked.map((group) => group.id).join(" ")}</p>
      <button type="button" onClick={onUntick}>
        stand-in untick
      </button>
      {filter}
    </div>
  ),
}));
vi.mock("../similar/RunResult", async () => {
  const { useManyRun } = await import("../similar/run");
  return {
    RunResult: ({ onShow }: { onShow: (assets: string[]) => void }) => {
      const { run, undo } = useManyRun();
      if (run?.phase !== "finished") return null;
      return (
        <div>
          <button type="button" onClick={() => void undo()}>
            stand-in undo
          </button>
          <button type="button" onClick={() => onShow(run.changed.flat())}>
            stand-in show
          </button>
        </div>
      );
    },
  };
});
vi.mock("../similar/Compare", () => ({ Compare: ({ at }: { at: string }) => <p>comparing {at}</p> }));
vi.mock("../similar/Questions", () => ({ Questions: ({ where }: { where: string }) => <p>questions on the {where}</p> }));

let watches: { callback: IntersectionObserverCallback; live: boolean }[] = [];

beforeEach(() => {
  watches = [];
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      private watch: (typeof watches)[number];
      constructor(callback: IntersectionObserverCallback) {
        this.watch = { callback, live: true };
        watches.push(this.watch);
      }
      observe() {}
      disconnect() {
        this.watch.live = false;
      }
      unobserve() {}
    },
  );
});

afterEach(() => {
  cleanup();
  resetRun();
  vi.unstubAllGlobals();
});

const photo = (id: string, matches: string[] = [], more: Partial<SimilarPhoto> = {}): SimilarPhoto => ({
  asset_id: id,
  v: "v1",
  bytes: 2_000_000,
  mime: "image/jpeg",
  width: 4000,
  height: 3000,
  name: `${id}.jpg`,
  position: false,
  video: false,
  named_faces: 0,
  matches: matches.map((asset_id) => ({ asset_id, how: "fingerprint" })),
  ...more,
});

const group = (photos: SimilarPhoto[], more: Partial<SimilarGroup> = {}): SimilarGroup => {
  const first = photos[0]!.asset_id;
  return { id: first, kind: "copies", photos, choices: { recommended: first, largest: first, smallest: photos.at(-1)!.asset_id, best: first }, reason: "most_detail", less_certain: [], decided: 7, ...more };
};

/** Two copies, `<name>1` and `<name>2`, the first recommended. */
const pair = (name: string, more: Partial<SimilarGroup> = {}) => group([photo(`${name}1`, [`${name}2`]), photo(`${name}2`)], more);

const NUMBERS = { lined_up: 0, same_second: 0, kept_before: 0, raw_pair: 0, not_measured: 0 };
const page = (groups: SimilarGroup[], more: Record<string, unknown> = {}) => ({ body: { groups, total: groups.length, less_certain: NUMBERS, external: false, ...more } });
const state = (more: Record<string, unknown> = {}) => ({ body: { state: "done", kept: 0, found: { copies: 1, shots: 0, raw_pairs: 0, bytes: 662_000_000 }, ...more } });

const STATE = "GET /api/v1/libraries/family/similar/state";
const COPIES = "GET /api/v1/libraries/family/similar?kind=copies&limit=50";
const ALL_AT_ONCE = "GET /api/v1/libraries/family/similar?kind=copies&limit=200";
const SHOTS = "GET /api/v1/libraries/family/similar?kind=shots&limit=50";
const KEEP = "POST /api/v1/libraries/family/similar/keep";

type Kept = { groups: { op_id: string; keep: string[]; trash: string[]; merge: boolean; decided: number }[] };
const answer = (kept: boolean) => (body: unknown) => ({ body: { groups: (body as Kept).groups.map((one) => ({ op_id: one.op_id, kept })) } });

async function start(groups: SimilarGroup[], routes: Record<string, Route> = {}, opts: Parameters<typeof openAt>[2] = {}, path = "/duplicates/family") {
  const world = openAt(path, { [STATE]: state(), [COPIES]: page(groups), [KEEP]: answer(true), ...routes }, opts);
  if (groups.length > 0) await screen.findByRole("button", { name: `Look at ${groups[0]!.photos[0]!.name} large` });
  return world;
}

const sections = () => screen.getAllByRole("region", { name: /\d+ photos/ });
const first = () => within(sections()[0]!);
const press = (scope: ReturnType<typeof within>, name: string | RegExp) => fireEvent.click(scope.getByRole("button", { name }));
const keeps = (sent: { url: string; body: unknown }[]) => sent.filter((one) => one.url.endsWith("/similar/keep")).map((one) => (one.body as Kept).groups);

describe("the page of duplicates", () => {
  it.each(["/duplicates/family", "/duplicates/family?list=shots", "/duplicates/family/kept"])("a reader has no page of duplicates: %s", async (path) => {
    const { reads } = openAt(path, { "GET /api/v1/libraries": { body: { libraries: [{ ...lib("family"), level: "reader" }] } } }, { account: member });
    expect(await screen.findByRole("heading", { name: "There is nothing at this address." })).toBeTruthy();
    expect(Object.keys(reads).filter((url) => url.includes("/similar"))).toEqual([]);
  });

  it.each([
    ["?list=shots&only=lined_up", { list: "shots" }],
    ["?list=other&only=raw_pair", { only: "raw_pair" }],
    ["?only=bogus", {}],
  ])("keeps of the address only what it can show: %s", async (query, kept) => {
    const { router } = openAt(`/duplicates/family${query}`, {});
    await vi.waitFor(() => expect(router.state.status).toBe("idle"));
    const search = router.state.matches.at(-1)?.search;
    expect(JSON.parse(JSON.stringify(search))).toEqual(kept);
  });

  it("what is sent is what was shown", async () => {
    const { sent } = await start([pair("a")]);
    expect(first().getByRole("button", { name: "a1.jpg: Keep. Change" })).toBeTruthy();
    expect(first().getByRole("button", { name: "a2.jpg: To the trash. Change" })).toBeTruthy();
    expect(first().getByText("Frees 2 MB")).toBeTruthy();
    expect(screen.getByText("1 group · 662 MB can be freed")).toBeTruthy();
    press(first(), "Move 1 to the trash");
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    expect(keeps(sent)[0]).toMatchObject([{ keep: ["a1"], trash: ["a2"], merge: true, decided: 7 }]);
  });

  it("a group changed by hand sends the changed choice", async () => {
    const { sent } = await start([pair("a")]);
    expect(first().getByRole<HTMLInputElement>("radio", { name: "Recommended" }).checked).toBe(true);
    fireEvent.click(first().getByRole("radio", { name: "Smallest" }));
    expect(first().getByRole("button", { name: "a2.jpg: Keep. Change" })).toBeTruthy();
    // From the trash to kept, then from kept to left as it is.
    press(first(), "a1.jpg: To the trash. Change");
    press(first(), "a1.jpg: Keep. Change");
    expect(first().getByRole("button", { name: "a1.jpg: Stays as it is. Change" })).toBeTruthy();
    press(first(), "a1.jpg: Stays as it is. Change");
    // Both kept, then the recommended one left as it is and sent away.
    press(first(), "a1.jpg: To the trash. Change");
    press(first(), "a1.jpg: Keep. Change");
    press(first(), "a1.jpg: Stays as it is. Change");
    expect(first().queryAllByRole<HTMLInputElement>("radio").filter((radio) => radio.checked)).toEqual([]);
    press(first(), "Move 1 to the trash");
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    // Not what was recommended.
    expect(keeps(sent)[0]).toMatchObject([{ keep: ["a2"], trash: ["a1"] }]);
  });

  it("a photo left as it is is in neither list", async () => {
    const three = group([photo("a1", ["a2", "a3"]), photo("a2"), photo("a3")]);
    const { sent } = await start([three]);
    press(first(), "a3.jpg: To the trash. Change");
    press(first(), "a3.jpg: Keep. Change");
    press(first(), "Move 1 to the trash");
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    expect(keeps(sent)[0]).toMatchObject([{ keep: ["a1"], trash: ["a2"] }]);
    expect(JSON.stringify(keeps(sent)[0])).not.toContain("a3");
  });

  it("the last kept photo cannot be sent away", async () => {
    await start([pair("a")]);
    press(first(), "a1.jpg: Keep. Change");
    expect(first().getByText("One photo has to be kept.")).toBeTruthy();
    expect(first().getByRole("button", { name: "a1.jpg: Keep. Change" })).toBeTruthy();
  });

  it("a photo that matches only through another is marked and not sent", async () => {
    const chain = group([photo("a1", ["a2"]), photo("a2", ["a3"]), photo("a3")]);
    const { sent } = await start([chain]);
    expect(first().getByRole("button", { name: "a3.jpg: Stays as it is. Change" })).toBeTruthy();
    expect(first().getByText("Matches only through another photo")).toBeTruthy();
    press(first(), "Move 1 to the trash");
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    expect(keeps(sent)[0]).toMatchObject([{ keep: ["a1"], trash: ["a2"] }]);
    expect(JSON.stringify(keeps(sent)[0])).not.toContain("a3");
  });

  it("merging can be turned off, and is off where two are kept", async () => {
    const three = group([photo("b1", ["b2", "b3"]), photo("b2"), photo("b3")]);
    const { sent } = await start([pair("a"), three]);
    const merge = (at: number) => within(sections()[at]!).getByRole<HTMLInputElement>("checkbox", { name: "Merge" });
    expect(merge(0).checked).toBe(true);
    press(within(sections()[1]!), "b2.jpg: To the trash. Change");
    expect([merge(1).checked, merge(1).disabled]).toEqual([false, true]);
    // One setting for the whole page.
    fireEvent.click(merge(0));
    expect(merge(0).checked).toBe(false);
    press(first(), "Move 1 to the trash");
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    expect(keeps(sent)[0]).toMatchObject([{ merge: false }]);
  });

  it("keeping all photos sends nothing to the trash", async () => {
    const { sent } = await start([pair("a")]);
    press(first(), "Keep all photos");
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    expect(keeps(sent)[0]).toMatchObject([{ keep: ["a1", "a2"], trash: [], merge: false }]);
  });

  it("a settled group is gone at once and comes back after undo", async () => {
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    const { sent, world } = await start([pair("a"), pair("b")], {
      "POST /api/v1/libraries/family/batch": { body: { op_id: "o", duplicate: false, left_out: [] } },
      [KEEP]: async (body) => {
        await held;
        return answer(true)(body);
      },
    });
    press(first(), "Move 1 to the trash");
    expect(screen.queryByRole("button", { name: "Look at a1.jpg large" })).toBeNull();
    expect(first().getByRole<HTMLButtonElement>("button", { name: "Move 1 to the trash" }).disabled).toBe(true);
    expect(first().getByRole<HTMLButtonElement>("button", { name: "Keep all photos" }).disabled).toBe(true);
    world.routes[COPIES] = page([pair("b")]);
    await act(async () => release());
    const undo = await screen.findByRole("button", { name: "stand-in undo" });
    world.routes[COPIES] = page([pair("a"), pair("b")]);
    fireEvent.click(undo);
    expect(await screen.findByRole("button", { name: "Look at a1.jpg large" })).toBeTruthy();
    expect(sent.find((one) => one.url.endsWith("/batch"))?.body).toMatchObject({ op: "asset.restore", args: { assets: ["a2"] } });
  });

  it("a refused group is shown again as it is now", async () => {
    const now = group([photo("a1", ["a2"], { camera: "Newer camera" }), photo("a2")], { decided: 8 });
    const { world, reads } = await start([pair("a")], {
      [KEEP]: (body) => {
        world.routes[COPIES] = page([now]);
        world.routes[ALL_AT_ONCE] = page([now, pair("c")]);
        return answer(false)(body);
      },
    });
    press(first(), "Move 1 to the trash");
    expect(await screen.findByText("Newer camera")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "stand-in show" }));
    expect(await screen.findByText("These groups had changed. They are shown as they are now.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Look at c1.jpg large" })).toBeNull();
    expect(reads["/api/v1/libraries/family/similar?kind=copies&limit=200"]).toBe(1);
    fireEvent.click(screen.getByRole("button", { name: "Show all groups" }));
    expect(screen.queryByText("These groups had changed. They are shown as they are now.")).toBeNull();
  });

  it("showing changed groups that are gone says that nothing is left", async () => {
    await start([pair("a")], { [KEEP]: answer(false), [ALL_AT_ONCE]: page([]) });
    press(first(), "Move 1 to the trash");
    fireEvent.click(await screen.findByRole("button", { name: "stand-in show" }));
    expect(await screen.findByText("Nothing is left to decide about them.")).toBeTruthy();
  });

  it("the notes say that a video goes and that named faces are not carried over", async () => {
    await start([group([photo("a1", ["a2"]), photo("a2", [], { video: true, named_faces: 2, kept_with: ["x"] })])]);
    expect(first().getByText("Its video goes to the trash with it")).toBeTruthy();
    expect(first().getByText("2 named faces are not carried over")).toBeTruthy();
    expect(first().getByText("Kept together before")).toBeTruthy();
    expect(first().getByText("New since then")).toBeTruthy();
    expect(first().getByText("LIVE")).toBeTruthy();
  });

  it("a RAW with its picture is named once, and a smaller kept photo says what is lost", async () => {
    const raw = photo("r1", ["j1"], { mime: "image/x-adobe-dng", width: 6000, height: 4000 });
    const small = photo("j1", [], { width: 1000, height: 900 });
    await start([group([raw, small], { label: "raw_and_jpeg", less_certain: ["raw_pair"], reason: "raw" })]);
    expect(first().getAllByText("RAW and JPEG")).toHaveLength(1);
    expect(first().getByText("Recommended: the RAW")).toBeTruthy();
    expect(first().getByText("The other file is the camera’s own version and may look different.")).toBeTruthy();
    expect(first().getByText("24 MP · 2 MB")).toBeTruthy();
    expect(first().getByText("6000 × 4000")).toBeTruthy();
    expect(first().getByText("0.9 MP · 2 MB")).toBeTruthy();
    fireEvent.click(first().getByRole("radio", { name: "Smallest" }));
    expect(first().getByText("The kept photo has 0.9 MP; 24 MP are lost.")).toBeTruthy();
    press(first(), "Look at r1.jpg large");
    expect(first().getByText("comparing r1")).toBeTruthy();
  });

  it("an external library says that its files stay and frees nothing", async () => {
    await start([pair("a")], { [COPIES]: page([pair("a")], { external: true }) });
    expect(first().getByText("These files stay in their folder. fotela only stops showing them, so no space is freed.")).toBeTruthy();
    expect(first().queryByText(/^Frees/)).toBeNull();
    expect(screen.queryByText(/can be freed/)).toBeNull();
  });

  it("similar shots say sharpest and not best", async () => {
    const shots = group([photo("s1", [], { captured: "2022-05-06T07:08:09" }), photo("s2", [], { captured: "2022-05-06T07:08:21" })], { kind: "shots", reason: "sharpest" });
    await start([], { [SHOTS]: page([shots]) }, {}, "/duplicates/family?list=shots");
    await screen.findByRole("button", { name: "Look at s1.jpg large" });
    expect(screen.getByRole("heading", { level: 1, name: "Similar shots" })).toBeTruthy();
    expect(first().getByRole<HTMLInputElement>("radio", { name: "Sharpest" }).checked).toBe(true);
    expect(first().queryByRole("radio", { name: "Best quality" })).toBeNull();
    expect(first().queryByText("Best quality")).toBeNull();
    expect(first().queryByText(/^Recommended/)).toBeNull();
    expect(first().getByText("Taken within 12 seconds")).toBeTruthy();
    expect(screen.getByText(/These are not copies/)).toBeTruthy();
  });

  it("no shot is called the sharpest where sharpness was not measured", async () => {
    const shots = group([photo("s1"), photo("s2")], { kind: "shots", reason: "imported_first", less_certain: ["not_measured"] });
    await start([], { [SHOTS]: page([shots]) }, {}, "/duplicates/family?list=shots");
    await screen.findByRole("button", { name: "Look at s1.jpg large" });
    expect(first().getByText("Sharpness not measured")).toBeTruthy();
    expect(first().queryByText("Sharpest")).toBeNull();
    expect(first().queryByRole("radio", { name: "Sharpest" })).toBeNull();
    expect(first().getByRole<HTMLInputElement>("radio", { name: "Largest" }).checked).toBe(true);
  });

  it("narrowing the list asks the server for that kind", async () => {
    const numbers = { ...NUMBERS, raw_pair: 3, lined_up: 2 };
    const narrowed = "/api/v1/libraries/family/similar?kind=copies&limit=50&only=raw_pair";
    const { reads, router } = await start([pair("a")], {
      [COPIES]: page([pair("a")], { less_certain: numbers }),
      [`GET ${narrowed}`]: page([pair("b")], { less_certain: { ...NUMBERS, raw_pair: 3 } }),
    });
    fireEvent.click(first().getByRole("checkbox", { name: "Tick this group of 2 photos" }));
    expect(screen.getByText("many: a1")).toBeTruthy();
    press(within(document.body), "Show: All groups");
    expect(screen.queryByRole("menuitemcheckbox", { name: /Same second/ })).toBeNull();
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "RAW and JPEG · 3" }));
    expect(await screen.findByRole("button", { name: "Look at b1.jpg large" })).toBeTruthy();
    expect(reads[narrowed]).toBe(1);
    expect(router.state.location.search).toEqual({ only: "raw_pair" });
    expect(screen.getByText("many:")).toBeTruthy();
    // The numbers of the whole list are still offered.
    press(within(document.body), "Show: RAW and JPEG");
    expect(screen.getByRole("menuitemcheckbox", { name: "Cropped or turned · 2" })).toBeTruthy();
  });

  it("the next page is read at the end of the list", async () => {
    const next = "/api/v1/libraries/family/similar?kind=copies&limit=50&after=n1";
    const { reads } = await start([pair("a")], { [COPIES]: page([pair("a")], { next: "n1", total: 2 }), [`GET ${next}`]: page([pair("b")]) });
    await waitFor(() => expect(watches.some((watch) => watch.live)).toBe(true));
    act(() => {
      for (const watch of watches.filter((one) => one.live)) {
        watch.callback([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver);
      }
    });
    expect(await screen.findByRole("button", { name: "Look at b1.jpg large" })).toBeTruthy();
    expect(reads[next]).toBe(1);
  });

  it("the first groups found while it looks come into an empty list", async () => {
    const going = { state: "looking", step: "comparing", fingerprints: { done: 9, total: 9 }, compared: { done: 1, total: 9 } };
    const none = { copies: 0, shots: 0, raw_pairs: 0, bytes: 0 };
    const { client, world } = await start([], { [STATE]: state({ ...going, found: none }) });
    await screen.findByRole("heading", { name: "No duplicates to decide about" });
    world.routes[COPIES] = page([pair("a")]);
    world.routes[STATE] = state({ ...going, found: { ...none, copies: 1 } });
    await act(() => client.invalidateQueries({ queryKey: ["similar", "family", "state"] }));
    expect(await screen.findByRole("button", { name: "Look at a1.jpg large" })).toBeTruthy();
  });

  it("groups found while the list is open come after those already there, and what was chosen stays", async () => {
    const going = { state: "looking", step: "comparing" };
    const found = (copies: number) => ({ copies, shots: 0, raw_pairs: 0, bytes: 0 });
    const { client, world } = await start([pair("a")], { [STATE]: state({ ...going, found: found(1) }) });
    fireEvent.click(screen.getByRole("checkbox", { name: /Tick/ }));
    world.routes[COPIES] = page([pair("c"), pair("b"), pair("a")]);
    world.routes[STATE] = state({ ...going, found: found(3) });
    await act(() => client.invalidateQueries({ queryKey: ["similar", "family", "state"] }));
    await screen.findByRole("button", { name: "Look at b1.jpg large" });
    expect(screen.getAllByRole("button", { name: /^Look at .1\.jpg large$/ }).map((button) => button.getAttribute("aria-label"))).toEqual(["a1", "c1", "b1"].map((one) => `Look at ${one}.jpg large`));
    expect(screen.getAllByRole<HTMLInputElement>("checkbox", { name: /Tick/ }).map((box) => box.checked)).toEqual([true, false, false]);
    expect(screen.getByText(/^3 groups/)).toBeTruthy();
  });

  it("a list that rightly holds fewer than were found is read once for it, not for ever", async () => {
    const { client, reads } = await start([pair("a")], { [STATE]: state({ found: { copies: 2, shots: 0, raw_pairs: 0, bytes: 0 } }) });
    const copies = COPIES.replace("GET ", "");
    await waitFor(() => expect(reads[copies]).toBe(2));
    await act(() => client.invalidateQueries({ queryKey: ["similar", "family", "state"] }));
    await new Promise((done) => setTimeout(done, 50));
    expect(reads[copies]).toBe(2);
  });

  it("the menu leads to the kept groups, and an administrator to the settings", async () => {
    await start([pair("a")], { [STATE]: state({ state: "paused" }) });
    press(within(document.body), "More actions");
    expect(screen.getByRole("menuitem", { name: "Kept groups" }).getAttribute("href")).toBe("/duplicates/family/kept");
    expect(screen.getByRole("menuitem", { name: "Duplicates settings" }).getAttribute("href")).toBe("/admin/duplicates");
    expect(screen.getByRole("link", { name: "Settings" }).getAttribute("href")).toBe("/admin/duplicates");
  });

  it.each([
    ["done", "New photos are compared as they come in."],
    ["paused", "None found so far."],
  ])("with no group it says so, and shows the kept ones: %s", async (now, hint) => {
    await start([], { [STATE]: state({ state: now, kept: 12 }), [COPIES]: page([]) });
    expect(await screen.findByRole("heading", { name: "No duplicates to decide about" })).toBeTruthy();
    expect(screen.getByText(hint)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Show 12 kept groups" }).getAttribute("href")).toBe("/duplicates/family/kept");
    expect(screen.getByText("Nothing to decide")).toBeTruthy();
  });

  it("an administrator is asked while it is off, and anybody else is told who can turn it on", async () => {
    const off = { [STATE]: state({ state: "off" }) };
    const { reads } = openAt("/duplicates/family", off);
    expect(await screen.findByText("questions on the page")).toBeTruthy();
    expect(Object.keys(reads).filter((url) => url.includes("/similar?"))).toEqual([]);
    cleanup();
    openAt("/duplicates/family", off, { account: member });
    expect(await screen.findByRole("heading", { name: "Duplicates are not looked for" })).toBeTruthy();
    expect(screen.getByText("An administrator can turn this on.")).toBeTruthy();
    expect(screen.queryByText("questions on the page")).toBeNull();
  });

  it("external libraries left out are said to be", async () => {
    openAt("/duplicates/family", { [STATE]: state({ state: "off", external_left_out: true }) });
    expect(await screen.findByText("An administrator can include them.")).toBeTruthy();
    expect(screen.getAllByText("External libraries are left out").length).toBeGreaterThan(0);
    expect(screen.queryByText("questions on the page")).toBeNull();
  });

  it("a group is settled with the keyboard alone, and the focus goes to the next one", async () => {
    const user = userEvent.setup();
    const { sent } = await start([pair("a"), pair("b")]);
    const heading = (at: number) => within(sections()[at]!).getByRole("heading", { level: 2 });
    const move = first().getByRole("button", { name: "Move 1 to the trash" });
    for (let i = 0; i < 40 && document.activeElement !== move; i++) await user.tab();
    expect(document.activeElement).toBe(move);
    const next = heading(1);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(document.activeElement).toBe(next));
    await waitFor(() => expect(keeps(sent)).toHaveLength(1));
    // The list the server answers still holds the first: it stays off the page. After the last one, the page's heading.
    const last = first().getByRole<HTMLButtonElement>("button", { name: "Move 1 to the trash" });
    await waitFor(() => expect(last.disabled).toBe(false));
    last.focus();
    await user.keyboard(" ");
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 })));
  });
});
