import { afterEach, describe, expect, it } from "vitest";
import { endAfterDays, localDay, startOfLocalDay, tomorrowDay } from "./ends";

const zone = process.env["TZ"];
const inZone = (name: string) => {
  process.env["TZ"] = name;
};
afterEach(() => {
  if (zone === undefined) delete process.env["TZ"];
  else process.env["TZ"] = zone;
});

describe("the end of a day on the browser's calendar", () => {
  it("can switch the time zone in this runner", () => {
    inZone("America/Los_Angeles");
    expect(new Date(Date.UTC(2027, 0, 14, 8)).getHours()).toBe(0);
  });

  it("starts a chosen day at the browser's midnight", () => {
    inZone("America/Los_Angeles");
    expect(startOfLocalDay("2027-01-14")).toBe("2027-01-14T08:00:00Z");
    inZone("Europe/Berlin");
    expect(startOfLocalDay("2027-01-14")).toBe("2027-01-13T23:00:00Z");
  });

  it("returns nothing for a text that is not a day", () => {
    expect(startOfLocalDay("soon")).toBe("");
  });

  it("counts days from the browser's today", () => {
    const now = Date.parse("2026-12-14T20:00:00Z");
    inZone("America/Los_Angeles");
    expect(endAfterDays(30, now)).toBe("2027-01-14T08:00:00Z");
    inZone("Asia/Tokyo");
    expect(endAfterDays(30, now)).toBe("2027-01-14T15:00:00Z");
  });

  it("counts days across a daylight-saving change", () => {
    inZone("America/Los_Angeles");
    expect(endAfterDays(7, Date.parse("2027-03-10T20:00:00Z"))).toBe("2027-03-18T07:00:00Z");
  });

  it("names today and tomorrow by the browser's calendar late on 31 December", () => {
    inZone("America/Los_Angeles");
    const now = Date.parse("2027-01-01T07:30:00Z");
    expect(localDay(now)).toBe("2026-12-31");
    expect(tomorrowDay(now)).toBe("2027-01-01");
  });
});
