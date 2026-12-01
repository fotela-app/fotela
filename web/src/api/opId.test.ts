import { describe, expect, it } from "vitest";
import { opId } from "./opId";

describe("opId", () => {
  it("gives 26 characters of the Crockford alphabet, the first of them at most 7", () => {
    for (let i = 0; i < 50; i++) expect(opId()).toMatch(/^[0-7][0-9A-HJKMNP-TV-Z]{25}$/);
  });

  it("gives two different ones in the same millisecond", () => {
    const ids = new Set<string>();
    for (let i = 0; i < 200; i++) ids.add(opId());
    expect(ids.size).toBe(200);
  });

  it("starts with the time, so that a later one sorts after an earlier one", () => {
    const first = opId();
    const later = Date.now() + 5000;
    const real = Date.now;
    Date.now = () => later;
    try {
      expect(opId().slice(0, 10) > first.slice(0, 10)).toBe(true);
    } finally {
      Date.now = real;
    }
  });
});
