/** One picture to place: its id, and width ÷ height once upright when known. */
export type Piece = { id: string; aspect?: number };
/** A run of pieces under one heading; `label` null means no heading (the undated timeline). */
/** `labelWidth` is the width in px the heading's text needs; absent, 0. */
export type Day = { key: string; label: string | null; pieces: Piece[]; labelWidth?: number };
export type Options = {
  width: number; // the content width in px
  rowHeight: number; // the target row height
  gap: number; // between tiles, and between rows
  headingHeight: number; // the height of a heading line above the first row of a day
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
export type Heading = { key: string; label: string; x: number; width: number };
/** One horizontal band: the headings that start in it, then one row of tiles. `top` is from the start of the layout. */
export type Band = {
  key: string;
  top: number;
  height: number;
  headings: Heading[];
  cells: Cell[];
};
export type Layout = { height: number; bands: Band[] };

export function optionsFor(width: number): Options {
  const rowHeight = width < 600 ? 120 : width < 1100 ? 160 : 200;
  return {
    width,
    rowHeight,
    gap: 3,
    headingHeight: 44,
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

export function layoutDays(days: Day[], options: Options): Layout {
  const { width, rowHeight, gap, headingHeight, shareRows, dayGap } = options;
  const bands: Band[] = [];
  let height = 0;
  // Whether the last band was made by a short day with a heading, so that others may join it.
  let shareable = false;
  // The text widths of the headings of the last band, in order.
  let labelWidths: number[] = [];
  const push = (band: Omit<Band, "top">) => {
    bands.push({ ...band, top: height });
    height += band.height;
  };

  for (const day of days) {
    const rows = rowsOf(day.pieces, options);
    if (!rows.length) continue;
    const first = rows[0]!;
    const short = rows.length === 1 && !first.full;

    if (shareRows && short && shareable && day.label !== null) {
      const band = bands.at(-1)!;
      const end = Math.max(...band.cells.map((c) => c.x + c.width));
      const x = end + dayGap;
      const dayWidth =
        first.pieces.reduce((s, p) => s + p.aspect * rowHeight, 0) +
        gap * (first.pieces.length - 1);
      const own = day.labelWidth ?? 0;
      const previous = band.headings.at(-1)!;
      // Both headings must fit: the one before in the room up to this day, this one in the room to the band's end.
      if (x + dayWidth <= width && x - dayGap - previous.x >= labelWidths.at(-1)! && width - x >= own) {
        previous.width = x - dayGap - previous.x;
        labelWidths.push(own);
        band.cells.push(...cellsOf(first, x, headingHeight, gap));
        band.headings.push({
          key: day.key,
          label: day.label,
          x,
          width: width - x,
        });
        continue;
      }
    }

    const rounded = (r: Row) => Math.round(r.height);
    rows.forEach((row, index) => {
      const heading = index === 0 && day.label !== null;
      const y = heading ? headingHeight : 0;
      const cells = cellsOf(row, 0, y, gap);
      const headings: Heading[] = heading
        ? [{ key: day.key, label: day.label!, x: 0, width }]
        : [];
      push({
        key: `${day.key}/${index}`,
        height: y + rounded(row) + gap,
        headings,
        cells,
      });
    });
    shareable = short && day.label !== null;
    labelWidths = [day.labelWidth ?? 0];
  }
  return { height, bands };
}

/** The height of a month that is not loaded yet, from its count of pictures. */
export function estimateHeight(count: number, options: Options): number {
  if (count <= 0) return 0;
  const rows = Math.ceil((count * 1.4 * options.rowHeight) / options.width);
  const days = Math.min(count, Math.max(1, Math.ceil(count / 12)));
  return (
    rows * (options.rowHeight + options.gap) + days * options.headingHeight
  );
}
