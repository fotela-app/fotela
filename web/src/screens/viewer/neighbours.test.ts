import { describe, expect, it } from "vitest";
import { neighbours } from "./neighbours";

const items = [{ id: "a" }, { id: "b" }, { id: "c" }];

describe("neighbours", () => {
  it("gives the first item a next and no previous", () => {
    expect(neighbours(items, "a")).toEqual({ next: "b", index: 0 });
  });
  it("gives the item in the middle both", () => {
    expect(neighbours(items, "b")).toEqual({ previous: "a", next: "c", index: 1 });
  });
  it("gives the last loaded item a previous and no next", () => {
    expect(neighbours(items, "c")).toEqual({ previous: "b", index: 2 });
  });
  it("gives an item that is not loaded neither, and index -1", () => {
    expect(neighbours(items, "z")).toEqual({ index: -1 });
    expect(neighbours([], "a")).toEqual({ index: -1 });
  });
  it("gives the only item neither", () => {
    expect(neighbours([{ id: "a" }], "a")).toEqual({ index: 0 });
  });
});
