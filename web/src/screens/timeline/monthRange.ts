import { rangeBetween } from "./range";

/** The months from `a` to `b` inclusive, in the order of `months` (newest first), whichever comes first. */
export function monthsBetween(months: readonly string[], a: string, b: string): string[] {
  const from = months.indexOf(a);
  const to = months.indexOf(b);
  if (from < 0 || to < 0) return [];
  return months.slice(Math.min(from, to), Math.max(from, to) + 1);
}

/** The ids from `from` to `to` inclusive across the given months' items, in timeline order. */
export function idsAcross(
  itemsByMonth: ReadonlyMap<string, readonly { id: string }[]>,
  months: readonly string[],
  from: string,
  to: string,
): string[] {
  const order = months.flatMap((month) => (itemsByMonth.get(month) ?? []).map((item) => item.id));
  return rangeBetween(order, from, to);
}
