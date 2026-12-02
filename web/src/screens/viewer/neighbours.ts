/** The ids next to `assetId` among the loaded `items`; `index` is -1 when it is not among them. */
export function neighbours(
  items: readonly { id: string }[],
  assetId: string,
): { previous?: string; next?: string; index: number } {
  const index = items.findIndex((item) => item.id === assetId);
  const result: { previous?: string; next?: string; index: number } = { index };
  const previous = index > 0 ? items[index - 1] : undefined;
  const next = index >= 0 ? items[index + 1] : undefined;
  if (previous) result.previous = previous.id;
  if (next) result.next = next.id;
  return result;
}

/** The ids before and after `assetId` in the whole dated timeline, as far as is known.
 *  `months` newest first; `items(month)` gives that month's items when loaded, else undefined. */
export function acrossMonths(
  months: readonly { month: string; count: number }[],
  items: (month: string) => readonly { id: string }[] | undefined,
  month: string,
  assetId: string,
): { previous?: string; next?: string; index: number; needs: string[] } {
  const own = items(month) ?? [];
  const inside = neighbours(own, assetId);
  const result: { previous?: string; next?: string; index: number; needs: string[] } = { index: inside.index, needs: [] };
  if (inside.previous !== undefined) result.previous = inside.previous;
  if (inside.next !== undefined) result.next = inside.next;
  const at = months.findIndex((one) => one.month === month);
  if (inside.index < 0 || at < 0) return result;
  if (result.previous === undefined) {
    const newer = months.slice(0, at).findLast((one) => one.count > 0);
    if (newer !== undefined) {
      const last = items(newer.month)?.at(-1);
      if (last !== undefined) result.previous = last.id;
      else if (items(newer.month) === undefined) result.needs.push(newer.month);
    }
  }
  if (result.next === undefined) {
    const older = months.slice(at + 1).find((one) => one.count > 0);
    if (older !== undefined) {
      const first = items(older.month)?.[0];
      if (first !== undefined) result.next = first.id;
      else if (items(older.month) === undefined) result.needs.push(older.month);
    }
  }
  return result;
}
