import { describe, expect, it } from "vitest";
import { idsAcross, monthsBetween } from "./monthRange";

const months = ["2024-12", "2024-11", "2024-10", "2024-09"];

describe("monthsBetween", () => {
  it("lists the months from the first to the second, both included, when the second is older", () => {
    expect(monthsBetween(months, "2024-12", "2024-10")).toEqual(["2024-12", "2024-11", "2024-10"]);
  });
  it("lists the same months, newest first, when the second is newer", () => {
    expect(monthsBetween(months, "2024-09", "2024-11")).toEqual(["2024-11", "2024-10", "2024-09"]);
  });
  it("lists the one month when both are the same", () => {
    expect(monthsBetween(months, "2024-11", "2024-11")).toEqual(["2024-11"]);
  });
});

describe("idsAcross", () => {
  const items = new Map([
    ["2024-12", [{ id: "a0" }, { id: "a1" }, { id: "a2" }]],
    ["2024-11", [{ id: "b0" }, { id: "b1" }]],
    ["2024-10", [{ id: "c0" }, { id: "c1" }, { id: "c2" }]],
  ]);
  const all = ["2024-12", "2024-11", "2024-10"];
  it("takes the tail of the first month, the whole of the middle one and the head of the last", () => {
    expect(idsAcross(items, all, "a1", "c1")).toEqual(["a1", "a2", "b0", "b1", "c0", "c1"]);
  });
  it("gives the same ids, in timeline order, going backwards", () => {
    expect(idsAcross(items, all, "c1", "a1")).toEqual(["a1", "a2", "b0", "b1", "c0", "c1"]);
  });
  it("stays inside the month when both are in it", () => {
    expect(idsAcross(items, ["2024-12"], "a2", "a0")).toEqual(["a0", "a1", "a2"]);
  });
});
