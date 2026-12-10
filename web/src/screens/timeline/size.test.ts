import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Each import is a new page: the module reads what the browser kept when it loads.
const load = async () => {
  vi.resetModules();
  return import("./size");
};

beforeEach(() => window.localStorage.clear());
afterEach(() => window.localStorage.clear());

describe("the size of the rows", () => {
  it("is 1 on a first visit, and the size set last after a reload", async () => {
    const first = await load();
    const { result } = renderHook(() => first.useSize());
    expect(result.current).toBe(1);
    act(() => first.setSize(1.4));
    expect(result.current).toBe(1.4);
    const again = await load();
    expect(renderHook(() => again.useSize()).result.current).toBe(1.4);
  });

  it("keeps a size within the slider's range, on its steps, and reads anything else kept as 1", async () => {
    const size = await load();
    size.setSize(9);
    expect(window.localStorage.getItem("fotela.size")).toBe("1.8");
    size.setSize(0.73);
    expect(window.localStorage.getItem("fotela.size")).toBe("0.7");
    window.localStorage.setItem("fotela.size", "large");
    const reloaded = await load();
    expect(renderHook(() => reloaded.useSize()).result.current).toBe(1);
  });

  it("holds for the page when the browser refuses to keep it", async () => {
    const size = await load();
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    const { result } = renderHook(() => size.useSize());
    act(() => size.setSize(1.2));
    expect(result.current).toBe(1.2);
    vi.restoreAllMocks();
  });
});
