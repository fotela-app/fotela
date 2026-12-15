import { catalogue } from "#catalogue";
import type { Messages } from "./en/index";

export const language: string = catalogue.language;

/**
 * The locale dates and times are written in: the reader's first preferred locale in the catalogue's own language (an
 * American reader of the English page sees "November 8, 2026, 5:12 PM"), else the catalogue's. Only the order and the
 * clock change: the words stay the catalogue's (decided by the user on 2026-12-12).
 */
export function dateLanguageFor(preferred: readonly string[] | undefined, catalogueLanguage: string): string {
  const base = (tag: string) => tag.split("-")[0]!.toLowerCase();
  for (const tag of preferred ?? []) {
    if (base(tag) !== base(catalogueLanguage)) continue;
    try {
      const [canonical] = Intl.getCanonicalLocales(tag);
      if (canonical !== undefined && canonical.includes("-")) return canonical;
    } catch {
      // Not a locale: the next one.
    }
  }
  return catalogueLanguage;
}

export const dateLanguage: string = dateLanguageFor(globalThis.navigator?.languages, language);

type Area = keyof Messages & string;
type Plural = { readonly other: string };
type Message = string | Plural;
type Forms<M> = M extends string ? M : M extends Plural ? M[keyof M & string] : never;
type Names<S> = S extends `${string}{${infer N}}${infer Rest}` ? N | Names<Rest> : never;

export type MessageKey = { [A in Area]: `${A}.${keyof Messages[A] & string}` }[Area];
type MessageOf<K extends MessageKey> = K extends `${infer A}.${infer N}`
  ? A extends Area ? N extends keyof Messages[A] ? Messages[A][N] : never : never
  : never;
type Placeholders<K extends MessageKey> =
  | Names<Forms<MessageOf<K>>>
  | (MessageOf<K> extends string ? never : "count");
type Values<P extends string> = { [N in P]: N extends "count" ? number : string | number };
export type ArgsOf<K extends MessageKey> = [Placeholders<K>] extends [never] ? [] : [values: Values<Placeholders<K>>];

const numberFormat = new Intl.NumberFormat(language);
const pluralRules = new Intl.PluralRules(language);
const monthFormat = new Intl.DateTimeFormat(dateLanguage, { month: "long", year: "numeric", timeZone: "UTC" });
const momentFormat = new Intl.DateTimeFormat(dateLanguage, { dateStyle: "long", timeStyle: "short", timeZone: "UTC" });
const dayFormat = new Intl.DateTimeFormat(dateLanguage, { weekday: "long", day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
const timeFormat = new Intl.DateTimeFormat(dateLanguage, { timeStyle: "short", timeZone: "UTC" });
const dayHeadingFormat = new Intl.DateTimeFormat(dateLanguage, { weekday: "short", day: "numeric", month: "short", timeZone: "UTC" });
const dayHeadingYearFormat = new Intl.DateTimeFormat(dateLanguage, { weekday: "short", day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
const shortDayFormat = new Intl.DateTimeFormat(dateLanguage, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
const datesFormat = new Intl.DateTimeFormat(dateLanguage, { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
const instantFormat = new Intl.DateTimeFormat(dateLanguage, { dateStyle: "medium", timeStyle: "short" });
const coordinateFormat = new Intl.NumberFormat(language, { maximumFractionDigits: 5 });
const digitsFormat = new Intl.NumberFormat(language, { useGrouping: false });
const measureFormat = new Intl.NumberFormat(language, { useGrouping: false, maximumFractionDigits: 2 });
const paddedFormat = new Intl.NumberFormat(language, { useGrouping: false, minimumIntegerDigits: 2 });
const byteFormats = [
  // Short, English writes "999 byte".
  new Intl.NumberFormat(language, { style: "unit", unit: "byte", unitDisplay: "long" }),
  new Intl.NumberFormat(language, { style: "unit", unit: "kilobyte", unitDisplay: "short", maximumFractionDigits: 1 }),
  new Intl.NumberFormat(language, { style: "unit", unit: "megabyte", unitDisplay: "short", maximumFractionDigits: 1 }),
  new Intl.NumberFormat(language, { style: "unit", unit: "gigabyte", unitDisplay: "short", maximumFractionDigits: 1 }),
  new Intl.NumberFormat(language, { style: "unit", unit: "terabyte", unitDisplay: "short", maximumFractionDigits: 1 }),
];
const percentFormat = new Intl.NumberFormat(language, { style: "percent", maximumFractionDigits: 1 });
const agoFormat = new Intl.RelativeTimeFormat(language, { numeric: "auto" });
const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;
/** The largest unit that fits once is the one said. */
const AGO_UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * DAY],
  ["month", 30 * DAY],
  ["week", 7 * DAY],
  ["day", DAY],
  ["hour", 60 * MINUTE],
  ["minute", MINUTE],
];

/** The objects the formatters use, so a test can see that they write in UTC. */
export const formatObjects = { monthFormat, momentFormat, dayFormat, shortDayFormat, timeFormat, instantFormat, dayHeadingFormat, dayHeadingYearFormat, datesFormat } as const;

export function t<K extends MessageKey>(key: K, ...args: ArgsOf<K>): string {
  const dot = key.indexOf(".");
  const areaName = key.slice(0, dot);
  const name = key.slice(dot + 1);
  const messages = catalogue.messages as unknown as Record<string, Record<string, Message> | undefined>;
  const area = Object.hasOwn(messages, areaName) ? messages[areaName] : undefined;
  const message = area !== undefined && Object.hasOwn(area, name) ? area[name] : undefined;
  if (message === undefined) return key;
  const values = (args[0] ?? {}) as Record<string, string | number>;
  let text: string;
  if (typeof message === "string") text = message;
  else {
    const count = values["count"];
    const form = typeof count === "number" ? pluralRules.select(count) : "other";
    const forms = message as unknown as Record<string, string | undefined>;
    text = forms[form] ?? message.other;
  }
  return text.replace(/\{(\w+)\}/g, (whole, placeholder: string) => {
    if (!Object.hasOwn(values, placeholder)) return whole;
    const value = values[placeholder];
    return typeof value === "number" ? formatNumber(value) : String(value);
  });
}

export function wallClock(captured: string | undefined): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})/.exec(captured || "");
  return m ? new Date(Date.UTC(+m[1]!, +m[2]! - 1, +m[3]!, +m[4]!, +m[5]!, +m[6]!)) : null;
}

function wall(format: Intl.DateTimeFormat, captured: string): string | null {
  const date = wallClock(captured);
  return date === null || Number.isNaN(date.getTime()) ? null : format.format(date);
}

export const formatMonth = (captured: string): string | null => wall(monthFormat, captured);
export const formatMoment = (captured: string): string | null => wall(momentFormat, captured);
export const formatDay = (captured: string): string | null => wall(dayFormat, captured);
const endDayFormat = new Intl.DateTimeFormat(dateLanguage, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
/** The day an end (an instant) falls on in the browser's own time zone. */
export const formatEndDay = (instant: string): string | null => {
  const ms = Date.parse(instant);
  return Number.isNaN(ms) ? null : endDayFormat.format(new Date(ms));
};
export const formatTime = (captured: string): string | null => wall(timeFormat, captured);
/** The day in short, for a phone's narrow lines: "21 Nov 2026" (en-GB), "Nov 21, 2026" (en-US). */
export const formatShortDay = (captured: string): string | null => wall(shortDayFormat, captured);
export const formatDayHeading = (captured: string, withYear: boolean): string | null => wall(withYear ? dayHeadingYearFormat : dayHeadingFormat, captured);

/**
 * The dates between two, each a day (`YYYY-MM-DD`) or a month (`YYYY-MM`), in either order: "November 8, 2026" for one
 * day, "November 8 – 30, 2026" and "November 8 – December 9, 2026" for a range, as the language writes a range where
 * the browser can (`formatRange`). Where either is only a month, both are months: "November – December 2026". Empty for
 * a text that is not a date.
 */
export function formatDates(one: string, other: string): string {
  const days = one.length === 10 && other.length === 10;
  const [from, to] = [one, other].map((date) => (days ? date : `${date.slice(0, 7)}-01`)).sort() as [string, string];
  const format = days ? datesFormat : monthFormat;
  const start = wallClock(`${from}T00:00:00`);
  const end = wallClock(`${to}T00:00:00`);
  if (start === null || end === null || Number.isNaN(start.getTime()) || Number.isNaN(end.getTime())) return "";
  if (from === to) return format.format(start);
  return typeof format.formatRange === "function" ? format.formatRange(start, end) : `${format.format(start)} – ${format.format(end)}`;
}

export function formatInstant(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : instantFormat.format(date);
}

/** How long ago an instant was, in its largest whole unit: "2 hours ago", "yesterday". Under a minute, or ahead of `now`, is a minute. */
export function formatAgo(iso: string, now: number = Date.now()): string {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return iso;
  const elapsed = now - then;
  const [unit, size] = AGO_UNITS.find(([, size]) => elapsed >= size) ?? ["minute", MINUTE];
  return agoFormat.format(-Math.max(1, Math.floor(elapsed / size)), unit);
}

/** Degrees, to about a metre. */
export function formatCoordinate(degrees: number): string {
  return coordinateFormat.format(degrees);
}

export function formatNumber(n: number): string {
  return numberFormat.format(n);
}

/** A measure read from a file (an ISO, a focal length, an f-number): no grouping, two decimals at most. */
export function formatMeasure(n: number): string {
  return measureFormat.format(n);
}

export function formatDuration(ms: number): string {
  const s = Number.isFinite(ms) ? Math.max(0, Math.round(ms / 1000)) : 0;
  const h = Math.floor(s / 3600);
  const m = Math.floor(s / 60) % 60;
  const rest = s % 60;
  return h
    ? `${digitsFormat.format(h)}:${paddedFormat.format(m)}:${paddedFormat.format(rest)}`
    : `${digitsFormat.format(Math.floor(s / 60))}:${paddedFormat.format(rest)}`;
}

function scaled(n: number, step: number): string {
  let value = Number.isFinite(n) ? Math.max(0, n) : 0;
  let unit = 0;
  while (value >= step && unit < byteFormats.length - 1) {
    value /= step;
    unit += 1;
  }
  return byteFormats[unit]!.format(value);
}

/** A size on disk, in steps of 1000, as disks are sold and file managers show them. */
export function formatBytes(n: number): string {
  return scaled(n, 1000);
}

/** A size in memory, in steps of 1024, as memory is sold and systems show it: 16 GiB is "16 GB". */
export function formatMemory(n: number): string {
  return scaled(n, 1024);
}

/** A share given in percent: 3.5 is "3.5%". */
export function formatPercent(percent: number): string {
  return percentFormat.format(Number.isFinite(percent) ? percent / 100 : 0);
}

export function formatOffset(minutes: number): string {
  if (!Number.isFinite(minutes) || minutes === 0) return "UTC";
  const sign = minutes < 0 ? "-" : "+";
  const total = Math.round(Math.abs(minutes));
  const hours = Math.floor(total / 60);
  const rest = total % 60;
  return rest === 0
    ? `UTC${sign}${formatNumber(hours)}`
    : `UTC${sign}${formatNumber(hours)}:${paddedFormat.format(rest)}`;
}
