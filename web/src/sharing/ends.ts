/** The browser's calendar day of an instant, `YYYY-MM-DD`. */
export function localDay(ms: number): string {
  const date = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** The browser's midnight that starts `day` (`YYYY-MM-DD`), written as the server reads a time; "" for any other text. */
export function startOfLocalDay(day: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
  if (m === null) return "";
  const date = new Date(+m[1]!, +m[2]! - 1, +m[3]!);
  if (Number.isNaN(date.getTime())) return "";
  return date.toISOString().replace(".000Z", "Z");
}

/** The end of a choice "in `days` days": the browser's midnight that starts the day `days + 1` days after today. */
export function endAfterDays(days: number, now: number = Date.now()): string {
  const today = new Date(now);
  const end = new Date(today.getFullYear(), today.getMonth(), today.getDate() + days + 1);
  return startOfLocalDay(localDay(end.getTime()));
}

/** Tomorrow's day in the browser's calendar, for a date input's `min`. */
export function tomorrowDay(now: number = Date.now()): string {
  const today = new Date(now);
  return localDay(new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1).getTime());
}
