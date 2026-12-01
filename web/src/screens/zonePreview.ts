// The pure parts of the time-zone screen.

const DAYS_IN_MONTH = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/**
 * "YYYY-MM" to the first and the last day, as the date inputs want them.
 * Computed from the numbers: Date arithmetic would use the viewer's time zone.
 */
export function monthBounds(month: string): [string, string] {
  const [year = 0, mon = 1] = month.split("-").map(Number);
  const leap = mon === 2 && year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  const last = leap ? 29 : (DAYS_IN_MONTH[mon - 1] ?? 31);
  return [`${month}-01`, `${month}-${String(last).padStart(2, "0")}`];
}

export type ZoneValues = { slug: string; zone: string; from: string | null; to: string | null };

/** Whether two sets of values are the same request for the same library. */
export function sameValues(a: ZoneValues, b: ZoneValues): boolean {
  return a.slug === b.slug && a.zone === b.zone && a.from === b.from && a.to === b.to;
}
