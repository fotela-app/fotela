/** One picture to place: its id, and width ÷ height once upright when known. */
export type Piece = { id: string; aspect?: number };
/** A run of pieces under one heading; `label` null means no heading (the undated timeline). */
/** `labelWidth` is the width in px the heading needs (its text, and a writer's check); absent, 0. The heading is drawn
 *  over the top of the day's first row, so a first row narrower than that is widened to it (its pictures cropped). */
export type Day = { key: string; label: string | null; pieces: Piece[]; labelWidth?: number };
export type Options = {
  width: number; // the content width in px
  rowHeight: number; // the target row height
  gap: number; // between tiles, and between rows
  daySpace: number; // the space above the first row of a day, which its heading is drawn over
  shareRows: boolean; // whether short days may share a row
  dayGap: number; // horizontal space between two days sharing a row
};
export type Cell = {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
};
/** A day's heading, over the top of its first row: `x`, `y` and `width` are that row's; `labelWidth` the room its text needs. */
export type Heading = { key: string; label: string; x: number; y: number; width: number; labelWidth: number };
/** One horizontal band: the headings that start in it, then one row of tiles. `top` is from the start of the layout. */
export type Band = {
  key: string;
  top: number;
  height: number;
  headings: Heading[];
  cells: Cell[];
};
export type Layout = { height: number; bands: Band[] };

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
  const base = width < 600 ? 120 : width < 1100 ? 160 : 200;
  const rowHeight = width < 600 ? base : Math.round(base * sizeOf(size));
  return {
    width,
    rowHeight,
    gap: 4,
    daySpace: 12,
    shareRows: width >= 1100,
    dayGap: 24,
  };
}

const aspectOf = (piece: Piece): number => {
  const a = piece.aspect;
  if (typeof a !== "number" || !Number.isFinite(a) || a <= 0) return 1;
  return Math.min(4, Math.max(0.25, a));
};

type Row = {
  pieces: { id: string; aspect: number }[];
  height: number;
  full: boolean;
};

/** Greedy rows of one day: a row closes when it reaches the width, the last one may stay short. */
function rowsOf(pieces: Piece[], options: Options): Row[] {
  const { width, rowHeight, gap } = options;
  const rows: Row[] = [];
  let current: { id: string; aspect: number }[] = [];
  let sum = 0;
  for (const piece of pieces) {
    const aspect = aspectOf(piece);
    // A piece wider than the width on its own is a row by itself: what came before it stays a short row.
    if (current.length && aspect * rowHeight >= width) {
      rows.push({ pieces: current, height: rowHeight, full: false });
      current = [];
      sum = 0;
    }
    current.push({ id: piece.id, aspect });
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

/** The cells of one row, starting at `x0`; edges are rounded, not widths. */
function cellsOf(row: Row, x0: number, y: number, gap: number): Cell[] {
  const height = Math.round(row.height);
  let x = x0;
  return row.pieces.map((p) => {
    const w = p.aspect * row.height;
    const left = Math.round(x);
    const right = Math.round(x + w);
    x += w + gap;
    return { id: p.id, x: left, y, width: right - left, height };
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

export function layoutDays(days: Day[], options: Options): Layout {
  const { width, gap, daySpace, shareRows, dayGap } = options;
  const bands: Band[] = [];
  let height = 0;
  // Whether the last band was made by a short day with a heading, so that others may join it.
  let shareable = false;
  const push = (band: Omit<Band, "top">) => {
    bands.push({ ...band, top: height });
    height += band.height;
  };

  for (const day of days) {
    const rows = rowsOf(day.pieces, options);
    if (!rows.length) continue;
    const own = day.label === null ? 0 : (day.labelWidth ?? 0);
    rows[0] = widened(rows[0]!, own, width, gap);
    const first = rows[0]!;
    const short = rows.length === 1 && !first.full;

    if (shareRows && short && shareable && day.label !== null) {
      const band = bands.at(-1)!;
      const end = Math.max(...band.cells.map((c) => c.x + c.width));
      const x = end + dayGap;
      const dayWidth = widthOf(first, gap);
      // Each heading is over its own day, which is at least as wide as it needs: the day only has to fit.
      if (x + dayWidth <= width) {
        const cells = cellsOf(first, x, daySpace, gap);
        band.cells.push(...cells);
        band.headings.push({ key: day.key, label: day.label, x, y: daySpace, width: cells.at(-1)!.x + cells.at(-1)!.width - x, labelWidth: own });
        continue;
      }
    }

    const rounded = (r: Row) => Math.round(r.height);
    rows.forEach((row, index) => {
      const heading = index === 0 && day.label !== null;
      const y = heading ? daySpace : 0;
      const cells = cellsOf(row, 0, y, gap);
      const headings: Heading[] = heading
        ? [{ key: day.key, label: day.label!, x: 0, y, width: cells.at(-1)!.x + cells.at(-1)!.width, labelWidth: own }]
        : [];
      push({
        key: `${day.key}/${index}`,
        height: y + rounded(row) + gap,
        headings,
        cells,
      });
    });
    shareable = short && day.label !== null;
  }
  return { height, bands };
}

/** What a month not laid out is taken to hold: pictures 1.4 wide for 1 high, a day for every 12 of them. */
const TYPICAL_ASPECT = 1.4;
const TYPICAL_DAY = 12;

/**
 * The height of a month that is not loaded yet, from its count of pictures, laid out as `layoutDays` would lay out
 * typical ones: each day's full rows hold as many as reach the width and are stretched to it, its last row stays short.
 */
export function estimateHeight(count: number, options: Options): number {
  if (count <= 0) return 0;
  const { width, rowHeight, gap, daySpace } = options;
  const days = Math.min(count, Math.max(1, Math.ceil(count / TYPICAL_DAY)));
  const perDay = Math.max(1, Math.round(count / days));
  const across = Math.max(1, Math.ceil((width + gap) / (TYPICAL_ASPECT * rowHeight + gap)));
  const full = Math.round((width - gap * (across - 1)) / (across * TYPICAL_ASPECT));
  const short = perDay % across > 0 ? rowHeight + gap : 0;
  return days * (daySpace + Math.floor(perDay / across) * (full + gap) + short);
}
