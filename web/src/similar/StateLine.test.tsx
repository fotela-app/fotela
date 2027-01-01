import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { SimilarState } from "../api/shapes";
import { StateLine } from "./StateLine";

const progress = { done: 12_400, total: 98_000, passed_over: 0 };
const state = (name: string, more: Partial<SimilarState> = {}): SimilarState => ({ state: name, kept: 0, ...more });
const shown = (of: SimilarState) => render(<StateLine state={of} />);
/** What a person sees, without what is only announced. */
const seen = (container: HTMLElement) => [...container.querySelectorAll("p")].map((p) => [...p.children].map((c) => c.textContent).join(" ") || p.textContent);
const bar = () => screen.queryByRole("progressbar");
const figures = () => [bar()?.getAttribute("value"), bar()?.getAttribute("max")];

describe("the line that says how far the looking is", () => {
  it("says how many photos have been looked at for copies, with the time left and a bar", () => {
    const { container } = shown(state("looking", { step: "fingerprints", progress, seconds_left: 3 * 3600 }));
    expect(seen(container)).toEqual(["Looking for copies: 12,400 of 98,000 About 3 hours left"]);
    expect(figures()).toEqual(["12400", "98000"]);
  });

  it("says that pictures are being compared", () => {
    const { container } = shown(state("looking", { step: "comparing", progress, seconds_left: 90 }));
    expect(seen(container)).toEqual(["Comparing pictures: 12,400 of 98,000 About 2 minutes left"]);
    expect(figures()).toEqual(["12400", "98000"]);
  });

  it("says that the quality of the photos in groups is being compared", () => {
    const { container } = shown(state("looking", { step: "measuring", progress: { done: 3, total: 160, passed_over: 0 } }));
    expect(seen(container)).toEqual(["Comparing quality: 3 of 160"]);
    expect(figures()).toEqual(["3", "160"]);
  });

  it("says that it is looking when the step is one it does not know", () => {
    const { container } = shown(state("looking", { step: "later", progress }));
    expect(seen(container)).toEqual(["Looking for copies: 12,400 of 98,000"]);
  });

  it("says only that it is looking, with no bar, before it knows how far", () => {
    const { container } = shown(state("looking", { seconds_left: 60 }));
    expect(seen(container)).toEqual(["Looking for copies"]);
    expect(bar()).toBeNull();
  });

  it("gives the time left in minutes, then hours, then days", () => {
    for (const [seconds, words] of [
      [1, "About 1 minute left"],
      [7199, "About 120 minutes left"],
      [7200, "About 2 hours left"],
      [48 * 3600, "About 2 days left"],
    ] as const) {
      const { container, unmount } = shown(state("looking", { progress, seconds_left: seconds }));
      expect(seen(container)[0]).toContain(words);
      unmount();
    }
  });

  it("the time left is left out until it can be told", () => {
    const { container } = shown(state("looking", { step: "fingerprints", progress }));
    expect(seen(container)).toEqual(["Looking for copies: 12,400 of 98,000"]);
  });

  it("says when paused how many photos wait, with the bar as far as it is", () => {
    const { container } = shown(state("paused", { progress }));
    expect(seen(container)).toEqual(["Paused: 85,600 photos wait"]);
    expect(figures()).toEqual(["12400", "98000"]);
  });

  it("says only that it is paused before it knows how far", () => {
    const { container } = shown(state("paused"));
    expect(seen(container)).toEqual(["Paused"]);
    expect(bar()).toBeNull();
  });

  it.each([
    [{ reason: "search_indexing", photos: 4200 }, "Waiting: search is still indexing 4,200 photos Plain copies are listed already"],
    [{ reason: "faces" }, "Waiting: fotela is finding faces"],
    [{ reason: "backup" }, "Waiting: a backup is running"],
    [{ reason: "look_only" }, "Waiting: nothing can be changed on this server now"],
    [{ reason: "disk_full" }, "Waiting: there is too little disk space for thumbnails 10 GB have to stay free"],
    [{ reason: "something_new" }, "Waiting"],
  ])("says what it waits for: %o", (waiting, words) => {
    const { container } = shown(state("waiting", { progress, waiting }));
    expect(seen(container)).toEqual([words]);
    expect(figures()).toEqual(["12400", "98000"]);
  });

  it("says that it is up to date, when it last looked and what it could not read", () => {
    const last = new Date(Date.now() - 2 * 3_600_000).toISOString();
    const { container } = shown(state("done", { last_looked: last, progress: { ...progress, passed_over: 3 } }));
    expect(seen(container)).toEqual(["Up to date Last looked 2 hours ago. 3 photos could not be read."]);
    expect(bar()).toBeNull();
  });

  it("says nothing of unread photos when there are none", () => {
    const { container } = shown(state("done", { progress }));
    expect(seen(container)).toEqual(["Up to date"]);
  });

  it("says that external libraries are left out", () => {
    const { container } = shown(state("off", { external_left_out: true, progress }));
    expect(seen(container)).toEqual(["External libraries are left out"]);
    expect(bar()).toBeNull();
  });

  it("says that it is off", () => {
    const { container } = shown(state("off"));
    expect(seen(container)).toEqual(["Off"]);
    expect(bar()).toBeNull();
  });

  it.each([
    ["search_off", "Search is not set up, so cropped copies and similar shots are not looked for."],
    ["search_paused", "Search is paused: cropped copies and similar shots are not looked for among 4,200 photos."],
    ["search_waiting", "Search cannot be reached: cropped copies and similar shots are not looked for among 4,200 photos."],
    ["search_passed_over", "Search could not read 4,200 photos: of them only plain copies are looked for."],
    ["model_unmeasured", "Similar shots are not looked for with the search model in use."],
  ])("says what is not looked for, when done, looking and paused: %s", (reason, words) => {
    const limited = { reason, photos: 4200 };
    const done = shown(state("done", { limited }));
    expect(seen(done.container)).toEqual([`Up to date ${words}`]);
    done.unmount();
    for (const name of ["looking", "paused"]) {
      const { container, unmount } = shown(state(name, { limited, progress }));
      expect(seen(container)).toHaveLength(2);
      expect(seen(container)[1]).toBe(words);
      unmount();
    }
  });

  it("says nothing of a limit it does not know", () => {
    const { container } = shown(state("done", { limited: { reason: "something_new" } }));
    expect(seen(container)).toEqual(["Up to date"]);
  });

  it("the bar is named with both numbers", () => {
    shown(state("looking", { step: "fingerprints", progress }));
    expect(screen.getByRole("progressbar", { name: "Looking for copies: 12,400 of 98,000" })).toBeTruthy();
  });

  it("a screen reader is told of a change of state and not of every number", () => {
    const { rerender } = shown(state("looking", { progress, seconds_left: 3600 }));
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("Looking for copies");
    rerender(<StateLine state={state("looking", { progress: { ...progress, done: 12_500 }, seconds_left: 3500 })} />);
    expect(status.textContent).toBe("Looking for copies");
    rerender(<StateLine state={state("looking", { step: "comparing", progress })} />);
    expect(status.textContent).toBe("Comparing pictures");
    rerender(<StateLine state={state("paused", { progress })} />);
    expect(status.textContent).toBe("Paused");
    rerender(<StateLine state={state("waiting", { waiting: { reason: "search_indexing", photos: 5 } })} />);
    expect(status.textContent).toBe("Waiting: search is still indexing photos");
    rerender(<StateLine state={state("done")} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(status.textContent).toBe("Up to date");
  });

  it("puts the action it is given beside the words", () => {
    render(<StateLine state={state("done")} action={<button type="button">Settings</button>} />);
    expect(screen.getByRole("button", { name: "Settings" })).toBeTruthy();
  });
});
