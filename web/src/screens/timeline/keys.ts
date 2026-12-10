// Where the focus goes from a tile when a key is pressed, as pure functions over the laid out bands.

/** One band as the keys see it: its cells in order. A band without cells (a month not read yet) is a wall. */
export type KeyRow = { cells: { id: string; x: number; width: number }[] };

/** Where the focus goes: a tile, past the loaded bands (`edge`), or nowhere (`null`: not a key of the grid). */
export type Move = { id: string } | { edge: "up" | "down" } | null;

const centre = (cell: { x: number; width: number }): number => cell.x + cell.width / 2;

/** The cell of `row` whose horizontal centre is nearest `x`; the first of two equally near. */
function nearest(row: KeyRow, x: number): string | undefined {
  let best: { id: string; far: number } | undefined;
  for (const cell of row.cells) {
    const far = Math.abs(centre(cell) - x);
    if (best === undefined || far < best.far) best = { id: cell.id, far };
  }
  return best?.id;
}

/** The move for `key` from the tile `from`. Page keys need the window's height: see `page`. */
export function move(rows: readonly KeyRow[], from: string, key: string): Move {
  if (key === "Home" || key === "End") {
    const cells = rows.flatMap((row) => row.cells);
    const cell = key === "Home" ? cells[0] : cells.at(-1);
    return cell === undefined ? null : { id: cell.id };
  }
  if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(key)) return null;
  const band = rows.findIndex((row) => row.cells.some((cell) => cell.id === from));
  if (band < 0) return null;
  const here = rows[band]!;
  const index = here.cells.findIndex((cell) => cell.id === from);
  const cell = here.cells[index]!;
  if (key === "ArrowLeft" || key === "ArrowRight") {
    const step = key === "ArrowLeft" ? -1 : 1;
    const inside = here.cells[index + step];
    if (inside !== undefined) return { id: inside.id };
    const next = rows[band + step];
    const id = next === undefined ? undefined : step < 0 ? next.cells.at(-1)?.id : next.cells[0]?.id;
    return id === undefined ? { edge: step < 0 ? "up" : "down" } : { id };
  }
  const direction = key === "ArrowUp" ? "up" : "down";
  const next = rows[band + (direction === "up" ? -1 : 1)];
  const id = next === undefined ? undefined : nearest(next, centre(cell));
  return id === undefined ? { edge: direction } : { id };
}

/**
 * PageUp and PageDown: the cell nearest the same x in the band about one `viewport` (px) above or below,
 * going band by band with the heights given; the edge when the loaded bands end first.
 */
export function page(rows: readonly (KeyRow & { height: number })[], from: string, key: string, viewport: number): Move {
  if (key !== "PageUp" && key !== "PageDown") return null;
  const arrow = key === "PageUp" ? "ArrowUp" : "ArrowDown";
  let current = from;
  let travelled = 0;
  let last: Move = null;
  while (travelled < viewport) {
    const band = rows.findIndex((row) => row.cells.some((cell) => cell.id === current));
    if (band < 0) return last;
    const step = move(rows, current, arrow);
    if (step === null) return last;
    if ("edge" in step) return last ?? step;
    travelled += rows[band + (arrow === "ArrowUp" ? -1 : 1)]!.height;
    last = step;
    current = step.id;
  }
  return last;
}

export type SelectionKey = "toggle" | "extend" | "all" | null;

const EXTEND = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"];

/**
 * What a key does to the selection: x (any case) and Space toggle, as a click does (Enter opens, as a double-click
 * does); Shift with an arrow, Home, End, PageUp or PageDown extends; Ctrl/Cmd+A is "all". Anything else, or Alt, is
 * null. `_selecting` is not read: Space toggles whether or not anything is selected.
 */
export function selectionKey(
  event: { key: string; shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; altKey: boolean },
  _selecting?: boolean,
): SelectionKey {
  if (event.altKey) return null;
  const command = event.ctrlKey || event.metaKey;
  if (command) return !event.shiftKey && event.key.toLowerCase() === "a" ? "all" : null;
  if (event.key.toLowerCase() === "x") return "toggle";
  if (event.key === " " && !event.shiftKey) return "toggle";
  if (event.shiftKey && EXTEND.includes(event.key)) return "extend";
  return null;
}
