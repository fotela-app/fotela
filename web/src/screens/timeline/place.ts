// Where the dated timeline is, as pure functions: the slots of the months, which months to read,
// the anchor that keeps what is on screen still, idleness, and the place written in the address.
import type { Band } from "./layout";

/** The bottom of the top bar, from the top of the window. */
export const BAR = 56;

/** One month in the list: where it starts and how high it is, laid out (`applied`) or estimated. Coordinates are the list's. */
export type Slot = { month: string; top: number; height: number; applied: boolean };

/** One row of the virtualiser: a band of a laid out month, or the whole placeholder of one that is not. */
export type Row = { key: string; month: string; start: number; size: number; band: Band | null };

/** The row the person is looking at, and where its edges are from the top of the window. */
export type Anchor = { key: string; month: string; top: number; bottom: number; placeholder: boolean; id?: string };

/** The place written in the address. */
export type Place = { month?: string; asset?: string };

/** Adds up the heights in order. */
export function slotsOf(entries: readonly { month: string; height: number; applied: boolean }[]): Slot[] {
  let top = 0;
  return entries.map(({ month, height, applied }) => {
    const slot = { month, top, height, applied };
    top += height;
    return slot;
  });
}

/** One row per band of a month that is laid out, one placeholder row for a month that is not. */
export function rowsOf(slots: readonly Slot[], bandsOf: (month: string) => readonly Band[] | undefined): Row[] {
  const rows: Row[] = [];
  for (const slot of slots) {
    const bands = slot.applied ? bandsOf(slot.month) : undefined;
    if (bands === undefined) {
      rows.push({ key: `${slot.month}/placeholder`, month: slot.month, start: slot.top, size: slot.height, band: null });
      continue;
    }
    for (const band of bands) {
      rows.push({ key: `${slot.month}/${band.key}`, month: slot.month, start: slot.top + band.top, size: band.height, band });
    }
  }
  return rows;
}

/** The months whose slot meets two screens above to three below; `scrollY` is in the list's coordinates. */
export function wantedMonths(slots: readonly Slot[], scrollY: number, innerHeight: number): string[] {
  const from = scrollY - 2 * innerHeight;
  const to = scrollY + 3 * innerHeight;
  return slots.filter((slot) => slot.top + slot.height > from && slot.top < to).map((slot) => slot.month);
}

/** The index of the first row whose bottom is below `line` (the rows are in order: by halves); `rows.length` past the end. */
function rowAt(rows: readonly Row[], line: number): number {
  let low = 0;
  let high = rows.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    const row = rows[middle]!;
    if (row.start + row.size > line) high = middle;
    else low = middle + 1;
  }
  return low;
}

/** The first row whose bottom is below the bar (at `top` from the window's top), with its edges from the window's top. */
export function anchorOf(rows: readonly Row[], scrollY: number, top: number): Anchor | null {
  const row = rows[rowAt(rows, scrollY + top)];
  if (row === undefined) return null;
  const anchor: Anchor = {
    key: row.key,
    month: row.month,
    top: row.start - scrollY,
    bottom: row.start + row.size - scrollY,
    placeholder: row.band === null,
  };
  const id = row.band?.cells[0]?.id;
  return id === undefined ? anchor : { ...anchor, id };
}

/**
 * How far to scroll so that the anchor is where it was, with the rows as they are now.
 * The same row if it is still there; else the row that holds the anchor's first picture (the width changed);
 * else, for a placeholder that was replaced, its bottom edge after scrolling up and its top edge otherwise.
 */
export function correction(before: Anchor | null, after: readonly Row[], scrollY: number, up: boolean): number {
  if (before === null) return 0;
  const same = after.find((row) => row.key === before.key);
  if (same !== undefined) return same.start - scrollY - before.top;
  const id = before.id;
  if (id !== undefined) {
    const holding = after.find((row) => row.band?.cells.some((cell) => cell.id === id));
    if (holding !== undefined) return holding.start - scrollY - before.top;
  }
  const month = after.filter((row) => row.month === before.month);
  const first = month[0];
  const last = month.at(-1);
  if (first === undefined || last === undefined) return 0;
  return up ? last.start + last.size - scrollY - before.bottom : first.start - scrollY - before.top;
}

/** The sum of the height differences of the months that were wholly above the bar: what held months change when applied. */
export function heldDelta(slotsBefore: readonly Slot[], slotsAfter: readonly Slot[], scrollY: number, top = BAR): number {
  const line = scrollY + top;
  const after = new Map(slotsAfter.map((slot) => [slot.month, slot]));
  let delta = 0;
  for (const slot of slotsBefore) {
    if (slot.top + slot.height > line) break;
    const now = after.get(slot.month);
    if (now !== undefined) delta += now.height - slot.height;
  }
  return delta;
}

/** Whether a month's slot lies wholly above the bar; `scrollY` is in the list's coordinates. */
export function whollyAbove(slot: Slot, scrollY: number, top = BAR): boolean {
  return slot.top + slot.height <= scrollY + top;
}

/** The month of the anchor row and the first picture below the bar; nothing at the very top. */
export function placeAt(rows: readonly Row[], scrollY: number, top = BAR): Place {
  if (scrollY <= 0) return {};
  const anchor = anchorOf(rows, scrollY, top);
  if (anchor === null) return {};
  const line = scrollY + top;
  const from = rows.findIndex((row) => row.key === anchor.key);
  for (const row of rows.slice(from)) {
    if (row.band === null) return { month: row.month };
    const cell = row.band.cells.find((one) => row.start + one.y + one.height > line);
    if (cell !== undefined) return { month: row.month, asset: cell.id };
  }
  return { month: anchor.month };
}

/** Where the headings of a band are drawn in the list; null for a band without one, or a month not laid out. */
const headingTop = (row: Row): number | null => {
  const first = row.band?.headings[0];
  return first === undefined ? null : row.start + first.y;
};

/**
 * The headings to keep at `line`, the top of the window in the list's coordinates: those of the band where the day
 * (or the short days sharing a row) whose photos are at the line begins, as that band's index in `rows`, and where
 * the next heading starts, which pushes them up as it comes. Days share a row only when each fits in it
 * (`layoutDays`), so none of them goes on below it: the line in a later row is always in a day of its own. Null where no day is: above the first heading, or in a
 * month not laid out. A month not laid out pushes too, from its start.
 */
export function pinnedAt(rows: readonly Row[], line: number): { index: number; next: number } | null {
  const at = rowAt(rows, line);
  if (rows[at]?.band == null) return null;
  let index = at;
  for (; index >= 0; index--) {
    const row = rows[index]!;
    if (row.band === null) return null;
    const top = headingTop(row);
    if (top !== null && top <= line) break;
  }
  if (index < 0) return null;
  for (let after = index + 1; after < rows.length; after++) {
    const row = rows[after]!;
    const top = row.band === null ? row.start : headingTop(row);
    if (top !== null) return { index, next: top };
  }
  return { index, next: Infinity };
}

/** What is at `line`: its day (`YYYY-MM-DD`, from the day's heading) where the month is laid out, else its month. */
export function dateAt(rows: readonly Row[], line: number): string | null {
  const row = rows[Math.min(rowAt(rows, line), rows.length - 1)];
  if (row === undefined) return null;
  const pinned = row.band === null ? null : pinnedAt(rows, line);
  const heading = pinned === null ? undefined : rows[pinned.index]!.band?.headings[0];
  return heading === undefined ? row.month : heading.key.slice(0, 10);
}

/** Where the band holding `asset`, or the month's first band, starts; null while the month is not laid out. */
export function bandTop(rows: readonly Row[], month: string, asset?: string): number | null {
  const own = rows.filter((row) => row.month === month);
  if (own.length === 0 || own[0]!.band === null) return null;
  const holding = asset === undefined ? undefined : own.find((row) => row.band?.cells.some((cell) => cell.id === asset));
  return (holding ?? own[0]!).start;
}

/** Where a picture's tile is in the list, if its month is laid out. */
export function tileBox(rows: readonly Row[], id: string): { top: number; bottom: number } | null {
  for (const row of rows) {
    const cell = row.band?.cells.find((one) => one.id === id);
    if (cell !== undefined) return { top: row.start + cell.y, bottom: row.start + cell.y + cell.height };
  }
  return null;
}

/** The month to show for one asked for: itself, else the nearest older one in the list (newest first), else the oldest. */
export function monthToShow(months: readonly string[], wanted: string): string | undefined {
  if (months.includes(wanted)) return wanted;
  return months.find((month) => month < wanted) ?? months.at(-1);
}

const MONTH = /^\d{4}-(0[1-9]|1[0-2])$/;
const ASSET = /^[0-9A-Za-z]{1,64}$/;

/** The place of an address's search, keeping only what is well formed. */
export function parsePlace(search: Record<string, unknown>): Place {
  const place: Place = {};
  const month = search["month"];
  const asset = search["asset"];
  if (typeof month === "string" && MONTH.test(month)) place.month = month;
  if (typeof asset === "string" && ASSET.test(asset)) place.asset = asset;
  return place;
}

type Timers = {
  set: (run: () => void, ms: number) => ReturnType<typeof setTimeout>;
  clear: (timer: ReturnType<typeof setTimeout>) => void;
};
const realTimers: Timers = {
  set: (run, ms) => setTimeout(run, ms),
  clear: (timer) => clearTimeout(timer),
};

export type Idle = {
  scrolled(): void;
  touchStart(): void;
  touchEnd(): void;
  isIdle(): boolean;
  stop(): void;
};

/** Idle when no scroll event came for `delay` ms and no finger is down; `onIdle` is called each time it becomes so. */
export function idleTracker(onIdle: () => void, delay = 150, timers: Timers = realTimers): Idle {
  let idle = true;
  let touching = false;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const stopTimer = () => {
    if (timer !== null) timers.clear(timer);
    timer = null;
  };
  const restart = () => {
    stopTimer();
    if (touching) return;
    timer = timers.set(() => {
      timer = null;
      idle = true;
      onIdle();
    }, delay);
  };
  return {
    scrolled() {
      idle = false;
      restart();
    },
    touchStart() {
      touching = true;
      idle = false;
      stopTimer();
    },
    touchEnd() {
      touching = false;
      restart();
    },
    isIdle: () => idle,
    stop: stopTimer,
  };
}

export type AddressWriter = { poke(): void; stop(): void };

/**
 * Writes the place when poked while idle, at most once every `interval` ms (Safari refuses more than
 * 100 replaceState in 10 s): a poke too soon after a write is kept for when the interval is over.
 * `write` says whether it wrote: a place already in the address is not written, and does not count.
 */
export function addressWriter(
  place: () => Place | null,
  idle: () => boolean,
  write: (place: Place) => boolean,
  interval = 1000,
  now: () => number = Date.now,
  timers: Timers = realTimers,
): AddressWriter {
  let last = -Infinity;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const attempt = () => {
    timer = null;
    if (!idle()) return;
    const wait = last + interval - now();
    if (wait > 0) {
      timer = timers.set(attempt, wait);
      return;
    }
    const found = place();
    if (found !== null && write(found)) last = now();
  };
  return {
    poke() {
      if (timer === null) attempt();
    },
    stop() {
      if (timer !== null) timers.clear(timer);
      timer = null;
    },
  };
}
