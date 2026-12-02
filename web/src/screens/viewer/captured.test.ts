import { describe, expect, it } from "vitest";
import { fromInput, toInput } from "./captured";

describe("the capture time in a form", () => {
  it("keeps the seconds of a capture time for the field", () => {
    expect(toInput("2024-03-02T10:30:45")).toBe("2024-03-02T10:30:45");
  });

  it("is empty for an undated asset", () => {
    expect(toInput(undefined)).toBe("");
  });

  it("reads a field value with seconds as it is", () => {
    expect(fromInput("2024-03-02T10:30:45")).toBe("2024-03-02T10:30:45");
  });

  it("adds zero seconds when the browser gave none", () => {
    expect(fromInput("2024-03-02T10:30")).toBe("2024-03-02T10:30:00");
  });

  it("is null for an empty value", () => {
    expect(fromInput("")).toBeNull();
  });

  it("is null for a malformed value", () => {
    expect(fromInput("yesterday")).toBeNull();
    expect(fromInput("2024-02-30T10:30")).toBeNull();
    expect(fromInput("2024-03-02T25:30")).toBeNull();
    expect(fromInput("2024-03-02")).toBeNull();
  });
});
