import { describe, expect, it } from "vitest";
import { type Day, estimateHeight, layoutDays, optionsFor, sizeOf } from "./layout";

const wide = optionsFor(1200);
const pieces = (n: number, aspect?: number) =>
  Array.from({ length: n }, (_, i) => ({
    id: `p${i}`,
    ...(aspect === undefined ? {} : { aspect }),
  }));
const day = (
  key: string,
  n: number,
  aspect = 1.5,
  label: string | null = key,
): Day => ({
  key,
  label,
  pieces: pieces(n, aspect),
});

describe("justified rows", () => {
  it("fills the width exactly with a full row", () => {
    const layout = layoutDays([day("d", 20)], { ...wide, shareRows: false });
    const row = layout.bands[0]!.cells;
    const last = row[row.length - 1]!;
    expect(last.x + last.width).toBe(wide.width);
  });

  it("never overlaps two cells of a row and keeps the gaps near the gap", () => {
    const layout = layoutDays([day("d", 40, 1.37)], wide);
    for (const band of layout.bands) {
      for (let i = 1; i < band.cells.length; i++) {
        const a = band.cells[i - 1]!;
        const b = band.cells[i]!;
        expect(Math.abs(b.x - (a.x + a.width) - wide.gap)).toBeLessThanOrEqual(
          1,
        );
      }
    }
  });

  it("does not stretch the last row of a day", () => {
    const layout = layoutDays([day("d", 10)], { ...wide, shareRows: false });
    const last = layout.bands[layout.bands.length - 1]!;
    expect(layout.bands.length).toBeGreaterThan(1);
    expect(last.cells[0]!.height).toBe(wide.rowHeight);
  });

  it("lays out a piece with no, zero, NaN or negative aspect as a square", () => {
    const odd: Day = {
      key: "d",
      label: "d",
      pieces: [
        { id: "a" },
        { id: "b", aspect: 0 },
        { id: "c", aspect: NaN },
        { id: "d", aspect: -2 },
      ],
    };
    const cells = layoutDays([odd], wide).bands[0]!.cells;
    for (const c of cells) {
      expect(c.width).toBe(wide.rowHeight);
      expect(c.height).toBe(wide.rowHeight);
    }
  });

  it("makes a panorama wider than the width a row by itself that fits", () => {
    const options = { ...optionsFor(300), shareRows: false };
    const layout = layoutDays(
      [
        {
          key: "d",
          label: "d",
          pieces: [
            { id: "pano", aspect: 4 },
            { id: "x", aspect: 1 },
          ],
        },
      ],
      options,
    );
    const first = layout.bands[0]!;
    expect(first.cells).toHaveLength(1);
    expect(first.cells[0]!.width).toBe(300);
    expect(first.cells[0]!.height).toBe(75);
  });

  it("puts a panorama that follows other pieces in a row of its own", () => {
    const options = optionsFor(375);
    const layout = layoutDays([{ key: "d", label: null, pieces: [{ id: "a", aspect: 1 }, { id: "p", aspect: 4 }] }], options);
    expect(layout.bands.map((band) => band.cells.map((cell) => cell.id))).toEqual([["a"], ["p"]]);
    const [p] = layout.bands[1]!.cells;
    expect(p!.x + p!.width).toBe(375);
    expect(layout.bands[0]!.cells[0]!.height).toBe(options.rowHeight);
  });

  it("gives a day of one piece a band of daySpace + rowHeight + gap, its heading over the top of the piece", () => {
    const layout = layoutDays([day("d", 1)], wide);
    expect(layout.bands).toHaveLength(1);
    expect(layout.bands[0]!.height).toBe(wide.daySpace + wide.rowHeight + wide.gap);
    expect(layout.bands[0]!.headings).toHaveLength(1);
    expect(layout.bands[0]!.cells[0]!.y).toBe(wide.daySpace);
    expect(layout.bands[0]!.headings[0]!.y).toBe(wide.daySpace);
  });

  it("stacks bands so each top is the previous top plus height and the layout height is the end", () => {
    const layout = layoutDays([day("a", 15), day("b", 2), day("c", 30)], wide);
    let top = 0;
    for (const band of layout.bands) {
      expect(band.top).toBe(top);
      top += band.height;
    }
    const last = layout.bands[layout.bands.length - 1]!;
    expect(layout.height).toBe(last.top + last.height);
  });

  it("has no heading and no heading space when the label is null", () => {
    const layout = layoutDays([day("u", 1, 1.5, null)], wide);
    const band = layout.bands[0]!;
    expect(band.headings).toEqual([]);
    expect(band.height).toBe(wide.rowHeight + wide.gap);
    expect(band.cells[0]!.y).toBe(0);
  });

  it("lets two short days share a band on a wide screen, each heading at its own x", () => {
    const layout = layoutDays([day("a", 2, 1), day("b", 2, 1)], wide);
    expect(layout.bands).toHaveLength(1);
    const [h1, h2] = layout.bands[0]!.headings;
    expect(h1!.x).toBe(0);
    expect(h2!.x).toBeGreaterThan(h1!.x + h1!.width);
    expect(layout.bands[0]!.cells).toHaveLength(4);
  });

  it("gives the heading of a day the width of the day's first row", () => {
    const lone = layoutDays([day("a", 1)], wide).bands[0]!;
    expect(lone.headings[0]!.width).toBe(lone.cells[0]!.width);
    const long = layoutDays([day("b", 20)], wide).bands[0]!;
    expect(long.headings[0]!.width).toBe(wide.width);
  });

  it("widens a first row narrower than its heading to the heading, never past the width, and leaves a full row as it is", () => {
    const narrow = layoutDays([{ ...day("a", 1, 0.5), labelWidth: 180 }], wide).bands[0]!;
    expect(narrow.cells[0]!.width).toBe(180);
    expect(narrow.cells[0]!.height).toBe(wide.rowHeight);
    expect(narrow.headings[0]!.width).toBe(180);
    const huge = layoutDays([{ ...day("b", 1, 0.5), labelWidth: 5000 }], wide).bands[0]!;
    expect(huge.cells[0]!.width).toBe(wide.width);
    const cellsOf = (days: Day[]) => layoutDays(days, wide).bands.map((band) => band.cells);
    expect(cellsOf([{ ...day("c", 20), labelWidth: 300 }])).toEqual(cellsOf([day("c", 20)]));
  });

  it("lets two short days share a band, each heading over its own day only", () => {
    const labelled = (key: string): Day => ({ ...day(key, 2, 1), labelWidth: 100 });
    const layout = layoutDays([labelled("a"), labelled("b")], wide);
    expect(layout.bands).toHaveLength(1);
    const [h1, h2] = layout.bands[0]!.headings;
    expect(h1!.x + h1!.width + wide.dayGap).toBeLessThanOrEqual(h2!.x);
    expect(h1!.width).toBeGreaterThanOrEqual(100);
    const cells = layout.bands[0]!.cells;
    expect(h2!.x + h2!.width).toBe(cells.at(-1)!.x + cells.at(-1)!.width);
  });

  it("starts a band of its own for a day that, widened to its heading, would not fit beside the one before", () => {
    const layout = layoutDays([day("a", 2, 1), { ...day("b", 2, 1), labelWidth: 100 }, { ...day("c", 1, 1), labelWidth: wide.width }], {
      ...wide,
    });
    expect(layout.bands.map((b) => b.headings.map((h) => h.key))).toEqual([["a", "b"], ["c"]]);
    // A square of 200 widened to 500 still leaves room for the next square beside it.
    const wideLabel = layoutDays([{ ...day("a", 1, 1), labelWidth: 500 }, day("b", 1, 1)], wide);
    expect(wideLabel.bands).toHaveLength(1);
    expect(wideLabel.bands[0]!.cells.map((c) => [c.x, c.width])).toEqual([[0, 500], [524, 200]]);
  });

  it("keeps the earlier results when no heading width is given", () => {
    const days = [day("a", 2, 1), day("b", 2, 1)];
    const layout = layoutDays(days, wide);
    // Two days of two squares of 200 share the band, the second a day gap after the first: as before headings had widths.
    expect(layout.bands).toHaveLength(1);
    expect(layout.bands[0]!.cells.map((c) => [c.x, c.width])).toEqual([[0, 200], [203, 200], [427, 200], [630, 200]]);
    expect(layout.bands[0]!.headings.map((h) => [h.key, h.x])).toEqual([["a", 0], ["b", 427]]);
    expect(layout).toEqual(layoutDays(days.map((d) => ({ ...d, labelWidth: 0 })), wide));
  });

  it("gives the same short days a band each on a phone", () => {
    const phone = optionsFor(375);
    const layout = layoutDays([day("a", 1), day("b", 1)], phone);
    expect(layout.bands).toHaveLength(2);
  });

  it("never lets a long day share a band", () => {
    const layout = layoutDays(
      [day("a", 2, 1), day("long", 20), day("b", 2, 1)],
      wide,
    );
    const keys = layout.bands.map((b) => b.key);
    expect(keys[0]).toBe("a/0");
    expect(layout.bands[0]!.headings.map((h) => h.key)).toEqual(["a"]);
    expect(
      layout.bands[layout.bands.length - 1]!.headings.map((h) => h.key),
    ).toEqual(["b"]);
  });

  it("is deterministic, and estimates 0 for 0 and more for more", () => {
    const days = [day("a", 7), day("b", 3)];
    expect(layoutDays(days, wide)).toEqual(layoutDays(days, wide));
    expect(estimateHeight(0, wide)).toBe(0);
    expect(estimateHeight(100, wide)).toBeGreaterThan(estimateHeight(10, wide));
    expect(estimateHeight(50, wide)).toBe(estimateHeight(50, wide));
  });

  it("shares rows on a wide screen only", () => {
    expect(optionsFor(375).shareRows).toBe(false);
    expect(optionsFor(1440).shareRows).toBe(true);
  });
});

describe("the size of the rows", () => {
  const SIZES = [0.6, 1, 1.8];

  it("multiplies the width's own row height, on the slider's steps and within its range, and leaves a phone's alone", () => {
    expect(SIZES.map((size) => optionsFor(1200, size).rowHeight)).toEqual([120, 200, 360]);
    expect(SIZES.map((size) => optionsFor(800, size).rowHeight)).toEqual([96, 160, 288]);
    expect(SIZES.map((size) => optionsFor(375, size).rowHeight)).toEqual([120, 120, 120]);
    expect(optionsFor(1200, 5).rowHeight).toBe(360);
    expect(optionsFor(1200, 0.1).rowHeight).toBe(120);
    expect(optionsFor(1200, 1.24).rowHeight).toBe(240);
    expect([sizeOf("big"), sizeOf(Number.NaN), sizeOf(undefined), sizeOf(0.6)]).toEqual([1, 1, 1, 0.6]);
  });

  it("puts fewer photos in a row as the rows get higher, each full row filling the width", () => {
    const counts = SIZES.map((size) => {
      const layout = layoutDays([day("a", 40, 1.5, null)], optionsFor(1200, size));
      const full = layout.bands.slice(0, -1);
      for (const band of full) {
        const last = band.cells.at(-1)!;
        expect(band.cells[0]!.x).toBe(0);
        expect(last.x + last.width).toBe(1200);
      }
      return full[0]!.cells.length;
    });
    expect(counts[0]!).toBeGreaterThan(counts[1]!);
    expect(counts[1]!).toBeGreaterThan(counts[2]!);
  });

  it("estimates a month of typical photos, 1.4 wide and twelve a day, as high as it is laid out at every size", () => {
    for (const width of [375, 800, 1200]) {
      for (const size of SIZES) {
        const options = optionsFor(width, size);
        const days = Array.from({ length: 31 }, (_, index) => ({ ...day(`d${index}`, 12, 1.4), labelWidth: 100 }));
        const laid = layoutDays(days, options).height;
        expect(Math.abs(estimateHeight(31 * 12, options) - laid) / laid, `${width} px at ${size}`).toBeLessThan(0.02);
      }
    }
  });
});
