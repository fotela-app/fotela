import { describe, expect, it } from "vitest";
import type { Place } from "../../api/shapes";
import { placeLines } from "./place";

const harbour: Place = {
  town: { name: "Hafen", en: "Harbour", zh: "港口" },
  region: { name: "Westland oberes", en: "Upper Westland" },
  country: { name: "Westland", en: "Westland", zh: "西兰" },
};

const park = { name: "Königspark", en: "King's Park" };
const tower = { name: "Turm", en: "Tower" };

describe("the place of a photo in two lines", () => {
  it("puts the town over the region and the country", () => {
    expect(placeLines(harbour, "en")).toEqual({ first: "Harbour", second: "Upper Westland, Westland" });
    expect(placeLines(harbour, "en-GB")).toEqual({ first: "Harbour", second: "Upper Westland, Westland" });
  });

  it("puts a landmark over the town and the country, and keeps the region for all the names", () => {
    expect(placeLines({ ...harbour, landmark: park }, "en")).toEqual({
      first: "King's Park",
      second: "Harbour, Westland",
      all: "King's Park, Harbour, Upper Westland, Westland",
    });
  });

  it("says a sight is near, over the landmark and the town, or the town and the country", () => {
    expect(placeLines({ ...harbour, near: tower, landmark: park }, "en")).toEqual({
      first: "Near Tower",
      second: "King's Park, Harbour",
      all: "Near Tower, King's Park, Harbour, Upper Westland, Westland",
    });
    expect(placeLines({ ...harbour, near: tower }, "en")).toMatchObject({ first: "Near Tower", second: "Harbour, Westland" });
  });

  it("does with the names there are", () => {
    expect(placeLines({ landmark: park, region: { name: "Oberes" }, country: { name: "Westland" } }, "en")).toEqual({ first: "King's Park", second: "Oberes, Westland" });
    expect(placeLines({ landmark: park }, "en")).toEqual({ first: "King's Park", second: "" });
    expect(placeLines({ near: tower, landmark: park, country: { name: "Westland" } }, "en")).toEqual({ first: "Near Tower", second: "King's Park, Westland" });
    expect(placeLines({}, "en")).toBeUndefined();
  });

  it("shows the Chinese names in Chinese, and English where there is none", () => {
    expect(placeLines(harbour, "zh-CN")).toEqual({ first: "港口", second: "Upper Westland, 西兰" });
    expect(placeLines({ town: { name: "Hafen", en: "Harbour" } }, "zh-CN")?.first).toBe("Harbour");
    expect(placeLines({ town: { name: "Hafen" } }, "zh-CN")?.first).toBe("Hafen");
  });

  it("shows the English name in German where there is one, else the local name", () => {
    expect(placeLines({ town: { name: "Hafen", zh: "港口" } }, "de")?.first).toBe("Hafen");
    expect(placeLines({ town: { name: "Hafen", en: "Harbour" } }, "de")?.first).toBe("Harbour");
  });

  it("shows a repeated name once", () => {
    const westland = { name: "Westland", en: "Westland" };
    expect(placeLines({ town: westland, region: westland, country: { name: "Westland" } }, "en")).toEqual({ first: "Westland", second: "" });
  });
});
