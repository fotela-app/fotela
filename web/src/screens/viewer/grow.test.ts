import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { growFrom, shrinkInto } from "./grow";

type Run = { update: () => Promise<void>; finish: () => void };
let runs: Run[] = [];
let less = false;

const named = () => [...document.querySelectorAll<HTMLElement>("img")].filter((one) => one.style.getPropertyValue("view-transition-name") !== "").map((one) => one.id);
const tile = (id: string) => `<a href="#" data-asset="${id}"><img id="tile-${id}"></a>`;
const viewer = `<dialog open><div data-stage><img id="stage"></div></dialog>`;
const pictureOf = (id: string) => document.getElementById(id)!;

beforeEach(() => {
  runs = [];
  less = false;
  vi.stubGlobal("matchMedia", () => ({ matches: less }));
  Object.defineProperty(document, "startViewTransition", {
    configurable: true,
    value: (update: () => Promise<void>) => {
      let finish = () => {};
      const finished = new Promise<void>((resolve) => {
        finish = resolve;
      });
      runs.push({ update, finish });
      return { ready: Promise.resolve(), finished };
    },
  });
  document.body.innerHTML = tile("a") + tile("b");
});
afterEach(() => {
  delete (document as { startViewTransition?: unknown }).startViewTransition;
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("a photo growing out of its tile", () => {
  it("gives one picture at a time the name, the tile's and then the stage's, and none once it is over", async () => {
    expect(growFrom(pictureOf("tile-a"), () => document.body.insertAdjacentHTML("beforeend", viewer))).toBe(true);
    expect(named()).toEqual(["tile-a"]);
    await runs[0]!.update();
    expect(named()).toEqual(["stage"]);
    runs[0]!.finish();
    await vi.waitFor(() => expect(named()).toEqual([]));
  });

  it("shrinks into the tile of the photo last shown", async () => {
    document.body.insertAdjacentHTML("beforeend", viewer);
    pictureOf("tile-b").getBoundingClientRect = () => new DOMRect(0, 100, 50, 50);
    shrinkInto("b", () => {
      document.querySelector("dialog")!.remove();
      document.querySelector<HTMLElement>('[data-asset="b"]')!.focus();
    });
    expect(named()).toEqual(["stage"]);
    await runs[0]!.update();
    expect(named()).toEqual(["tile-b"]);
  });

  it("names no tile that is out of view, nor waits for ever for one that is not there", async () => {
    document.body.insertAdjacentHTML("beforeend", viewer);
    pictureOf("tile-b").getBoundingClientRect = () => new DOMRect(0, 5000, 50, 50);
    shrinkInto("b", () => document.querySelector("dialog")!.remove());
    await runs[0]!.update();
    expect(named()).toEqual([]);
  });

  it("leaves the name of a later one when an earlier one ends", async () => {
    growFrom(pictureOf("tile-a"), () => document.body.insertAdjacentHTML("beforeend", viewer));
    await runs[0]!.update();
    shrinkInto("a", () => {});
    runs[0]!.finish();
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(named()).toEqual(["stage"]);
  });

  it("does nothing itself with less motion, without the browser's transitions, or without a picture", () => {
    const open = vi.fn();
    expect(growFrom(null, open)).toBe(false);
    less = true;
    expect(growFrom(pictureOf("tile-a"), open)).toBe(false);
    less = false;
    delete (document as { startViewTransition?: unknown }).startViewTransition;
    expect(growFrom(pictureOf("tile-a"), open)).toBe(false);
    expect(open).not.toHaveBeenCalled();
    const close = vi.fn();
    shrinkInto("a", close);
    expect(close).toHaveBeenCalledTimes(1);
    expect(named()).toEqual([]);
  });
});
