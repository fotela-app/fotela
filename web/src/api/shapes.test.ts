import { describe, expect, it } from "vitest";
import { backup, bool, jobs, list, mismatch, num, object, orNull, serverState, str } from "./shapes.ts";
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

describe("a value that may be null", () => {
  const folder = object({ problem: orNull(str), "seen?": orNull(bool) });

  it("accepts null and a value of its shape", () => {
    expect(mismatch(folder, { problem: null })).toBeNull();
    expect(mismatch(folder, { problem: "gone", seen: false })).toBeNull();
    expect(mismatch(folder, { problem: null, seen: null })).toBeNull();
  });

  it("is still required, and still of its shape", () => {
    expect(mismatch(folder, {})).toBe("problem: missing");
    expect(mismatch(folder, { problem: 3 })).toBe("problem: expected string, found number");
  });

  it("is not accepted where the shape does not allow it", () => {
    expect(mismatch(object({ name: str }), { name: null })).toBe("name: expected string, found null");
  });

  it("gives the type with null", () => {
    const value: Infer<typeof folder> = { problem: null };
    expect(value.problem).toBeNull();
  });
});

describe("the console's shapes", () => {
  it("accept a server with no helper and a listening setting from a flag", () => {
    const setting = { value: "127.0.0.1:8470", from: "flag", flag: "--port" };
    const state = {
      version: "0.0.1", data_dir: "/d", mode: "plain", lock: "flock", listen: setting, origins: { value: [], from: "default" },
      trust_proxy: { value: [], from: "default" },
      share_listen: { value: null, from: "default" }, share_origins: { value: [], from: "default" }, login: "accounts", helpers: { heif: null, raw: "fotela-raw (included)", video: null, backup: null },
      empty_trash: false, folder_dialog: false, recovery: [], libraries: [{ slug: "s", library_id: "L", name: "n", assets: 1, trashed: 0, blobs: 1, bytes: 9, albums: 0, journal_seq: 3 }],
      uptime_seconds: 5,
      resources: {
        cpu_cores: 4, load_average: null, process_cpu_percent: null, memory_total: 8, memory_available: 2, process_memory: 1,
        disk_total: 100, disk_available: 40, originals_bytes: 9, thumbnails_bytes: null, index_bytes: null,
      },
    };
    expect(mismatch(serverState, state)).toBeNull();
    expect(mismatch(serverState, { ...state, resources: { ...state.resources, load_average: [1.5, 1, 0.25], process_cpu_percent: 3.5 } })).toBeNull();
    expect(mismatch(serverState, { ...state, resources: { ...state.resources, disk_total: null } })).toBe("resources.disk_total: expected number, found null");
  });

  it("hold each kind of job to its own findings", () => {
    const end = { started: "t", finished: "t", ok: false, summary: "s" };
    const scan = { ...end, library: "trips", findings: [{ path: "x:1:a.jpg", reason: "cannot be read" }] };
    expect(mismatch(jobs, { running: { kind: "verify", started: "t", progress: { done: 1, total: 2 } }, last: { scan } })).toBeNull();
    expect(mismatch(jobs, { last: { verify: scan } })).toBe("last.verify.findings[0].library: missing");
    expect(mismatch(jobs, { last: { archive: end } })).toBe("last.archive: unknown");
  });
});
