import { describe, expect, it } from "vitest";
import type { Item } from "../../api/shapes";
import { formatDayHeading } from "../../i18n";
import { groupByDay, typeLabel } from "./groups";

const item = (id: string, captured?: string, mime = "image/jpeg"): Item => ({
  id,
  mime,
  version: "1",
  thumb: true,
  ...(captured === undefined ? {} : { captured }),
});

describe("grouping by day", () => {
  const shaped = (id: string, captured: string, aspect?: number): Item => ({ ...item(id, captured), ...(aspect === undefined ? {} : { aspect }) });

  it("splits the items by local date, in the order given, with the proportions and the date of each", () => {
    const days = groupByDay(
      [
        shaped("a", "2024-03-02T22:00:00", 1.5),
        shaped("b", "2024-03-02T08:00:00"),
        shaped("c", "2024-03-01T23:59:59", 0.75),
      ],
      false,
    );
    expect(days.map((day) => [day.key, day.pieces])).toEqual([
      ["2024-03-02", [{ id: "a", aspect: 1.5, day: "2024-03-02" }, { id: "b", day: "2024-03-02" }]],
      ["2024-03-01", [{ id: "c", aspect: 0.75, day: "2024-03-01" }]],
    ]);
    expect(days.map((day) => day.label)).toEqual([
      formatDayHeading("2024-03-02T22:00:00", false),
      formatDayHeading("2024-03-01T23:59:59", false),
    ]);
  });

  it("names the year on the first day of each month only when asked", () => {
    const items = [shaped("a", "2024-03-02T10:00:00"), shaped("b", "2024-03-01T10:00:00"), shaped("c", "2024-02-28T10:00:00")];
    const withYear = groupByDay(items, true).map((day) => day.label);
    expect(withYear).toEqual([
      formatDayHeading("2024-03-02T10:00:00", true),
      formatDayHeading("2024-03-01T10:00:00", false),
      formatDayHeading("2024-02-28T10:00:00", true),
    ]);
    expect(withYear[0]).toContain("2024");
    expect(withYear[1]).not.toContain("2024");
    expect(groupByDay(items, false).map((day) => day.label)).toEqual([
      formatDayHeading("2024-03-02T10:00:00", false),
      formatDayHeading("2024-03-01T10:00:00", false),
      formatDayHeading("2024-02-28T10:00:00", false),
    ]);
  });

  it("makes one day of a local date whose photos were taken in different zones", () => {
    // Taken in Tokyo and in New York: the server keeps the local date together, whatever the instants were.
    const days = groupByDay([shaped("tokyo", "2024-11-01T00:10:00"), shaped("york", "2024-11-01T00:05:00"), shaped("old", "2024-10-31T23:30:00")], false);
    expect(days.map((day) => [day.key, day.pieces.map((piece) => piece.id)])).toEqual([
      ["2024-11-01", ["tokyo", "york"]],
      ["2024-10-31", ["old"]],
    ]);
  });

  it("gives a date that comes again a key of its own", () => {
    const days = groupByDay([shaped("a", "2024-03-02T10:00:00"), shaped("b", "2024-03-01T10:00:00"), shaped("c", "2024-03-02T09:00:00")], false);
    expect(days.map((day) => day.key)).toEqual(["2024-03-02", "2024-03-01", "2024-03-02#1"]);
  });

  it("makes no day of no items", () => {
    expect(groupByDay([], true)).toEqual([]);
  });
});

describe("the name of a format", () => {
  it("is the table's name for a known type, the mime for an unknown one, and null for a video", () => {
    expect(typeLabel(item("a", undefined, "image/heic"))).toBe("HEIC");
    expect(typeLabel(item("a", undefined, "image/webp"))).toBe("WebP");
    expect(typeLabel(item("a", undefined, "image/x-adobe-dng"))).toBe("DNG");
    expect(typeLabel(item("a", undefined, "image/tiff"))).toBe("image/tiff");
    expect(typeLabel(item("a", undefined, "video/quicktime"))).toBeNull();
    expect(typeLabel(item("a", undefined, "toString"))).toBe("toString");
  });
});
