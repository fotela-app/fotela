import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { layoutDays, optionsFor, type Band } from "./layout";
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
  dayStartAt,
  datesBetween,
  photoAt,
  photoToKeep,
  placeOf,
  placeAt,
  rowsOf,
  scrollBefore,
  scrollToKeep,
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

  it("keeps the photo at the top where it was when a long day is laid out again at another row height", () => {
    // One day of 60 photos at 1200 px, the window's top in its third row; then the rows made higher, and lower.
    const pieces = Array.from({ length: 60 }, (_, index) => ({ id: `p${index}`, aspect: 1.3 }));
    const rowsAt = (size: number) => {
      const layout = layoutDays([{ key: "2024-03-09", label: "Sat 9 Mar", pieces, labelWidth: 120 }], optionsFor(1200, size));
      return rowsOf(slotsOf([{ month: "2024-03", height: layout.height, applied: true }]), () => layout.bands);
    };
    const before = rowsAt(1);
    const scrollY = before[2]!.start + 30 - 64;
    const anchor = anchorOf(before, scrollY, 64)!;
    expect(anchor.key).toBe("2024-03/2024-03-09/2");
    const from = tileBox(before, anchor.id!)!.top - scrollY;
    for (const size of [1.8, 0.6]) {
      const after = rowsAt(size);
      // A row of the same key is there, holding other photos: the photo itself is followed.
      expect(after.find((row) => row.key === anchor.key)?.band?.cells.some((cell) => cell.id === anchor.id)).toBe(false);
      const to = tileBox(after, anchor.id!)!.top - (scrollY + correction(anchor, after, scrollY, false));
      expect(Math.abs(to - from)).toBeLessThan(optionsFor(1200, size).daySpace + 1);
    }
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

  it("is, for a new size of the photos, the first photo whose middle is below the toolbar, not a sliver of a row above it", () => {
    // Two rows of 100 px (photos of 97), then a month not laid out. The toolbar's line is at 56 from the window's top.
    const bands = [band("a", 0, ["a1", "a2"]), band("b", 100, ["b1", "b2"])];
    const rows = rowsOf(slotsOf([{ month: "2024-05", height: 200, applied: true }, { month: "2024-04", height: 500, applied: false }]), () => bands);
    // With the line 40 px into the first row, above the middle of its photos (48.5): a1 is seen.
    expect(photoAt(rows, 0, 40)).toBe("a1");
    // At 30 only the bottom 11 px of a1 are below the line: b1 is the photo seen.
    expect(photoAt(rows, 30, 56)).toBe("b1");
    // Where the line is in a month not laid out, there is none.
    expect(photoAt(rows, 300, 56)).toBeNull();
  });

  it("stays the photo kept last, at its first place, while the page is where keeping it left it, and is looked for again once the page moved", () => {
    const bands = [band("a", 0, ["a1", "a2"]), band("b", 100, ["b1", "b2"])];
    const rows = rowsOf(slotsOf([{ month: "2024-05", height: 200, applied: true }]), () => bands);
    // The list starts 500 px down the document. Kept last: a2, half of it under the toolbar, which left the page at 530.
    const a2 = { id: "a2", share: 0.5, offset: 0, scrollY: 530 };
    expect(photoToKeep(rows, 530, 500, 56, a2)).toBe(a2);
    // The page has moved since: the photo seen at the top, b1, where it is (the line at 87, its top 13 px below).
    expect(photoToKeep(rows, 531, 500, 56, a2)).toEqual({ id: "b1", share: 0, offset: 13 });
    expect(photoToKeep(rows, 530, 500, 56, null)).toEqual({ id: "b1", share: 0, offset: 14 });
    // A photo kept last that is no longer in the rows (removed meanwhile) is not kept.
    expect(photoToKeep(rows, 530, 500, 56, { ...a2, id: "gone" })).toEqual({ id: "b1", share: 0, offset: 14 });
  });

  it("is kept at its place at another size: the same share of it under the toolbar, or its top as far below it", () => {
    // The same two rows at 100 px (photos of 97), then at 200 px (photos of 194).
    const bands = [band("a", 0, ["a1", "a2"]), band("b", 100, ["b1", "b2"])];
    const grown = (one: Band): Band => ({ ...one, top: one.top * 2, height: 200, cells: one.cells.map((cell) => ({ ...cell, height: 194 })) });
    const small = rowsOf(slotsOf([{ month: "2024-05", height: 200, applied: true }]), () => bands);
    const large = rowsOf(slotsOf([{ month: "2024-05", height: 400, applied: true }]), () => bands.map(grown));
    // The page at 64, the line at 120: b1 (100 to 197) has 20 of its 97 px under the toolbar. At 200 px it is at 200 to
    // 394, and the same share, 40 px, under the toolbar puts the line at 240, the page at 184.
    const under = placeOf(small, "b1", 64, 56)!;
    expect(under.offset).toBe(0);
    expect(under.share).toBeCloseTo(20 / 97, 9);
    expect(scrollToKeep(large, under, 56)).toBeCloseTo(184, 6);
    // The page at 24, the line at 80: b1 is wholly below it, its top 20 px down; at 200 px the page at 124 keeps that.
    const below = placeOf(small, "b1", 24, 56)!;
    expect(below).toEqual({ id: "b1", share: 0, offset: 20 });
    expect(scrollToKeep(large, below, 56)).toBe(124);
    // A photo in neither: nothing to keep.
    expect(placeOf(small, "gone", 24, 56)).toBeNull();
    expect(scrollToKeep(large, { id: "gone", share: 0, offset: 0 }, 56)).toBeNull();
  });

  it("is looked for where the page was when a shorter list has already brought it up to its new end", () => {
    // At 9000 of a list made shorter, the browser has put the page at the new end, 3000: it was at 9000.
    expect(scrollBefore(3000, 9000, 3000)).toBe(9000);
    // Where the page can still go further down, it moved there itself (scrolling up): that is where it is.
    expect(scrollBefore(3000, 9000, 5000)).toBe(3000);
    // At the end, having scrolled down to it, or not moved at all.
    expect(scrollBefore(3000, 2500, 3000)).toBe(3000);
    expect(scrollBefore(3000, 3000, 3000)).toBe(3000);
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

  it("finds where the day whose photos are at the line begins, from its heading until the next day's", () => {
    expect(dayStartAt(rows, 39)).toBeNull();
    expect(dayStartAt(rows, 40)).toBe(0);
    // On the day's second band, and in the space above the next day's heading: still the 9th.
    expect(dayStartAt(rows, 200)).toBe(0);
    expect(dayStartAt(rows, 279)).toBe(0);
    expect(dayStartAt(rows, 280)).toBe(2);
    // February is not read.
    expect(dayStartAt(rows, 380)).toBeNull();
    expect(dayStartAt(rows, 5000)).toBeNull();
  });

  it("names the newest day at the top and the oldest at the bottom, a month where it is not read", () => {
    // The top in the space above the 9th's heading is the 9th, whose photos are just below.
    expect(datesBetween(rows, 0, 200)).toEqual({ newest: "2024-03-09", oldest: "2024-03-09" });
    expect(datesBetween(rows, 100, 300)).toEqual({ newest: "2024-03-09", oldest: "2024-03-02" });
    // The bottom in the space above the 2nd's heading: the 9th's photos are the last seen.
    expect(datesBetween(rows, 100, 270)).toEqual({ newest: "2024-03-09", oldest: "2024-03-09" });
    expect(datesBetween(rows, 300, 900)).toEqual({ newest: "2024-03-02", oldest: "2024-02" });
    expect(datesBetween(rows, 400, 900)).toEqual({ newest: "2024-02", oldest: "2024-02" });
    expect(datesBetween([], 0, 900)).toBeNull();
    // A list shorter than the window ends with its last day.
    const march = rowsOf(slotsOf([{ month: "2024-03", height: 380, applied: true }]), (month) => bands.get(month));
    expect(datesBetween(march, 0, 5000)).toEqual({ newest: "2024-03-09", oldest: "2024-03-02" });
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

  it("names the newest of short days sharing a row at the top, and the oldest at the bottom", () => {
    // The 9th and the 8th share the first row of March, one row each; the 7th from 140.
    const shared = band("2024-03-09/0", 0, ["a", "b"], true);
    shared.headings.push({ key: "2024-03-08/0", label: "8", x: 400, y: 40, width: 100, labelWidth: 0 });
    const days = new Map([["2024-03", [shared, band("2024-03-07/0", 140, ["c"], true)]]]);
    const both = rowsOf(slotsOf([{ month: "2024-03", height: 280, applied: true }]), (month) => days.get(month));
    expect(dayStartAt(both, 60)).toBe(0);
    expect(dateAt(both, 60)).toBe("2024-03-09");
    expect(dateAt(both, 200)).toBe("2024-03-07");
    expect(datesBetween(both, 60, 120)).toEqual({ newest: "2024-03-09", oldest: "2024-03-08" });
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
