import { describe, expect, it } from "vitest";
import {
  formatAgo, formatBytes, formatDates, formatDay, formatMemory, formatPercent, formatDuration, formatInstant, formatMoment, formatMonth, formatNumber, formatObjects,
  dateLanguage, dateLanguageFor, formatOffset, formatTime, language, t, wallClock,
} from "./index";
import { catalogue as english } from "./en/index";
import { catalogue as pseudo } from "./pseudo";

function placeholders(text: string): string[] {
  return [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]!).sort();
}
function entries(messages: Record<string, Record<string, unknown>>): [string, string][] {
  const out: [string, string][] = [];
  for (const [area, items] of Object.entries(messages)) {
    for (const [name, message] of Object.entries(items)) {
      if (typeof message === "string") out.push([`${area}.${name}`, message]);
      else for (const [form, text] of Object.entries(message as Record<string, string>)) out.push([`${area}.${name}.${form}`, text]);
    }
  }
  return out;
}

describe("t", () => {
  it("writes a message without placeholders", () => {
    expect(t("common.cancel")).toBe("Cancel");
  });
  it("chooses the singular and plural forms by the count", () => {
    expect(t("common.waitSeconds", { count: 1 })).toBe("Too many attempts. Try again in 1 second.");
    expect(t("common.waitSeconds", { count: 2 })).toBe("Too many attempts. Try again in 2 seconds.");
    expect(t("common.photos", { count: 1 })).toBe("1 photo");
  });
  it("writes a large count with grouping", () => {
    expect(t("common.photos", { count: 1234567 })).toBe(`${formatNumber(1234567)} photos`);
    expect(formatNumber(1234567)).not.toBe("1234567");
  });
  it("leaves a placeholder inside a given value alone", () => {
    // `count` is a string here only to reach the replacement; the type allows text in other placeholders.
    const text = t("common.photos", { count: 3 });
    expect(text).toBe("3 photos");
    const odd = (t as unknown as (k: string, v: object) => string)("common.photos", { count: "{count}" });
    expect(odd).toBe("{count} photos");
  });
  it("answers the key itself for a message that does not exist", () => {
    // @ts-expect-error there is no such message
    expect(t("common.nothing")).toBe("common.nothing");
  });
  it("refuses a missing or unknown placeholder at compile time", () => {
    // @ts-expect-error count is needed
    t("common.waitSeconds", {});
    // @ts-expect-error a message without placeholders takes no values
    t("common.cancel", { count: 1 });
    // @ts-expect-error a placeholder that is not in the message
    t("common.photos", { count: 1, other: 2 });
    expect(t("common.cancel")).toBe("Cancel");
  });
});

describe("how long ago", () => {
  it("says it in the largest whole unit, and a minute for less than one or for a time ahead", () => {
    const now = Date.parse("2026-12-10T12:00:00Z");
    expect(formatAgo("2026-12-10T11:59:30Z", now)).toBe("1 minute ago");
    expect(formatAgo("2026-12-10T12:05:00Z", now)).toBe("1 minute ago");
    expect(formatAgo("2026-12-10T11:15:00Z", now)).toBe("45 minutes ago");
    expect(formatAgo("2026-12-10T09:30:00Z", now)).toBe("2 hours ago");
    expect(formatAgo("2026-12-09T11:00:00Z", now)).toBe("yesterday");
    expect(formatAgo("2026-12-06T12:00:00Z", now)).toBe("4 days ago");
    expect(formatAgo("2026-11-26T12:00:00Z", now)).toBe("2 weeks ago");
    expect(formatAgo("2026-09-01T12:00:00Z", now)).toBe("3 months ago");
    expect(formatAgo("2024-06-01T12:00:00Z", now)).toBe("2 years ago");
    expect(formatAgo("not a time", now)).toBe("not a time");
  });
});

describe("date formatters", () => {
  it("reads a wall-clock time as it is written", () => {
    expect(wallClock("2024-03-31T23:30:00")?.toISOString()).toBe("2024-03-31T23:30:00.000Z");
    expect(wallClock("2024-03-31T23:30:00+05:00")?.toISOString()).toBe("2024-03-31T23:30:00.000Z");
    expect(wallClock(undefined)).toBeNull();
  });
  it("keeps 23:30 on the last day of a month in that month whatever the process zone", () => {
    for (const f of [formatObjects.monthFormat, formatObjects.momentFormat, formatObjects.dayFormat, formatObjects.timeFormat]) {
      expect(f.resolvedOptions().timeZone).toBe("UTC");
    }
    expect(language).toBe("en-GB");
    expect(formatMonth("2024-03-31T23:30:00")).toBe("March 2024");
    expect(formatMoment("2024-03-31T23:30:00")).toContain("23:30");
    expect(formatTime("2024-03-31T23:30:00")).toBe("23:30");
    expect(formatDay("2024-03-31T23:30:00")).toContain("31");
  });
  it("writes dates in the reader's own locale of the catalogue's language, and in the catalogue's otherwise", () => {
    expect(dateLanguageFor(["en-US", "en"], "en-GB")).toBe("en-US");
    expect(dateLanguageFor(["fr-FR", "en-AU"], "en-GB")).toBe("en-AU");
    expect(dateLanguageFor(["en", "fr-FR"], "en-GB")).toBe("en-GB");
    expect(dateLanguageFor(["zh-CN"], "en-GB")).toBe("en-GB");
    expect(dateLanguageFor(["en-us-x-nonsense!"], "en-GB")).toBe("en-GB");
    expect(dateLanguageFor(undefined, "en-GB")).toBe("en-GB");
    expect(dateLanguage).toBe("en-GB"); // the tests' reader (`test-setup.ts`)
  });
  it("answers null for text that is not a date", () => {
    for (const f of [formatMonth, formatMoment, formatDay, formatTime]) {
      expect(f("not a date")).toBeNull();
      expect(f("")).toBeNull();
    }
  });
  it("names the dates seen: one day, a range in a month, across months and across years, and months where a day is not known", () => {
    // `formatRange` writes thin or narrow spaces around its dash, by the browser's data.
    const dates = (one: string, other: string) => formatDates(one, other).replace(/\s+/g, " ");
    expect(formatObjects.datesFormat.resolvedOptions().timeZone).toBe("UTC");
    expect(dates("2026-11-08", "2026-11-08")).toBe("8 November 2026");
    expect(dates("2026-11-08", "2026-11-30")).toBe("8 – 30 November 2026");
    expect(dates("2026-11-08", "2026-12-09")).toBe("8 November – 9 December 2026");
    expect(dates("2025-12-28", "2026-01-03")).toBe("28 December 2025 – 3 January 2026");
    // Newest first, as the timeline is, says the same.
    expect(dates("2026-12-09", "2026-11-08")).toBe("8 November – 9 December 2026");
    expect(dates("2026-12", "2026-12-09")).toBe("December 2026");
    expect(dates("2026-11", "2026-12-09")).toBe("November – December 2026");
    expect(dates("not a date", "2026-12-09")).toBe("");
  });
  it("gives back the text of an instant that is not a date", () => {
    expect(formatInstant("not a date")).toBe("not a date");
    expect(formatInstant("2024-03-31T23:30:00Z")).not.toBe("2024-03-31T23:30:00Z");
  });
});

describe("number formatters", () => {
  it("writes durations as minutes and seconds, with hours when there are some", () => {
    expect(formatDuration(24000)).toBe("0:24");
    expect(formatDuration(59 * 60000 + 59000)).toBe("59:59");
    expect(formatDuration(3723000)).toBe("1:02:03");
  });
  it("writes sizes on disk in units of 1000 and memory in units of 1024, with at most one decimal, and shares in percent", () => {
    expect(formatBytes(0)).toBe("0 bytes");
    expect(formatBytes(999)).toBe("999 bytes");
    expect(formatBytes(1500)).toBe("1.5 kB");
    expect(formatBytes(2_340_000)).toBe("2.3 MB");
    expect(formatBytes(5_000_000_000)).toBe("5 GB");
    expect(formatBytes(5_000_000_000_000)).toBe("5 TB");
    expect(formatBytes(5_000_000_000_000_000)).toBe("5,000 TB");
    expect(formatMemory(16 * 1024 ** 3)).toBe("16 GB");
    expect(formatMemory(1536)).toBe("1.5 kB");
    expect(formatPercent(3.5)).toBe("3.5%");
  });
  it("writes zone offsets with a plain minus sign", () => {
    expect(formatOffset(0)).toBe("UTC");
    expect(formatOffset(120)).toBe("UTC+2");
    expect(formatOffset(-180)).toBe("UTC-3");
    expect(formatOffset(-210)).toBe("UTC-3:30");
    expect(formatOffset(345)).toBe("UTC+5:45");
    expect(formatOffset(NaN)).toBe("UTC");
  });
});

describe("the made-up language", () => {
  const en = entries(english.messages as unknown as Record<string, Record<string, unknown>>);
  const made = new Map(entries(pseudo.messages as unknown as Record<string, Record<string, unknown>>));
  it("has every key and placeholder of the English one", () => {
    expect(made.size).toBe(en.length);
    for (const [key, text] of en) {
      expect(made.has(key), key).toBe(true);
      expect(placeholders(made.get(key)!), key).toEqual(placeholders(text));
    }
    expect(pseudo.language).toBe("de-DE");
  });
  it("wraps every string in brackets and makes it at least 40% longer", () => {
    for (const [key, text] of en) {
      const m = made.get(key)!;
      expect(m.startsWith("⟦") && m.endsWith("⟧"), key).toBe(true);
      expect(m.length, key).toBeGreaterThanOrEqual(Math.ceil(text.length * 1.4));
      expect(m.endsWith("~~⟧"), key).toBe(true);
    }
    expect(made.get("common.product")).toBe("⟦fótélá~~~⟧");
  });
});
