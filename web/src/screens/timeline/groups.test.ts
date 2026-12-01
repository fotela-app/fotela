import { describe, expect, it } from "vitest";
import type { Item } from "../../api/shapes";
import { groupByMonth, typeLabel } from "./groups";

const item = (id: string, captured?: string, mime = "image/jpeg"): Item => ({
  id,
  mime,
  version: "1",
  thumb: true,
  ...(captured === undefined ? {} : { captured }),
});

describe("grouping by month", () => {
  it("starts a new group whenever the month differs from the one before, so a month can come twice", () => {
    const groups = groupByMonth(
      [
        item("a", "2024-03-02T10:00:00"),
        item("b", "2024-03-01T10:00:00"),
        item("c", "2024-02-28T10:00:00"),
        item("d", "2024-03-05T10:00:00"),
      ],
      false,
    );
    expect(groups.map((g) => [g.month, g.items.map((i) => i.id)])).toEqual([
      ["2024-03", ["a", "b"]],
      ["2024-02", ["c"]],
      ["2024-03", ["d"]],
    ]);
  });

  it("makes one group without a month of undated items", () => {
    const groups = groupByMonth([item("a"), item("b", "2024-03-02T10:00:00")], true);
    expect(groups).toHaveLength(1);
    expect(groups[0]?.month).toBeNull();
    expect(groups[0]?.items.map((i) => i.id)).toEqual(["a", "b"]);
  });

  it("keeps the key of a month when another month arrives above it, and gives a month that comes twice two keys", () => {
    const march = [item("a", "2024-03-02T10:00:00"), item("b", "2024-02-28T10:00:00"), item("c", "2024-03-05T10:00:00")];
    const before = groupByMonth(march, false).map((g) => g.key);
    expect(new Set(before).size).toBe(3);
    const after = groupByMonth([item("x", "2024-04-01T10:00:00"), ...march], false).map((g) => g.key);
    expect(after.slice(1)).toEqual(before);
  });

  it("makes no group of no items", () => {
    expect(groupByMonth([], false)).toEqual([]);
    expect(groupByMonth([], true)).toEqual([]);
  });

  it("puts an item without a usable time in a group without a month", () => {
    const groups = groupByMonth([item("a", "2024-03-02T10:00:00"), item("b"), item("c", "garbage"), item("d", "2024-03-02T10:00:00")], false);
    expect(groups.map((g) => [g.month, g.items.map((i) => i.id)])).toEqual([
      ["2024-03", ["a"]],
      [null, ["b", "c"]],
      ["2024-03", ["d"]],
    ]);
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
