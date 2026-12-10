import { describe, expect, it } from "vitest";
import { move, page, selectionKey } from "./keys";

const cell = (id: string, x: number, width = 100) => ({ id, x, width });
// Three bands: of three cells, of one wide cell, of two.
const rows = [
  { cells: [cell("a", 0), cell("b", 100), cell("c", 200)] },
  { cells: [cell("d", 0, 300)] },
  { cells: [cell("e", 0, 150), cell("f", 150, 150)] },
];

describe("the keys of the grid", () => {
  it("moves right and left to the next and previous cell in the band", () => {
    expect(move(rows, "a", "ArrowRight")).toEqual({ id: "b" });
    expect(move(rows, "c", "ArrowLeft")).toEqual({ id: "b" });
  });

  it("moves right from the last cell of a band to the first of the next, and left the other way", () => {
    expect(move(rows, "c", "ArrowRight")).toEqual({ id: "d" });
    expect(move(rows, "d", "ArrowLeft")).toEqual({ id: "c" });
    expect(move(rows, "d", "ArrowRight")).toEqual({ id: "e" });
  });

  it("moves down and up to the cell whose centre is nearest, in a band of a different length", () => {
    expect(move(rows, "c", "ArrowDown")).toEqual({ id: "d" });
    expect(move(rows, "d", "ArrowDown")).toEqual({ id: "e" });
    expect(move(rows, "f", "ArrowUp")).toEqual({ id: "d" });
    expect(move(rows, "d", "ArrowUp")).toEqual({ id: "b" });
    expect(move(rows, "f", "ArrowDown")).toEqual({ edge: "down" });
  });

  it("says edge at the first and the last band", () => {
    expect(move(rows, "b", "ArrowUp")).toEqual({ edge: "up" });
    expect(move(rows, "e", "ArrowDown")).toEqual({ edge: "down" });
    expect(move(rows, "a", "ArrowLeft")).toEqual({ edge: "up" });
    expect(move(rows, "f", "ArrowRight")).toEqual({ edge: "down" });
  });

  it("treats a band without cells as the end of what is loaded", () => {
    const walled = [{ cells: [cell("a", 0)] }, { cells: [] }, { cells: [cell("z", 0)] }];
    expect(move(walled, "a", "ArrowDown")).toEqual({ edge: "down" });
    expect(move(walled, "z", "ArrowLeft")).toEqual({ edge: "up" });
  });

  it("goes to the first and the last cell with Home and End", () => {
    expect(move(rows, "d", "Home")).toEqual({ id: "a" });
    expect(move(rows, "d", "End")).toEqual({ id: "f" });
  });

  it("answers null for any other key", () => {
    expect(move(rows, "a", "x")).toBeNull();
    expect(move(rows, "a", "Tab")).toBeNull();
    expect(move(rows, "a", "Enter")).toBeNull();
  });

  it("goes about a window down and up with PageDown and PageUp", () => {
    const tall = rows.map((row) => ({ ...row, height: 100 }));
    expect(page(tall, "a", "PageDown", 150)).toEqual({ id: "e" });
    expect(page(tall, "f", "PageUp", 150)).toEqual({ id: "b" });
    expect(page(tall, "a", "PageDown", 10_000)).toEqual({ id: "e" });
    expect(page(tall, "c", "ArrowDown", 150)).toBeNull();
  });

  it("says edge with PageUp at the first band and PageDown at the last", () => {
    const tall = rows.map((row) => ({ ...row, height: 100 }));
    expect(page(tall, "a", "PageUp", 150)).toEqual({ edge: "up" });
    expect(page(tall, "e", "PageDown", 150)).toEqual({ edge: "down" });
  });
});

describe("selectionKey", () => {
  const key = (k: string, mods: Partial<{ shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; altKey: boolean }> = {}) => ({
    key: k,
    shiftKey: false,
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    ...mods,
  });

  it("toggles with x in either case", () => {
    expect(selectionKey(key("x"))).toBe("toggle");
    expect(selectionKey(key("X", { shiftKey: true }))).toBe("toggle");
    expect(selectionKey(key("X"))).toBe("toggle");
  });

  it("toggles with Space whether or not anything is selected, as a click does", () => {
    expect(selectionKey(key(" "), true)).toBe("toggle");
    expect(selectionKey(key(" "), false)).toBe("toggle");
    expect(selectionKey(key(" "))).toBe("toggle");
  });

  it("extends with Shift and a moving key", () => {
    expect(selectionKey(key("ArrowDown", { shiftKey: true }))).toBe("extend");
    expect(selectionKey(key("PageUp", { shiftKey: true }))).toBe("extend");
    expect(selectionKey(key("End", { shiftKey: true }))).toBe("extend");
  });

  it("selects all with Ctrl+A or Cmd+A", () => {
    expect(selectionKey(key("a", { ctrlKey: true }))).toBe("all");
    expect(selectionKey(key("a", { metaKey: true }))).toBe("all");
  });

  it("answers null with Alt and for keys that are not the selection's, Enter among them", () => {
    expect(selectionKey(key("x", { altKey: true }))).toBeNull();
    expect(selectionKey(key("Enter", { shiftKey: true }))).toBeNull();
    expect(selectionKey(key("Enter"))).toBeNull();
    expect(selectionKey(key("ArrowDown"))).toBeNull();
  });
});
