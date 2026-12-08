import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Band } from "./layout";
import {
  addressWriter,
  anchorOf,
  bandTop,
  correction,
  dateAt,
  heldDelta,
  idleTracker,
  monthToShow,
  parsePlace,
  pinnedAt,
  placeAt,
  rowsOf,
  slotsOf,
  tileBox,
  wantedMonths,
  whollyAbove,
  type Place,
  type Slot,
} from "./place";

/** Twelve months of 1000 px each, the newest first. */
const year = (): Slot[] =>
  slotsOf(Array.from({ length: 12 }, (_, index) => ({ month: `2024-${String(12 - index).padStart(2, "0")}`, height: 1000, applied: false })));

/** A band of one row of `ids`, 100 px high with a heading of 40 above it when `heading`. */
const band = (key: string, top: number, ids: string[], heading = false): Band => ({
  key,
  top,
  height: (heading ? 40 : 0) + 100,
  headings: heading ? [{ key, label: key, x: 0, y: 40, width: 300, labelWidth: 0 }] : [],
  cells: ids.map((id, index) => ({ id, x: index * 100, y: heading ? 40 : 0, width: 100, height: 97 })),
});

describe("which months are read", () => {
  it("wants the months that meet two screens above and three below the position", () => {
    // At 5000 with a window of 800: from 3400 to 7400, which is September (3000–4000) to May (7000–8000).
    expect(wantedMonths(year(), 5000, 800)).toEqual(["2024-09", "2024-08", "2024-07", "2024-06", "2024-05"]);
    expect(wantedMonths(year(), 0, 800)).toEqual(["2024-12", "2024-11", "2024-10"]);
  });

  it("wants only the months around the target after a jump far down", () => {
    const slots = slotsOf(Array.from({ length: 240 }, (_, index) => ({ month: `m${index}`, height: 1000, applied: false })));
    const wanted = wantedMonths(slots, 200_000, 800);
    expect(wanted).toEqual(["m198", "m199", "m200", "m201", "m202"]);
    expect(wanted).not.toContain("m0");
  });

  it("adds the heights up in order", () => {
    const slots = slotsOf([
      { month: "b", height: 300, applied: true },
      { month: "a", height: 200, applied: false },
    ]);
    expect(slots).toEqual([
      { month: "b", top: 0, height: 300, applied: true },
      { month: "a", top: 300, height: 200, applied: false },
    ]);
  });
});

describe("the anchor", () => {
  const slots = slotsOf([
    { month: "2024-03", height: 380, applied: true },
    { month: "2024-02", height: 1000, applied: false },
  ]);
  const bands = new Map([["2024-03", [band("d1/0", 0, ["a", "b"], true), band("d1/1", 140, ["c"]), band("d2/0", 240, ["d"], true)]]]);
  const rows = rowsOf(slots, (month) => bands.get(month));

  it("makes a row of every band of a month laid out and one placeholder of a month that is not", () => {
    expect(rows.map((row) => [row.key, row.start, row.size])).toEqual([
      ["2024-03/d1/0", 0, 140],
      ["2024-03/d1/1", 140, 100],
      ["2024-03/d2/0", 240, 140],
      ["2024-02/placeholder", 380, 1000],
    ]);
  });

  it("is the first row whose bottom is below the top bar", () => {
    // Scrolled by 100 with a bar of 64: the line is at 164, inside the second band (140–240).
    expect(anchorOf(rows, 100, 64)).toEqual({ key: "2024-03/d1/1", month: "2024-03", top: 40, bottom: 140, placeholder: false, id: "c" });
    // A bottom exactly on the line is not below it.
    expect(anchorOf(rows, 76, 64)?.key).toBe("2024-03/d1/1");
    expect(anchorOf(rows, 400, 64)).toMatchObject({ key: "2024-02/placeholder", placeholder: true, top: -20, bottom: 980 });
    expect(anchorOf(rows, 5000, 64)).toBeNull();
  });

  it("is kept at its top by the correction when a month above it changes height", () => {
    const anchor = anchorOf(rows, 100, 64);
    // A month of 500 px arrives above.
    const after = rowsOf(slotsOf([{ month: "2024-04", height: 500, applied: false }, ...slots]), (month) => bands.get(month));
    expect(correction(anchor, after, 100, false)).toBe(500);
    expect(correction(anchor, rows, 100, false)).toBe(0);
    expect(correction(null, after, 100, false)).toBe(0);
  });

  it("follows its first picture when the bands are laid out again at another width", () => {
    const anchor = anchorOf(rows, 100, 64);
    const wider = new Map([["2024-03", [band("d1/0", 0, ["a", "b", "c"], true), band("d2/0", 140, ["d"], true)]]]);
    const after = rowsOf(slotsOf([{ month: "2024-03", height: 280, applied: true }, slots[1]!]), (month) => wider.get(month));
    // c was in a band starting at 140 (40 below the window's top); its band now starts at 0.
    expect(correction(anchor, after, 100, false)).toBe(-140);
  });

  it("keeps the bottom of a placeholder replaced while the window's top is inside it still after scrolling up", () => {
    // The window's top (scrolled by 900, bar 64) is inside the placeholder of February, 380–1380.
    const before = anchorOf(rows, 900, 64)!;
    expect(before.placeholder).toBe(true);
    const february = [band("f1/0", 0, ["x"], true), band("f1/1", 140, ["y"]), band("f2/0", 240, ["z"], true)];
    const laid = new Map([...bands, ["2024-02", february]]);
    const after = rowsOf(slotsOf([slots[0]!, { month: "2024-02", height: 380, applied: true }]), (month) => laid.get(month));
    const up = correction(before, after, 900, true);
    // Its bottom was 1380 − 900 = 480 below the window's top; it is now 760 − 900: scroll by −620 to keep it.
    expect(up).toBe(-620);
    expect(760 - (900 + up)).toBe(before.bottom);
    // Scrolling down, its top stays.
    expect(correction(before, after, 900, false)).toBe(0);
  });
});

describe("months held above the window", () => {
  it("move the position by exactly the sum of their height differences when applied", () => {
    const before = year();
    const after = slotsOf(before.map((slot, index) => ({ ...slot, height: index === 0 ? 1400 : index === 2 ? 700 : slot.height, applied: index === 0 || index === 2 })));
    // Scrolled to 5000: months 0 to 4 end above the bar; 0 grew by 400, 2 shrank by 300.
    expect(heldDelta(before, after, 5000, 64)).toBe(100);
    // A month below the bar changing counts for nothing.
    const below = slotsOf(before.map((slot, index) => ({ ...slot, height: index === 8 ? 3000 : slot.height })));
    expect(heldDelta(before, below, 5000, 64)).toBe(0);
  });

  it("are those whose bottom is at or above the bar", () => {
    const [first] = year();
    expect(whollyAbove(first!, 936, 64)).toBe(true);
    expect(whollyAbove(first!, 935, 64)).toBe(false);
  });
});

describe("the place in the address", () => {
  const slots = slotsOf([
    { month: "2024-03", height: 380, applied: true },
    { month: "2024-02", height: 1000, applied: false },
  ]);
  const bands = new Map([["2024-03", [band("d1/0", 0, ["a", "b"], true), band("d1/1", 140, ["c"]), band("d2/0", 240, ["d"], true)]]]);
  const rows = rowsOf(slots, (month) => bands.get(month));

  it("is the anchor's month and the first picture below the bar, and nothing at the very top", () => {
    expect(placeAt(rows, 0, 64)).toEqual({});
    expect(placeAt(rows, 100, 64)).toEqual({ month: "2024-03", asset: "c" });
    // The line at 64 + 175 = 239 is in the gap below c (140 + 97): the next picture is d.
    expect(placeAt(rows, 175, 64)).toEqual({ month: "2024-03", asset: "d" });
    expect(placeAt(rows, 500, 64)).toEqual({ month: "2024-02" });
  });

  it("finds the band of a picture, and where its tile is", () => {
    expect(bandTop(rows, "2024-03", "d")).toBe(240);
    expect(bandTop(rows, "2024-03", "gone")).toBe(0);
    expect(bandTop(rows, "2024-03")).toBe(0);
    expect(bandTop(rows, "2024-02")).toBeNull();
    expect(tileBox(rows, "c")).toEqual({ top: 140, bottom: 237 });
    expect(tileBox(rows, "x")).toBeNull();
  });

  it("goes to the nearest older month when the one asked for is gone, else to the oldest", () => {
    const months = ["2024-05", "2024-03", "2023-11"];
    expect(monthToShow(months, "2024-03")).toBe("2024-03");
    expect(monthToShow(months, "2024-04")).toBe("2024-03");
    expect(monthToShow(months, "2030-01")).toBe("2024-05");
    expect(monthToShow(months, "2001-01")).toBe("2023-11");
    expect(monthToShow([], "2001-01")).toBeUndefined();
  });

  it("keeps only a well-formed month and asset", () => {
    expect(parsePlace({ month: "2019-06", asset: "abc123" })).toEqual({ month: "2019-06", asset: "abc123" });
    expect(parsePlace({ month: "2019-13", asset: "a/b" })).toEqual({});
    expect(parsePlace({ month: "2019-6", asset: "x".repeat(65) })).toEqual({});
    expect(parsePlace({ month: 201906, asset: "" })).toEqual({});
  });
});

describe("what is at the top of the window", () => {
  // March: the 9th over two bands (its heading at 40), the 2nd from 240 (its heading at 280); February not read, from 380.
  const slots = slotsOf([
    { month: "2024-03", height: 380, applied: true },
    { month: "2024-02", height: 1000, applied: false },
  ]);
  const bands = new Map([
    ["2024-03", [band("2024-03-09/0", 0, ["a", "b"], true), band("2024-03-09/1", 140, ["c"]), band("2024-03-02/0", 240, ["d"], true)]],
  ]);
  const rows = rowsOf(slots, (month) => bands.get(month));

  it("keeps the heading of the day whose photos are at the line, from where it reaches the line until the next day's heading does", () => {
    expect(pinnedAt(rows, 39)).toBeNull();
    expect(pinnedAt(rows, 40)).toEqual({ index: 0, next: 280 });
    // On the day's second band, and in the space above the next day's heading: still the 9th, the 2nd coming at 280.
    expect(pinnedAt(rows, 200)).toEqual({ index: 0, next: 280 });
    expect(pinnedAt(rows, 279)).toEqual({ index: 0, next: 280 });
    // The 2nd is pushed by February, not read, from where it starts.
    expect(pinnedAt(rows, 280)).toEqual({ index: 2, next: 380 });
    expect(pinnedAt(rows, 380)).toBeNull();
    expect(pinnedAt(rows, 5000)).toBeNull();
  });

  it("is a day where its month is laid out, and the month where it is not", () => {
    expect(dateAt(rows, 0)).toBe("2024-03");
    expect(dateAt(rows, 200)).toBe("2024-03-09");
    expect(dateAt(rows, 300)).toBe("2024-03-02");
    expect(dateAt(rows, 400)).toBe("2024-02");
    // Past the end, the last month; nothing in an empty list.
    expect(dateAt(rows, 5000)).toBe("2024-02");
    expect(dateAt([], 0)).toBeNull();
  });

  it("keeps every heading of short days sharing a row, and names the newest of them", () => {
    // The 9th and the 8th share the first row of March, one row each; the 7th from 140.
    const shared = band("2024-03-09/0", 0, ["a", "b"], true);
    shared.headings.push({ key: "2024-03-08/0", label: "8", x: 400, y: 40, width: 100, labelWidth: 0 });
    const days = new Map([["2024-03", [shared, band("2024-03-07/0", 140, ["c"], true)]]]);
    const both = rowsOf(slotsOf([{ month: "2024-03", height: 280, applied: true }]), (month) => days.get(month));
    expect(pinnedAt(both, 60)).toEqual({ index: 0, next: 180 });
    expect(dateAt(both, 60)).toBe("2024-03-09");
    expect(dateAt(both, 200)).toBe("2024-03-07");
  });
});

describe("idleness and the address", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("is idle 150 ms after the last scroll event, and not while a finger is down", () => {
    const onIdle = vi.fn();
    const idle = idleTracker(onIdle);
    idle.scrolled();
    vi.advanceTimersByTime(100);
    idle.scrolled();
    vi.advanceTimersByTime(100);
    expect(idle.isIdle()).toBe(false);
    vi.advanceTimersByTime(50);
    expect(idle.isIdle()).toBe(true);
    expect(onIdle).toHaveBeenCalledTimes(1);
    idle.touchStart();
    vi.advanceTimersByTime(1000);
    expect(idle.isIdle()).toBe(false);
    idle.touchEnd();
    vi.advanceTimersByTime(150);
    expect(idle.isIdle()).toBe(true);
    expect(onIdle).toHaveBeenCalledTimes(2);
  });

  it("writes the address only when idle and at most once a second", () => {
    let place: Place = { month: "2024-03", asset: "a" };
    const written: Place[] = [];
    let writer: ReturnType<typeof addressWriter> | null = null;
    const idle = idleTracker(() => writer?.poke());
    writer = addressWriter(
      () => place,
      () => idle.isIdle(),
      (found) => {
        written.push(found);
        return true;
      },
      1000,
      () => Date.now(),
    );
    // Scrolling for half a second writes nothing.
    for (let step = 0; step < 10; step++) {
      idle.scrolled();
      vi.advanceTimersByTime(50);
    }
    expect(written).toEqual([]);
    vi.advanceTimersByTime(100);
    expect(written).toEqual([{ month: "2024-03", asset: "a" }]);
    // Scrolling again and stopping 400 ms later: the second place waits for the second to be over.
    place = { month: "2024-02", asset: "b" };
    idle.scrolled();
    vi.advanceTimersByTime(150);
    expect(written).toHaveLength(1);
    vi.advanceTimersByTime(849);
    expect(written).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(written).toEqual([
      { month: "2024-03", asset: "a" },
      { month: "2024-02", asset: "b" },
    ]);
    // Scrolling again when the second is over: nothing is written while it goes on.
    place = { month: "2024-01", asset: "c" };
    vi.advanceTimersByTime(2000);
    idle.scrolled();
    writer.poke();
    expect(written).toHaveLength(2);
    vi.advanceTimersByTime(150);
    expect(written).toHaveLength(3);
  });

  it("does not count a place that was already in the address", () => {
    const writes = vi.fn(() => false);
    const writer = addressWriter(() => ({}), () => true, writes, 1000, () => Date.now());
    writer.poke();
    writer.poke();
    expect(writes).toHaveBeenCalledTimes(2);
  });
});
