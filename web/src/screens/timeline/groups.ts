import type { Item } from "../../api/shapes";

/** `key` stays the same when groups of other months come or go around it. */
export type Group = { key: string; month: string | null; items: Item[] };

// These are names of formats, the same in every language.
const TYPE_LABELS: Record<string, string> = {
  "image/heic": "HEIC",
  "image/heif": "HEIF",
  "image/avif": "AVIF",
  "image/x-adobe-dng": "DNG",
  "image/jpeg": "JPEG",
  "image/png": "PNG",
  "image/gif": "GIF",
  "image/webp": "WebP",
};

/** The name of the item's format; a video gives null, for the caller to write. */
export function typeLabel(item: Item): string | null {
  if (item.mime.startsWith("video/")) return null;
  return Object.hasOwn(TYPE_LABELS, item.mime) ? TYPE_LABELS[item.mime]! : item.mime;
}

const monthOf = (item: Item): string | null => {
  const month = (item.captured ?? "").slice(0, 7);
  return /^\d{4}-\d{2}$/.test(month) ? month : null;
};

/** A new group whenever the month differs from the one before; undated items are one group. */
export function groupByMonth(items: Item[], undated: boolean): Group[] {
  if (undated) return items.length ? [{ key: "undated", month: null, items }] : [];
  const groups: Group[] = [];
  const seen = new Map<string | null, number>();
  for (const item of items) {
    const month = monthOf(item);
    const last = groups.at(-1);
    if (last && last.month === month) last.items.push(item);
    else {
      const times = seen.get(month) ?? 0;
      seen.set(month, times + 1);
      groups.push({ key: `${month ?? "unknown"}/${times}`, month, items: [item] });
    }
  }
  return groups;
}
