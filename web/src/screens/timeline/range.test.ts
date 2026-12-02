import { describe, expect, it } from "vitest";
import { rangeBetween } from "./range";

const order = ["a", "b", "c", "d", "e"];

describe("rangeBetween", () => {
  it("lists the ids from the anchor forwards to the target", () => {
    expect(rangeBetween(order, "b", "d")).toEqual(["b", "c", "d"]);
  });

  it("lists them in order when the target comes first", () => {
    expect(rangeBetween(order, "d", "b")).toEqual(["b", "c", "d"]);
  });

  it("is the target alone when the anchor is missing or not in the order", () => {
    expect(rangeBetween(order, null, "c")).toEqual(["c"]);
    expect(rangeBetween(order, "zz", "c")).toEqual(["c"]);
  });

  it("is one id when both are the same", () => {
    expect(rangeBetween(order, "c", "c")).toEqual(["c"]);
  });
});
