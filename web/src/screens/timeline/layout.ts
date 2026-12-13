/** One picture to place: its id, width ÷ height once upright when known, and the day it was taken (`YYYY-MM-DD`) when it is dated. */
export type Piece = { id: string; aspect?: number; day?: string };
/**
 * A run of pieces in its own rows; `label` null means no heading (the timelines, where a run is a month or a page). A
 * labelled run is a day of a collection, its heading drawn over the top of its first row. `labelWidth` is the width in
 * px the heading needs for its text; absent, 0: a first row narrower than that is widened to it (its pictures cropped).
 */
export type Day = { key: string; label: string | null; pieces: Piece[]; labelWidth?: number };
export type Options = {
  width: number; // the content width in px
  rowHeight: number; // the target row height
  gap: number; // between tiles, and between rows
  daySpace: number; // the space above the first row of a labelled run, which its heading is drawn over
};
/** Where a piece is drawn; `day` is its piece's. */
export type Cell = {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  day?: string;
};
/** A day's heading, over the top of its first row: `x`, `y` and `width` are that row's; `labelWidth` the room its text needs. */
export type Heading = { key: string; label: string; x: number; y: number; width: number; labelWidth: number };
/** One horizontal band: the heading that starts in it, if any, then one row of tiles. `top` is from the start of the layout. */
export type Band = {
  key: string;
  top: number;
  height: number;
  heading: Heading | null;
  cells: Cell[];
};
export type Layout = { height: number; bands: Band[] };

/**
 * The room around the photos, as in the mockup: 24 px from 600 px (the scrubber's room at the right where there is
 * one), 14 px on a phone. One string per kind, so the toolbar above lines up with the photos under it.
 */
export const GUTTER = "px-3.5 rail:px-6";
export const GUTTER_SCRUBBED = "px-3.5 rail:pl-6 rail:pr-14";

/** The size slider's range: a factor of the width's own row height. The phone (under 600 px) keeps 1. */
export const SIZE = { min: 0.6, max: 1.8, step: 0.1 } as const;

/** A size clamped to the slider's range, in tenths (its steps); anything that is not a number is 1. */
export function sizeOf(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return 1;
  return Math.round(Math.min(SIZE.max, Math.max(SIZE.min, value)) * 10) / 10;
}

/**
 * The options at a width, with the rows `size` times their usual height (120, 160 or 200 px by width). The layout and
 * the estimate of a month not laid out both take the row height from here, so they never disagree.
 */
export function optionsFor(width: number, size = 1): Options {
  // A phone's rows hold two photos of the usual shapes (3:2, 4:3): two of them at this height reach the width.
  const base = width < 600 ? Math.max(80, Math.round(width / 2.6)) : width < 1100 ? 160 : 200;
  const rowHeight = width < 600 ? base : Math.round(base * sizeOf(size));
  return {
    width,
    rowHeight,
    gap: 4,
    daySpace: 12,
  };
}

const aspectOf = (piece: Piece): number => {
  const a = piece.aspect;
  if (typeof a !== "number" || !Number.isFinite(a) || a <= 0) return 1;
  return Math.min(4, Math.max(0.25, a));
};

type Placed = { id: string; aspect: number; day?: string };
const placed = (piece: Piece): Placed => {
  const aspect = aspectOf(piece);
  return piece.day === undefined ? { id: piece.id, aspect } : { id: piece.id, aspect, day: piece.day };
};
type Row = {
  pieces: Placed[];
  height: number;
  full: boolean;
};

/** Greedy rows of one run: a row closes when it reaches the width, the last one may stay short. */
function rowsOf(pieces: Piece[], options: Options): Row[] {
  const { width, rowHeight, gap } = options;
  const rows: Row[] = [];
  let current: Placed[] = [];
  let sum = 0;
  for (const piece of pieces) {
    const aspect = aspectOf(piece);
    // A piece wider than the width on its own is a row by itself: what came before it stays a short row.
    if (current.length && aspect * rowHeight >= width) {
      rows.push({ pieces: current, height: rowHeight, full: false });
      current = [];
      sum = 0;
    }
    current.push(placed(piece));
    sum += aspect;
    if (sum * rowHeight + gap * (current.length - 1) >= width) {
      rows.push({
        pieces: current,
        height: (width - gap * (current.length - 1)) / sum,
        full: true,
      });
      current = [];
      sum = 0;
    }
  }
  if (current.length)
    rows.push({ pieces: current, height: rowHeight, full: false });
  return rows;
}

/** The cells of one row, from the left edge; edges are rounded, not widths. */
function cellsOf(row: Row, y: number, gap: number): Cell[] {
  const height = Math.round(row.height);
  let x = 0;
  return row.pieces.map((p) => {
    const w = p.aspect * row.height;
    const left = Math.round(x);
    const right = Math.round(x + w);
    x += w + gap;
    const cell = { id: p.id, x: left, y, width: right - left, height };
    return p.day === undefined ? cell : { ...cell, day: p.day };
  });
}

/** The width of a row as laid out. */
const widthOf = (row: Row, gap: number): number => row.pieces.reduce((sum, p) => sum + p.aspect * row.height, 0) + gap * (row.pieces.length - 1);

/** A short row narrower than `need` widened to it (at most to `width`): its pictures are drawn wider than they are, cropped. */
function widened(row: Row, need: number, width: number, gap: number): Row {
  const natural = widthOf(row, gap);
  const wanted = Math.min(need, width);
  if (row.full || natural >= wanted) return row;
  const factor = (wanted - gap * (row.pieces.length - 1)) / (natural - gap * (row.pieces.length - 1));
  return { ...row, pieces: row.pieces.map((p) => ({ ...p, aspect: p.aspect * factor })) };
}

/** Each run in rows of its own, one band per row: runs never share a row. */
export function layoutDays(days: Day[], options: Options): Layout {
  const { width, gap, daySpace } = options;
  const bands: Band[] = [];
  let height = 0;
  for (const day of days) {
    const rows = rowsOf(day.pieces, options);
    if (!rows.length) continue;
    const own = day.label === null ? 0 : (day.labelWidth ?? 0);
    rows[0] = widened(rows[0]!, own, width, gap);
    rows.forEach((row, index) => {
      const heading = index === 0 && day.label !== null;
      const y = heading ? daySpace : 0;
      const cells = cellsOf(row, y, gap);
      const end = cells.at(-1)!.x + cells.at(-1)!.width;
      const band: Band = {
        key: `${day.key}/${index}`,
        top: height,
        height: y + Math.round(row.height) + gap,
        heading: heading ? { key: day.key, label: day.label!, x: 0, y, width: end, labelWidth: own } : null,
        cells,
      };
      bands.push(band);
      height += band.height;
    });
  }
  return { height, bands };
}

/**
 * The pieces of a short row carried over and the first row of what follows, as one full row or two: whichever keeps
 * the rows' heights nearest the target (by ratio). Still short when together they do not reach the width.
 */
function joined(carried: Placed[], first: Row, options: Options): Row[] {
  const { width, rowHeight, gap } = options;
  const pieces = [...carried, ...first.pieces];
  const sumOf = (some: Placed[]) => some.reduce((sum, p) => sum + p.aspect, 0);
  const full = (some: Placed[]): Row => ({ pieces: some, height: (width - gap * (some.length - 1)) / sumOf(some), full: true });
  if (sumOf(pieces) * rowHeight + gap * (pieces.length - 1) < width) return [{ pieces, height: rowHeight, full: false }];
  const off = (row: Row) => Math.abs(Math.log(row.height / rowHeight));
  let best: Row[] = [full(pieces)];
  let worst = off(best[0]!);
  for (let split = 1; split < pieces.length; split++) {
    const two = [full(pieces.slice(0, split)), full(pieces.slice(split))];
    const how = Math.max(off(two[0]!), off(two[1]!));
    if (how < worst) {
      best = two;
      worst = how;
    }
  }
  return best;
}

/** One month of the dated timeline laid out: its bands, and the pieces of its short last row given to the next month. */
export type Flowing = { layout: Layout; carried: Piece[] };

/**
 * A month of the dated timeline, its rows flowing on from the month before and into the one after, so that the
 * timeline is one grid: `carried` (the short last row of the month before, when that one is laid out) joins this
 * month's first row, and this month's own short last row is given to the next month unless `last` (the next month is
 * not laid out, or there is none), when it stays short. The rows in between are this month's own, broken as if it
 * stood alone: what the months around it hold changes only its first and last rows.
 */
export function layoutFlowing(key: string, pieces: Piece[], carried: readonly Piece[], last: boolean, options: Options): Flowing {
  const { gap } = options;
  const rows = rowsOf(pieces, options);
  if (carried.length > 0) {
    const first = rows.shift() ?? { pieces: [], height: options.rowHeight, full: false };
    rows.unshift(...joined(carried.map(placed), first, options));
  }
  let given: Piece[] = [];
  if (!last && rows.length > 0 && !rows.at(-1)!.full) given = rows.pop()!.pieces;
  const bands: Band[] = [];
  let height = 0;
  rows.forEach((row, index) => {
    const band: Band = { key: `${key}/${index}`, top: height, height: Math.round(row.height) + gap, heading: null, cells: cellsOf(row, 0, gap) };
    bands.push(band);
    height += band.height;
  });
  return { layout: { height, bands }, carried: given };
}

/** What a month not laid out is taken to hold: pictures 1.4 wide for 1 high. */
const TYPICAL_ASPECT = 1.4;

/**
 * The height of a month that is not loaded yet, from its count of pictures, laid out as the dated timeline lays out a
 * month of typical ones, in one run: its full rows hold as many as reach the width and are stretched to it, its last
 * row stays short.
 */
export function estimateHeight(count: number, options: Options): number {
  if (count <= 0) return 0;
  const { width, rowHeight, gap } = options;
  const across = Math.max(1, Math.ceil((width + gap) / (TYPICAL_ASPECT * rowHeight + gap)));
  const full = Math.round((width - gap * (across - 1)) / (across * TYPICAL_ASPECT));
  const short = count % across > 0 ? rowHeight + gap : 0;
  return Math.floor(count / across) * (full + gap) + short;
}
