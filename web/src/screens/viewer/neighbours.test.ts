import { describe, expect, it } from "vitest";
import { acrossMonths, neighbours } from "./neighbours";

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

describe("acrossMonths", () => {
  const months = [
    { month: "2024-03", count: 2 },
    { month: "2024-02", count: 0 },
    { month: "2024-01", count: 2 },
  ];
  const loaded: Record<string, { id: string }[]> = {
    "2024-03": [{ id: "m1" }, { id: "m2" }],
    "2024-01": [{ id: "j1" }, { id: "j2" }],
  };
  const items = (month: string) => loaded[month];

  it("steps inside a month as neighbours does", () => {
    expect(acrossMonths(months, items, "2024-03", "m1")).toEqual({ next: "m2", index: 0, needs: [] });
  });
  it("gives the last item of a month the first item of the next older month as next", () => {
    expect(acrossMonths(months, items, "2024-03", "m2")).toEqual({ previous: "m1", next: "j1", index: 1, needs: [] });
  });
  it("gives the first item of a month the last item of the newer month as previous", () => {
    expect(acrossMonths(months, items, "2024-01", "j1")).toEqual({ previous: "m2", next: "j2", index: 0, needs: [] });
  });
  it("skips a month with no items", () => {
    expect(acrossMonths(months, items, "2024-03", "m2").next).toBe("j1");
    expect(acrossMonths(months, items, "2024-01", "j1").previous).toBe("m2");
  });
  it("names an unloaded neighbouring month in needs and gives no id for it", () => {
    const only = (month: string) => (month === "2024-03" ? loaded["2024-03"] : undefined);
    expect(acrossMonths(months, only, "2024-03", "m2")).toEqual({ previous: "m1", index: 1, needs: ["2024-01"] });
  });
  it("gives index -1 and no neighbours for an asset that is not among the month's items", () => {
    expect(acrossMonths(months, items, "2024-03", "zz")).toEqual({ index: -1, needs: [] });
    expect(acrossMonths(months, () => undefined, "2024-03", "m1")).toEqual({ index: -1, needs: [] });
  });
  it("gives the oldest and newest items no neighbour beyond the ends", () => {
    expect(acrossMonths(months, items, "2024-03", "m1").previous).toBeUndefined();
    expect(acrossMonths(months, items, "2024-01", "j2").next).toBeUndefined();
  });
});
