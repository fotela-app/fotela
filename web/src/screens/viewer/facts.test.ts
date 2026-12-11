import { describe, expect, it } from "vitest";
import type { Asset } from "../../api/shapes";
import { bias, exposureCells, focal, formatName, lens, positionOf, seconds, shutter, sizeParts } from "./facts";

const asset = (more: Partial<Asset> = {}): Asset => ({
  id: "a",
  mime: "image/jpeg",
  version: "v1",
  thumb: true,
  sort_ts: 1,
  imported_at: "2024-01-01T00:00:00Z",
  favorite: false,
  tags: [],
  albums: [],
  files: [],
  ...more,
});

const strip = (more: Partial<Asset>) => exposureCells(asset(more)).map((cell) => cell.text);

describe("the exposure strip", () => {
  it("shows ISO, focal length, bias, aperture and shutter in that order", () => {
    expect(strip({ iso: 100, focal_length_mm: 35, exposure_bias_ev: 0, f_number: 4, exposure_time: "1/500" })).toEqual(["ISO 100", "35 mm", "0 ev", "ƒ/4", "1/500 s"]);
  });

  it("shows the 35 mm equivalent when the file has one, and the physical length when it has not", () => {
    expect(focal(asset({ focal_length_mm: 4.25, focal_length_35mm: 26 }))).toBe("26 mm");
    expect(focal(asset({ focal_length_mm: 4.25 }))).toBe("4.25 mm");
    expect(focal(asset({ focal_length_35mm: 26 }))).toBe("26 mm");
    expect(focal(asset())).toBeNull();
  });

  it("writes a shutter given in nanoseconds as one over the nearest whole number", () => {
    expect(seconds("747943/1000000000")).toBeCloseTo(0.000747943);
    expect(shutter("747943/1000000000")).toBe("1/1337 s");
    expect(shutter("8333333/1000000000")).toBe("1/120 s");
    expect(shutter("1/4000")).toBe("1/4000 s");
  });

  it("writes a shutter of 0.3 s and longer in seconds with one decimal at most", () => {
    expect(shutter("2")).toBe("2 s");
    expect(shutter("13/10")).toBe("1.3 s");
    expect(shutter("1/3")).toBe("0.3 s");
    expect(shutter("1/4")).toBe("1/4 s");
    expect(shutter("30")).toBe("30 s");
  });

  it("leaves out a shutter that is not a positive fraction", () => {
    for (const text of ["0", "1/0", "", "a/b", "1/2/3", "-1/50"]) expect(shutter(text)).toBeNull();
    expect(strip({ exposure_time: "0/1", iso: 50 })).toEqual(["ISO 50"]);
  });

  it("writes thirds of a stop as fractions, and other values as decimals, with a minus sign", () => {
    expect(bias(0)).toBe("0");
    expect(bias(0.33)).toBe("+⅓");
    expect(bias(-0.33)).toBe("−⅓");
    expect(bias(0.67)).toBe("+⅔");
    expect(bias(1.33)).toBe("+1⅓");
    expect(bias(-1.67)).toBe("−1⅔");
    expect(bias(-0.7)).toBe("−0.7");
    expect(bias(0.5)).toBe("+0.5");
    expect(bias(2)).toBe("+2");
    expect(bias(0.3)).toBe("+0.3");
  });

  it("has a cell only for what is known, and none at all when nothing is", () => {
    expect(strip({ f_number: 1.78, iso: 64 })).toEqual(["ISO 64", "ƒ/1.78"]);
    expect(strip({ exposure_bias_ev: -0.33 })).toEqual(["−⅓ ev"]);
    expect(strip({ lens_model: "XF23mmF2 R WR" })).toEqual([]);
    expect(strip({})).toEqual([]);
  });
});

describe("the lines of the card", () => {
  it("names the lens when the file does, else gives the focal length and the aperture that are known", () => {
    expect(lens(asset({ lens_model: "EF24-70mm f/2.8L", focal_length_mm: 35, f_number: 4 }))).toBe("EF24-70mm f/2.8L");
    expect(lens(asset({ focal_length_mm: 35, f_number: 4 }))).toBe("35 mm · ƒ/4");
    expect(lens(asset({ f_number: 2.8 }))).toBe("ƒ/2.8");
    expect(lens(asset())).toBeNull();
  });

  it("gives megapixels, dimensions and the size on disk, each when known", () => {
    const parts = (more: Partial<Asset>, bytes?: number) => sizeParts(asset(more), bytes).map((part) => part.text);
    expect(parts({ width: 6000, height: 4000 }, 12_800_000)).toEqual(["24 MP", "6,000 × 4,000", "12.8 MB"]);
    expect(parts({ width: 1600, height: 1000 })).toEqual(["1.6 MP", "1,600 × 1,000"]);
    expect(parts({ width: 64, height: 48 }, 900)).toEqual(["64 × 48", "900 bytes"]);
    expect(parts({}, 2500)).toEqual(["2.5 kB"]);
  });

  it("names the format of a picture and of a video from its type", () => {
    expect(formatName(asset({ mime: "image/heic" }))).toBe("HEIC");
    expect(formatName(asset({ mime: "image/x-adobe-dng" }))).toBe("DNG");
    expect(formatName(asset({ mime: "video/quicktime" }))).toBe("MOV");
    expect(formatName(asset({ mime: "video/mp4" }))).toBe("MP4");
    expect(formatName(asset({ mime: "video/x-unknown" }))).toBeNull();
  });
});

describe("the position in the dated timeline", () => {
  const months = [
    { month: "2024-03", count: 2 },
    { month: "2024-02", count: 0 },
    { month: "2024-01", count: 26 },
  ];

  it("counts from the newest photo, across the months before", () => {
    expect(positionOf(months, "2024-03", 0)).toEqual({ n: 1, total: 28 });
    expect(positionOf(months, "2024-01", 11)).toEqual({ n: 14, total: 28 });
    expect(positionOf(months, "2024-01", 25)).toEqual({ n: 28, total: 28 });
  });

  it("is not known for a month the list lacks, a photo not found in its month, or counts that are behind", () => {
    expect(positionOf(months, "2023-12", 0)).toBeNull();
    expect(positionOf(months, "2024-03", -1)).toBeNull();
    expect(positionOf(months, "2024-03", 40)).toBeNull();
  });
});
