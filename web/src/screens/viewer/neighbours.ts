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
