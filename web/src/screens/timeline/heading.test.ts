import { describe, expect, it } from "vitest";
import { checkPlace } from "./heading";
import { layoutDays, optionsFor, type Day } from "./layout";

const wide = optionsFor(1200);
const day = (key: string, aspects: number[], labelWidth: number): Day => ({
  key,
  label: key,
  labelWidth,
  pieces: aspects.map((aspect, index) => ({ id: `${key}${index}`, aspect })),
});

describe("where a tile's own check goes", () => {
  it("puts the check of a tile under its day's heading below the heading's strip, and leaves the others at the top", () => {
    // Squares of 200: the heading needs 250, so it is drawn over the first tile and the start of the second.
    const band = layoutDays([day("a", [1, 1, 1], 250)], wide).bands[0]!;
    const [first, second, third] = band.cells;
    expect(checkPlace(band, first!)).toBe("below");
    expect(checkPlace(band, second!)).toBe("below");
    expect(checkPlace(band, third!)).toBe("top");
  });

  it("gives the photo of a one-photo day no check of its own where the day has one, and one below the strip where it has none", () => {
    const band = layoutDays([day("a", [1], 100)], wide).bands[0]!;
    const days = new Map([["a", ["a0"]]]);
    expect(checkPlace(band, band.cells[0]!, days)).toBe("none");
    expect(checkPlace(band, band.cells[0]!)).toBe("below");
  });

  it("leaves the checks of the rows after a day's first at the top", () => {
    const bands = layoutDays([day("a", Array.from({ length: 20 }, () => 1.5), 250)], wide).bands;
    expect(bands.length).toBeGreaterThan(1);
    expect(bands[1]!.cells.map((cell) => checkPlace(bands[1]!, cell))).toEqual(bands[1]!.cells.map(() => "top"));
  });
});
