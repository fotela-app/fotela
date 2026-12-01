import { describe, expect, it } from "vitest";
import { backup, bool, list, mismatch, num, object, str } from "./shapes.ts";
import type { Infer } from "./shapes.ts";

const thing = object({ id: str, "note?": str, tags: list(str), parts: list(object({ name: str, size: num })) });

describe("mismatch", () => {
  it("is null for a value exactly of its shape", () => {
    expect(mismatch(thing, { id: "a", tags: ["x"], parts: [{ name: "n", size: 1 }] })).toBeNull();
  });

  it("says which field is missing", () => {
    expect(mismatch(thing, { tags: [], parts: [] })).toBe("id: missing");
  });

  it("says which field the shape does not know", () => {
    expect(mismatch(thing, { id: "a", tags: [], parts: [], extra: 1 })).toBe("extra: unknown");
  });

  it("says where a value has the wrong type", () => {
    expect(mismatch(thing, { id: 3, tags: [], parts: [] })).toBe("id: expected string, found number");
    expect(mismatch(bool, "yes")).toBe("value: expected boolean, found string");
  });

  it("finds a mismatch inside a list by its position", () => {
    const found = mismatch(thing, { id: "a", tags: [], parts: [{ name: "n", size: 1 }, { name: "m" }] });
    expect(found).toBe("parts[1].size: missing");
    expect(mismatch(thing, { id: "a", tags: ["x", 2], parts: [] })).toBe("tags[1]: expected string, found number");
  });

  it("accepts an optional field that is absent and checks one that is present", () => {
    expect(mismatch(thing, { id: "a", tags: [], parts: [] })).toBeNull();
    expect(mismatch(thing, { id: "a", note: 1, tags: [], parts: [] })).toBe("note: expected string, found number");
  });

  it("refuses something that is not a list or not an object", () => {
    expect(mismatch(thing, { id: "a", tags: "x", parts: [] })).toBe("tags: expected list, found string");
    expect(mismatch(thing, null)).toBe("value: expected object, found null");
  });
});

describe("Infer", () => {
  it("gives optional keys without their question mark", () => {
    const value: Infer<typeof thing> = { id: "a", tags: [], parts: [], note: "n" };
    expect(value.note).toBe("n");
  });
});

describe("the backup shape", () => {
  it("accepts the answer of a server with no folder set", () => {
    expect(mismatch(backup, { supported: true, settable: false, external_libraries: [] })).toBeNull();
  });

  it("accepts a running backup and a last one with problems that name no library", () => {
    const running = { started: "t", step: "files", files_done: 1, files_total: 2, bytes_done: 3, bytes_total: 4 };
    const last = { backup_id: "b", time: "t", complete: false, problems: [{ file: "f", wrong: "missing" }], problem_count: 1, not_covered: ["x"] };
    expect(mismatch(backup, { supported: true, settable: true, external_libraries: ["x"], dir: "/d", password: false, external: true, running, last, failed: { time: "t", message: "m" } })).toBeNull();
  });

  it("refuses a field it does not know", () => {
    expect(mismatch(backup, { supported: true, settable: true, external_libraries: [], more: 1 })).toBe("more: unknown");
  });
});
