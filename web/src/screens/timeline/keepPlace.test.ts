import { describe, expect, it } from "vitest";
import { correction, pickAnchor } from "./keepPlace";

const tiles = [
  { id: "a", top: -150, bottom: -50 },
  { id: "b", top: -50, bottom: 50 },
  { id: "c", top: 50, bottom: 150 },
];

describe("keeping the place", () => {
  it("picks the first tile whose bottom is below the bottom of the top bar", () => {
    expect(pickAnchor(tiles, 0)).toEqual({ id: "b", top: -50 });
    expect(pickAnchor(tiles, 64)).toEqual({ id: "c", top: 50 });
    expect(pickAnchor(tiles, 500)).toBeNull();
    expect(pickAnchor([], 0)).toBeNull();
  });

  it("scrolls by the height of what was added above the anchor", () => {
    const anchor = pickAnchor(tiles, 0);
    expect(correction(anchor, 150)).toBe(200);
  });

  it("scrolls back when something above was removed", () => {
    expect(correction({ id: "b", top: 120 }, 20)).toBe(-100);
  });

  it("does not move when nothing changed, or when the anchor cannot be found", () => {
    expect(correction({ id: "b", top: -50 }, -50)).toBe(0);
    expect(correction({ id: "b", top: -50 }, null)).toBe(0);
    expect(correction(null, 10)).toBe(0);
  });
});
