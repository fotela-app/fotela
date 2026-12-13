import { describe, expect, it } from "vitest";
import { type Day, estimateHeight, layoutDays, layoutFlowing, optionsFor, sizeOf } from "./layout";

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
    const layout = layoutDays([day("d", 20)], wide);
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
    const layout = layoutDays([day("d", 10)], wide);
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
    expect(layout.bands[0]!.cells[0]!.y).toBe(wide.daySpace);
    expect(layout.bands[0]!.heading!.y).toBe(wide.daySpace);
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
    expect(band.heading).toBeNull();
    expect(band.height).toBe(wide.rowHeight + wide.gap);
    expect(band.cells[0]!.y).toBe(0);
  });

  it("lays a run out in rows that its days share, with no space between them, each cell with its photo's day", () => {
    const run: Day = {
      key: "2024-03",
      label: null,
      pieces: [
        { id: "a", aspect: 1, day: "2024-03-09" },
        { id: "b", aspect: 1, day: "2024-03-09" },
        { id: "c", aspect: 1, day: "2024-03-08" },
      ],
    };
    const layout = layoutDays([run], wide);
    expect(layout.bands).toHaveLength(1);
    const band = layout.bands[0]!;
    expect(band.heading).toBeNull();
    expect(band.cells.map((c) => [c.id, c.day, c.x, c.y])).toEqual([
      ["a", "2024-03-09", 0, 0],
      ["b", "2024-03-09", wide.rowHeight + wide.gap, 0],
      ["c", "2024-03-08", 2 * (wide.rowHeight + wide.gap), 0],
    ]);
    expect(band.height).toBe(wide.rowHeight + wide.gap);
  });

  it("gives the heading of a day the width of the day's first row", () => {
    const lone = layoutDays([day("a", 1)], wide).bands[0]!;
    expect(lone.heading!.width).toBe(lone.cells[0]!.width);
    const long = layoutDays([day("b", 20)], wide).bands[0]!;
    expect(long.heading!.width).toBe(wide.width);
  });

  it("widens a first row narrower than its heading to the heading, never past the width, and leaves a full row as it is", () => {
    const narrow = layoutDays([{ ...day("a", 1, 0.5), labelWidth: 180 }], wide).bands[0]!;
    expect(narrow.cells[0]!.width).toBe(180);
    expect(narrow.cells[0]!.height).toBe(wide.rowHeight);
    expect(narrow.heading!.width).toBe(180);
    const huge = layoutDays([{ ...day("b", 1, 0.5), labelWidth: 5000 }], wide).bands[0]!;
    expect(huge.cells[0]!.width).toBe(wide.width);
    const cellsOf = (days: Day[]) => layoutDays(days, wide).bands.map((band) => band.cells);
    expect(cellsOf([{ ...day("c", 20), labelWidth: 300 }])).toEqual(cellsOf([day("c", 20)]));
  });

  it("lays a day with no heading width out as one whose heading needs none", () => {
    const days = [day("a", 2, 1), day("b", 2, 1)];
    expect(layoutDays(days, wide)).toEqual(layoutDays(days.map((d) => ({ ...d, labelWidth: 0 })), wide));
  });

  it("gives each day rows of its own at every width, short days too", () => {
    for (const options of [wide, optionsFor(375)]) {
      const layout = layoutDays([day("a", 2, 1), day("long", 20), day("b", 2, 1)], options);
      const first = layout.bands[0]!;
      const last = layout.bands.at(-1)!;
      expect(first.key).toBe("a/0");
      expect(first.cells.map((c) => c.id)).toEqual(["p0", "p1"]);
      expect(layout.bands[1]!.key).toBe("long/0");
      expect(last.key).toBe("b/0");
      expect(last.heading!.key).toBe("b");
    }
  });

  it("is deterministic, and estimates 0 for 0 and more for more", () => {
    const days = [day("a", 7), day("b", 3)];
    expect(layoutDays(days, wide)).toEqual(layoutDays(days, wide));
    expect(estimateHeight(0, wide)).toBe(0);
    expect(estimateHeight(100, wide)).toBeGreaterThan(estimateHeight(10, wide));
    expect(estimateHeight(50, wide)).toBe(estimateHeight(50, wide));
  });
});

describe("months flowing into each other", () => {
  const month = (key: string, n: number, aspect = 1.5) => pieces(n, aspect).map((piece) => ({ ...piece, id: `${key}-${piece.id}` }));
  const widthOf = (band: { cells: { x: number; width: number }[] }) => band.cells.at(-1)!.x + band.cells.at(-1)!.width;

  it("gives a month's short last row to the next month, whose first rows take it in full", () => {
    const first = layoutFlowing("a", month("a", 7), [], false, wide);
    expect(first.carried.length).toBeGreaterThan(0);
    for (const band of first.layout.bands) expect(widthOf(band)).toBe(wide.width);
    const second = layoutFlowing("b", month("b", 9), first.carried, true, wide);
    expect(second.layout.bands[0]!.cells[0]!.id).toBe(first.carried[0]!.id);
    for (const band of second.layout.bands.slice(0, -1)) expect(widthOf(band)).toBe(wide.width);
    const shown = [...first.layout.bands, ...second.layout.bands].flatMap((band) => band.cells.map((cell) => cell.id));
    expect(shown).toEqual([...month("a", 7), ...month("b", 9)].map((piece) => piece.id));
  });

  it("keeps the last row of the timeline short, and a month's own when the next is not laid out", () => {
    const alone = layoutFlowing("a", month("a", 7), [], true, wide);
    expect(alone.carried).toEqual([]);
    expect(alone.layout).toEqual(layoutDays([{ key: "a", label: null, pieces: month("a", 7) }], wide));
    expect(alone.layout.bands.at(-1)!.cells[0]!.height).toBe(wide.rowHeight);
  });

  it("carries a month smaller than a row on to the next, joined with what it was given", () => {
    const first = layoutFlowing("a", month("a", 5), [], false, wide);
    const tiny = layoutFlowing("b", month("b", 1), first.carried, false, wide);
    expect(tiny.layout.bands).toEqual([]);
    expect(tiny.carried.map((piece) => piece.id)).toEqual([...first.carried.map((piece) => piece.id), "b-p0"]);
    const third = layoutFlowing("c", month("c", 20), tiny.carried, true, wide);
    expect(widthOf(third.layout.bands[0]!)).toBe(wide.width);
  });

  it("changes only a month's first and last rows with what the months around it hold", () => {
    const own = layoutFlowing("b", month("b", 40), [], true, wide).layout.bands;
    const given = layoutFlowing("b", month("b", 40), month("a", 2), false, wide).layout.bands;
    const ids = (bands: typeof own) => bands.map((band) => band.cells.map((cell) => cell.id).join());
    expect(ids(given).slice(-ids(own).length + 2, -1)).toEqual(ids(own).slice(2, -1));
  });

  it("keeps the joined rows near the target height, a lone portrait among wide ones too", () => {
    for (const carried of [month("a", 1, 0.67), month("a", 3, 1.5), month("a", 5, 1)]) {
      for (const band of layoutFlowing("b", month("b", 12, 1.5), carried, true, wide).layout.bands.slice(0, -1)) {
        const height = band.cells[0]!.height;
        expect(height).toBeGreaterThan(wide.rowHeight * 0.65);
        expect(height).toBeLessThan(wide.rowHeight * 1.5);
      }
    }
  });
});

describe("the size of the rows", () => {
  const SIZES = [0.6, 1, 1.8];

  it("multiplies the width's own row height, on the slider's steps and within its range, and leaves a phone's alone", () => {
    expect(SIZES.map((size) => optionsFor(1200, size).rowHeight)).toEqual([120, 200, 360]);
    expect(SIZES.map((size) => optionsFor(800, size).rowHeight)).toEqual([96, 160, 288]);
    expect(SIZES.map((size) => optionsFor(375, size).rowHeight)).toEqual([144, 144, 144]);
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

  it("estimates a month of typical photos, 1.4 wide, as high as the dated timeline lays it out, in one run, at every size", () => {
    for (const width of [375, 800, 1200]) {
      for (const size of SIZES) {
        const options = optionsFor(width, size);
        for (const count of [1, 7, 372]) {
          const laid = layoutDays([day("2024-03", count, 1.4, null)], options).height;
          expect(estimateHeight(count, options), `${count} at ${width} px and ${size}`).toBe(laid);
        }
      }
    }
  });
});
