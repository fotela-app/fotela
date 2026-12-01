import { describe, expect, it } from "vitest";
import paths from "./paths.json";
import { createAppRouter } from "./router";

const snake = (name: string) => name.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`);

describe("the router", () => {
  it("has exactly the addresses that paths.json lists", () => {
    const router = createAppRouter();
    const found = Object.keys(router.routesByPath).map((path) =>
      path.replace(/\$(\w+)/g, (_whole, name: string) => `{${snake(name)}}`),
    );
    expect(new Set(found)).toEqual(new Set(paths));
    expect(found.length).toBe(paths.length);
  });
});
