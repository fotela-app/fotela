import type { Item } from "../../api/shapes";
import { formatDayHeading } from "../../i18n";
import type { Day } from "./layout";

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

/**
 * A new day whenever the local date differs from the one before (the server keeps each local day in one run,
 * whatever its zones). With `withYear`, the first day of each month in the list names the year.
 * A date that comes again is another day, with a key of its own.
 */
export function groupByDay(items: Item[], withYear: boolean): Day[] {
  const days: Day[] = [];
  const seen = new Map<string, number>();
  let date: string | null = null;
  let month: string | null = null;
  for (const item of items) {
    const captured = item.captured ?? "";
    const today = captured.slice(0, 10);
    const piece = item.aspect === undefined ? { id: item.id, day: today } : { id: item.id, aspect: item.aspect, day: today };
    const last = days.at(-1);
    if (last !== undefined && today === date) {
      last.pieces.push(piece);
      continue;
    }
    const first = captured.slice(0, 7) !== month;
    date = today;
    month = captured.slice(0, 7);
    const times = seen.get(today) ?? 0;
    seen.set(today, times + 1);
    days.push({
      key: times === 0 ? today : `${today}#${times}`,
      label: formatDayHeading(captured, withYear && first),
      pieces: [piece],
    });
  }
  return days;
}
