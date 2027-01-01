import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { lib, member, openAt } from "./console/world.test-helper";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the page of duplicates", () => {
  it.each(["/duplicates/family", "/duplicates/family?list=shots", "/duplicates/family/kept"])("a reader has no page of duplicates: %s", async (path) => {
    const { reads } = openAt(path, { "GET /api/v1/libraries": { body: { libraries: [{ ...lib("family"), level: "reader" }] } } }, { account: member });
    expect(await screen.findByRole("heading", { name: "There is nothing at this address." })).toBeTruthy();
    expect(Object.keys(reads).filter((url) => url.includes("/similar"))).toEqual([]);
  });
});
