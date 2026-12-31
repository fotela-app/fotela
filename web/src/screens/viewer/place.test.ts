import { describe, expect, it } from "vitest";
import type { Place } from "../../api/shapes";
import { placeParts } from "./place";

const harbour: Place = {
  town: { name: "Hafen", en: "Harbour", zh: "港口" },
  region: { name: "Westland oberes", en: "Upper Westland" },
  country: { name: "Westland", en: "Westland", zh: "西兰" },
};

describe("the place of a photo in words", () => {
  it("shows the English names in English, and in en-GB too", () => {
    expect(placeParts(harbour, "en")).toEqual(["Harbour", "Upper Westland", "Westland"]);
    expect(placeParts(harbour, "en-GB")).toEqual(["Harbour", "Upper Westland", "Westland"]);
  });

  it("shows the Chinese names in Chinese", () => {
    expect(placeParts(harbour, "zh-CN")).toEqual(["港口", "Upper Westland", "西兰"]);
  });

  it("shows the English name in German where there is one, else the local name", () => {
    expect(placeParts({ town: { name: "Hafen", zh: "港口" } }, "de")).toEqual(["Hafen"]);
    expect(placeParts({ town: { name: "Hafen", en: "Harbour" } }, "de")).toEqual(["Harbour"]);
  });

  it("falls back to the local name where there is no English name, and to English where there is no Chinese one", () => {
    expect(placeParts({ region: { name: "Oberes" }, country: { name: "Westland", en: "Westland" } }, "en")).toEqual(["Oberes", "Westland"]);
    expect(placeParts({ town: { name: "Hafen", en: "Harbour" } }, "zh-CN")).toEqual(["Harbour"]);
    expect(placeParts({ town: { name: "Hafen" } }, "zh-CN")).toEqual(["Hafen"]);
  });

  it("shows a repeated name once", () => {
    expect(placeParts({ town: { name: "Westland", en: "Westland" }, region: { name: "Westland", en: "Westland" }, country: { name: "Westland" } }, "en")).toEqual(["Westland"]);
  });

  it("gives no parts for an empty place", () => {
    expect(placeParts({}, "en")).toEqual([]);
  });
});
