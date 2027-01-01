import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient, type SimilarKind } from "../api/queries";
import type { SimilarGroup, SimilarPage, SimilarPhoto } from "../api/shapes";
import { ManyBar } from "./ManyBar";
import { resetRun } from "./run";
import { RunResult } from "./RunResult";

type Keep = { op_id: string; keep: string[]; trash: string[]; merge: boolean };
let list: SimilarGroup[] = [];
let sent: { path: string; body: unknown }[] = [];
let keeps: Keep[][] = [];
let refused = new Set<string>();
let failWith: string | undefined;
let hold: Promise<void> | undefined;
let shown: string[] = [];

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  list = [];
  sent = [];
  keeps = [];
  refused = new Set();
  failWith = undefined;
  hold = undefined;
  shown = [];
  resetRun();
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      if (init?.method !== "POST") {
        const after = Number(new URL(path, "http://x").searchParams.get("after") ?? 0);
        // Two a page, so that what is loaded on the page and what there is differ.
        const size = list.length > 10 ? 200 : 2;
        return json({ ...pageOf(list), groups: list.slice(after, after + size), ...(after + size < list.length ? { next: String(after + size) } : {}) });
      }
      const body = JSON.parse(String(init.body)) as { groups: Keep[]; ids: string[]; op_id: string };
      sent.push({ path, body });
      if (path.endsWith("/similar/keep")) {
        keeps.push(body.groups);
        await hold;
        if (failWith !== undefined) return json({ error: failWith }, 403);
        return json({
          groups: body.groups.map((g) =>
            refused.has(g.keep[0]!) ? { op_id: g.op_id, kept: false, why: "changed" } : { op_id: g.op_id, kept: true, ...(g.trash.length === 0 ? { distinct_id: `D-${g.keep[0]}` } : {}) },
          ),
        });
      }
      if (path.endsWith("/similar/kept/clear")) return json({ cleared: body.ids.length });
      return json({ op_id: body.op_id, duplicate: false, left_out: [] });
    }),
  );
});
afterEach(() => {
  cleanup();
  resetRun();
});

const photo = (asset_id: string, matches: string[], more: Partial<SimilarPhoto> = {}): SimilarPhoto => ({
  asset_id, v: "v", bytes: 1_000_000, mime: "image/jpeg", position: false, video: false, named_faces: 0, name: `${asset_id}.jpg`,
  matches: matches.map((id) => ({ asset_id: id, how: "fingerprint" })), ...more,
});
const groupOf = (photos: SimilarPhoto[], more: Partial<SimilarGroup> = {}): SimilarGroup => {
  const first = photos[0]!.asset_id;
  return { id: first, kind: "copies", photos, choices: { recommended: first, largest: first, smallest: first, best: first }, reason: "most_detail", less_certain: [], decided: 0, ...more };
};
/** Two photos alike: `a<n>` is the one every choice keeps. */
const pair = (n: number, more: Partial<SimilarGroup> = {}) => groupOf([photo(`a${n}`, [`b${n}`]), photo(`b${n}`, [])], more);
const raw = (n: number) => groupOf([photo(`a${n}`, [`b${n}`]), photo(`b${n}`, [], { mime: "image/x-adobe-dng", name: `b${n}.dng` })], { less_certain: ["raw_pair"] });

function pageOf(groups: SimilarGroup[], more: Partial<SimilarPage> = {}): SimilarPage {
  const raws = groups.filter((g) => g.less_certain.includes("raw_pair")).length;
  return { groups: groups.slice(0, 2), total: groups.length, less_certain: { lined_up: 0, same_second: 0, kept_before: 0, raw_pair: raws, not_measured: 0 }, external: false, ...more };
}

function Harness({ kind, ticks, page }: { kind: SimilarKind; ticks: SimilarGroup[]; page: SimilarPage }) {
  const [ticked, setTicked] = useState(ticks);
  return (
    <>
      <ManyBar slug="main" kind={kind} only={undefined} page={page} ticked={ticked} filter={<button type="button">All groups</button>} onUntick={() => setTicked([])} />
      <RunResult slug="main" onShow={(assets) => (shown = assets)} />
    </>
  );
}

function open(groups: SimilarGroup[], o: { kind?: SimilarKind; ticked?: SimilarGroup[]; page?: Partial<SimilarPage> } = {}) {
  list = groups;
  render(
    <QueryClientProvider client={createQueryClient()}>
      <Harness kind={o.kind ?? "copies"} ticks={o.ticked ?? []} page={pageOf(groups, o.page)} />
    </QueryClientProvider>,
  );
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const press = (name: string | RegExp) => fireEvent.click(button(name));
const dialog = () => screen.getByRole("dialog");
const said = () => dialog().textContent;

/** Presses a button of the bar and waits until the dialog has its groups. */
async function ask(act: string) {
  press(new RegExp(`^${act}\\. `));
  await waitFor(() => expect(within(dialog()).queryByText("Reading the groups…")).toBeNull());
}
const agree = () => fireEvent.click(within(dialog()).getByRole("button", { name: /^(Move .* to the trash|Keep all photos)$/ }));
const ended = () => screen.findByRole("button", { name: "Dismiss" });
const keptIds = () => keeps.flat().map((g) => g.keep.join("+"));

describe("the buttons for many groups", () => {
  it("each button opens its dialog and sends nothing before it is agreed to", async () => {
    open([pair(1), raw(2)]);
    for (const [act, title] of [
      ["Keep recommended", "Keep the recommended photo in 1 group?"],
      ["Keep largest", "Keep the largest photo in 1 group?"],
      ["Keep smallest", "Keep the smallest photo in 1 group?"],
      ["Keep best quality", "Keep the best photo in 1 group?"],
      ["Keep RAW", "Keep the RAW in 1 group?"],
      ["Keep all photos", "Keep every photo in 1 group?"],
    ]) {
      await ask(act!);
      expect(screen.getByRole("dialog", { name: title })).toBeTruthy();
      fireEvent.click(within(dialog()).getByRole("button", { name: "Cancel" }));
    }
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sent).toEqual([]);
    expect(button("Keep largest. In all 2 groups")).toBeTruthy();
  });

  it("cancelling sends nothing and leaves the ticks", async () => {
    const groups = [pair(1), pair(2)];
    open(groups, { ticked: [groups[1]!] });
    await ask("Keep largest");
    fireEvent(dialog(), new Event("cancel", { cancelable: true }));
    await ask("Keep largest");
    fireEvent.click(within(dialog()).getByRole("button", { name: "Cancel" }));
    expect(sent).toEqual([]);
    expect(button("Keep largest. In 1 ticked group")).toBeTruthy();
    expect(button("Untick")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "All groups" })).toBeNull();
  });

  it("with nothing ticked every group of the list is taken and not only those loaded", async () => {
    open([pair(1), pair(2), pair(3), pair(4), pair(5)]);
    await ask("Keep recommended");
    expect(said()).toContain("5 photos go to the trash, 5 MB.");
    agree();
    await ended();
    expect(keptIds()).toEqual(["a1", "a2", "a3", "a4", "a5"]);
    expect(screen.getByRole("status").textContent).toContain("5 groups settled. 5 photos moved to the trash.");
  });

  it("only the ticked ones are taken when some are", async () => {
    const groups = [pair(1), pair(2, { less_certain: ["lined_up"] }), pair(3)];
    open(groups, { ticked: [groups[1]!, groups[2]!] });
    await ask("Keep recommended");
    expect(said()).not.toContain("Less certain");
    agree();
    await ended();
    expect(keptIds()).toEqual(["a2", "a3"]);
    expect(button("All groups")).toBeTruthy();
  });

  it("less certain groups and RAW pairs are left out until they are ticked", async () => {
    open([pair(1), pair(2, { less_certain: ["same_second"] }), raw(3)]);
    await ask("Keep recommended");
    expect(screen.getByRole("dialog", { name: "Keep the recommended photo in 1 group?" })).toBeTruthy();
    expect(said()).toContain("2 groups left out");
    expect(said()).toContain("They may be two shots of a burst");
    fireEvent.click(screen.getByRole("checkbox", { name: /1 group alike in the same second/ }));
    expect(said()).toContain("1 group left out");
    expect(said()).toContain("2 photos go to the trash");
    fireEvent.click(screen.getByRole("checkbox", { name: /1 pair of a RAW and its JPEG/ }));
    expect(said()).not.toMatch(/\d+ groups? left out/);
    expect(said()).toContain("3 photos go to the trash");
    agree();
    await ended();
    expect(keptIds()).toEqual(["a1", "a2", "a3"]);
  });

  it("Keep RAW takes the pairs and leaves groups without one alone", async () => {
    open([pair(1), raw(2)]);
    await ask("Keep RAW");
    expect(said()).toContain("1 group without a RAW is left alone.");
    expect(said()).not.toContain("Less certain");
    agree();
    await ended();
    expect(keptIds()).toEqual(["b2"]);
  });

  it("the dialog counts named faces and videos that would go", async () => {
    open([groupOf([photo("a1", ["b1", "c1"]), photo("b1", [], { named_faces: 2 }), photo("c1", [], { video: true })])]);
    await ask("Keep recommended");
    expect(said()).toContain("1 of them has a named face. That is not carried over.");
    expect(said()).toContain("1 is a Live Photo whose video the kept photo lacks.");
  });

  it("a photo that matches only through another stays and is counted", async () => {
    open([groupOf([photo("a1", ["b1"]), photo("b1", ["c1"]), photo("c1", [])])]);
    await ask("Keep recommended");
    expect(said()).toContain("1 photo stays: it matches only through another photo.");
    agree();
    await ended();
    expect(keeps[0]![0]).toMatchObject({ keep: ["a1"], trash: ["b1"] });
  });

  it("a group changed in the dialog keeps the photo that was picked", async () => {
    open([pair(1), pair(2)]);
    await ask("Keep recommended");
    expect(said()).not.toContain("Changed by you");
    fireEvent.click(button("Keep b2.jpg"));
    expect(button("Keep b2.jpg").getAttribute("aria-pressed")).toBe("true");
    expect(button("Keep a2.jpg").getAttribute("aria-pressed")).toBe("false");
    expect(said()).toContain("Changed by you");
    agree();
    await ended();
    expect(keptIds()).toEqual(["a1", "b2"]);
  });

  it("merging can be turned off", async () => {
    open([pair(1)]);
    await ask("Keep recommended");
    agree();
    await ended();
    await ask("Keep recommended");
    fireEvent.click(screen.getByRole("switch", { name: "Merge" }));
    agree();
    await waitFor(() => expect(keeps).toHaveLength(2));
    expect(keeps.flat().map((g) => g.merge)).toEqual([true, false]);
    await ended();
    press("Undo");
    expect(await screen.findByText("Everything is back as it was.")).toBeTruthy();
  });

  it("keeping all photos asks without the trash and without merging", async () => {
    open([pair(1)]);
    await ask("Keep all photos");
    expect(said()).toContain("They are not shown as duplicates again.");
    expect(said()).not.toContain("trash");
    expect(screen.queryByRole("switch")).toBeNull();
    expect(said()).not.toContain("See what is kept");
    agree();
    await ended();
    expect(keeps[0]![0]).toMatchObject({ keep: ["a1", "b1"], trash: [], merge: false });
    expect(screen.getByRole("status").textContent).toContain("Every photo kept in 1 group.");
  });

  it("of an external library no space is promised", async () => {
    open([pair(1)], { page: { external: true } });
    await ask("Keep recommended");
    expect(said()).toContain("1 photo goes to the trash.");
    expect(said()).toContain("no space is freed");
    expect(said()).not.toContain("trash, ");
  });

  it("stop leaves the rest and says how many", async () => {
    let release = () => {};
    hold = new Promise<void>((resolve) => (release = resolve));
    open(Array.from({ length: 450 }, (_, i) => pair(i)));
    await ask("Keep recommended");
    agree();
    expect(screen.getByRole("progressbar", { name: "Groups settled" })).toBeTruthy();
    expect(screen.getByText("0 of 450 groups")).toBeTruthy();
    press("Stop");
    await act(async () => release());
    await ended();
    expect(keeps).toHaveLength(1);
    expect(screen.getByRole("status").textContent).toContain("Stopped. 250 groups were not touched.");
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("one undo takes back all of it", async () => {
    open([pair(1), pair(2)]);
    await ask("Keep recommended");
    agree();
    await ended();
    press("Undo");
    await screen.findByText(/The photos are back/);
    const restores = sent.filter((one) => !one.path.endsWith("/similar/keep"));
    expect(JSON.stringify(restores)).toContain('"assets":["b1","b2"]');
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    press("Dismiss");
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("groups that had changed are named and can be shown", async () => {
    refused.add("a2");
    open([pair(1), pair(2)]);
    await ask("Keep recommended");
    agree();
    await ended();
    expect(screen.getByRole("status").textContent).toContain("1 group had changed meanwhile and was left.");
    press("Show them");
    expect(shown).toEqual(["a2", "b2"]);
  });

  it("an error can be tried again", async () => {
    failWith = "not now";
    open([pair(1), pair(2)]);
    await ask("Keep recommended");
    agree();
    await ended();
    expect(screen.getByRole("status").textContent).toContain("It could not go on:");
    expect(screen.getByRole("status").textContent).toContain("not now");
    failWith = undefined;
    press("Try again");
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("2 groups settled."));
    expect(keeps).toHaveLength(2);
    expect(keeps[1]).toEqual(keeps[0]);
  });

  it("similar shots are said to be different photos", async () => {
    open([pair(1, { kind: "shots" })], { kind: "shots" });
    expect(screen.queryByRole("button", { name: /^Keep (recommended|best quality|RAW)\. / })).toBeNull();
    await ask("Keep sharpest");
    expect(screen.getByRole("dialog", { name: "Keep the sharpest photo in 1 group?" })).toBeTruthy();
    expect(said()).toContain("These are different photos, not copies.");
  });

  it("shots whose sharpness was not measured are left out of Keep sharpest until they are ticked", async () => {
    open([pair(1, { kind: "shots" }), pair(2, { kind: "shots", less_certain: ["not_measured"] })], { kind: "shots" });
    await ask("Keep sharpest");
    expect(screen.getByRole("dialog", { name: "Keep the sharpest photo in 1 group?" })).toBeTruthy();
    expect(said()).toContain("1 group left out");
    expect(said()).toContain("The largest photo is kept, or the first one imported");
    fireEvent.click(screen.getByRole("checkbox", { name: /^1 group where sharpness could not be measured/ }));
    expect(screen.getByRole("dialog", { name: "Keep the sharpest photo in 2 groups?" })).toBeTruthy();
  });

  it("on a phone the buttons are one menu", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    open([pair(1)]);
    expect(screen.queryByRole("menuitem")).toBeNull();
    press("In 1 group");
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Keep recommended", "Keep largest", "Keep smallest", "Keep best quality", "Keep all photos"]);
    fireEvent.click(screen.getByRole("menuitem", { name: "Keep largest. In 1 group" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(await screen.findByRole("dialog", { name: "Keep the largest photo in 1 group?" })).toBeTruthy();
    expect(sent).toEqual([]);
  });
});
