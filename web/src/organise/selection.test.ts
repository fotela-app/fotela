import { afterEach, describe, expect, it, vi } from "vitest";
import { createSelection, selectAll, type Scope } from "./selection";

const scope = (over: Partial<Scope> = {}): Scope => ({ key: "a", slug: "family", writer: true, ...over });

afterEach(() => vi.unstubAllGlobals());

describe("the selection", () => {
  it("keeps the order of selection and makes the toggled id the anchor", () => {
    const s = createSelection();
    s.setScope(scope());
    s.toggle("b");
    s.toggle("a");
    s.toggle("c");
    expect(s.ids()).toEqual(["b", "a", "c"]);
    expect(s.anchor()).toBe("c");
    s.toggle("a");
    expect(s.ids()).toEqual(["b", "c"]);
    expect(s.anchor()).toBe("a");
  });

  it("empties itself when the scope has another key and keeps itself when the key is the same", () => {
    const s = createSelection();
    s.setScope(scope());
    s.select(["a", "b"]);
    s.setScope(scope({ album: { id: "x", title: "X" } }));
    expect(s.count()).toBe(2);
    s.setScope(scope({ key: "b" }));
    expect(s.count()).toBe(0);
    expect(s.anchor()).toBeNull();
  });

  it("gives a reader no scope and lets nothing be selected", () => {
    const s = createSelection();
    s.setScope(scope({ writer: false }));
    expect(s.scope()).toBeNull();
    s.toggle("a");
    s.select(["b"]);
    expect(s.count()).toBe(0);
  });

  it("remembers the items it was given", () => {
    const s = createSelection();
    s.setScope(scope());
    s.toggle("a", { id: "a", mime: "image/jpeg", version: "v", thumb: true, name: "a.jpg" });
    expect(s.item("a")?.name).toBe("a.jpg");
  });

  it("selects every id of the scope's collection with selectAll", async () => {
    const s = createSelection();
    s.setScope(scope({ all: { tag: "trip" } }));
    const fetched = vi.fn(async () => new Response(JSON.stringify({ ids: ["x", "y", "z"] })));
    vi.stubGlobal("fetch", fetched);
    await selectAll(s);
    expect(s.ids()).toEqual(["x", "y", "z"]);
    expect(String((fetched.mock.calls[0] as unknown[])[0])).toContain("tag=trip");
  });

  it("does nothing for selectAll without scope.all", async () => {
    const s = createSelection();
    s.setScope(scope());
    const fetched = vi.fn();
    vi.stubGlobal("fetch", fetched);
    await selectAll(s);
    expect(fetched).not.toHaveBeenCalled();
    expect(s.count()).toBe(0);
  });
});
