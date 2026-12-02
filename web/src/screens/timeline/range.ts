/** The ids from `from` to `to` inclusive in `order`, in order whichever comes first; [to] when `from` is null or not in `order`. */
export function rangeBetween(order: readonly string[], from: string | null, to: string): string[] {
  const a = from === null ? -1 : order.indexOf(from);
  const b = order.indexOf(to);
  if (a < 0 || b < 0) return [to];
  return order.slice(Math.min(a, b), Math.max(a, b) + 1);
}
