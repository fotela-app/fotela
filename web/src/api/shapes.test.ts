import { describe, expect, it } from "vitest";
import {
  access, backup, bool, collectAnswer, collectLink, deviceCode, devices, movedAssets, oneCollectLink, waiting, family, groups, invitation, jobs, joinLook, list, madeInvitation, mismatch, namedPeople, oneMember, num, object, oneGroup, oneInvitation, orNull, resetLink, serverState, signInStart, signInWaited, str,
} from "./shapes.ts";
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
      empty_trash: false, folder_dialog: false, fixed: [], recovery: [], libraries: [{ slug: "s", library_id: "L", name: "n", assets: 1, trashed: 0, blobs: 1, bytes: 9, albums: 0, journal_seq: 3 }],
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

const fullInvitation = {
  link_id: "I1", name: "Anna", role: "member", created: "2026-12-01T10:00:00Z", ends: "2026-12-08T10:00:00Z", state: "live",
  grants: [{ library: "family", level: "reader" }], groups: [{ group_id: "G1", name: "Cousins" }], own_library: true,
  account_ends: "2027-01-01T00:00:00Z", relation: { kind: "child", of: "M1" },
};
const bareInvitation = {
  link_id: "I1", name: "Anna", role: "member", created: "2026-12-01T10:00:00Z", state: "live", grants: [], groups: [], own_library: false,
};

describe("the shapes of family and friends", () => {
  it("accepts an invitation with every optional field present and with every one absent", () => {
    expect(mismatch(invitation, fullInvitation)).toBeNull();
    expect(mismatch(invitation, bareInvitation)).toBeNull();
  });

  it("accepts the answer that makes an invitation, and the one that reads it, with and without the optional token", () => {
    expect(mismatch(madeInvitation, { invitation: fullInvitation, token: "tok" })).toBeNull();
    expect(mismatch(madeInvitation, { invitation: bareInvitation, token: "tok" })).toBeNull();
    expect(mismatch(oneInvitation, { invitation: fullInvitation, token: "tok" })).toBeNull();
    expect(mismatch(oneInvitation, { invitation: bareInvitation })).toBeNull();
  });

  it("accepts a reset link", () => {
    expect(mismatch(resetLink, { token: "tok", ends: "2026-12-02T10:00:00Z" })).toBeNull();
    expect(mismatch(resetLink, { token: "tok" })).toBe("ends: missing");
  });

  it("accepts the family with every optional field present and with every one absent", () => {
    expect(
      mismatch(family, {
        me: "M1",
        members: [{ member_id: "M1", name: "Anna", has_account: true, account_id: "A1", gender: "female", memorial: false, relation: "parent", rename_self: true, has_picture: true }],
        relations: [{ kind: "parent", a: "M1", b: "M2" }],
      }),
    ).toBeNull();
    expect(mismatch(family, { members: [{ member_id: "M2", name: "Ben", has_account: false, memorial: true, rename_self: false, has_picture: false }], relations: [] })).toBeNull();
  });

  it("accepts a named person with and without the family member it is linked to", () => {
    const person = { person_id: "P1", name: "Anna", faces: 3 };
    expect(mismatch(namedPeople, { people: [person], more: false })).toBeNull();
    expect(mismatch(namedPeople, { people: [{ ...person, member: { member_id: "M1", name: "Anna", has_account: true, relation: "parent", gender: "female" } }], more: false })).toBeNull();
    expect(mismatch(namedPeople, { people: [{ ...person, member: { member_id: "M1", name: "Anna", has_account: false } }], more: false })).toBeNull();
    expect(mismatch(namedPeople, { people: [{ ...person, member: { member_id: "M1" } }], more: false })).not.toBeNull();
  });

  it("accepts the answer that makes or changes a member", () => {
    const member = { member_id: "M1", name: "Anna", has_account: false, memorial: false, rename_self: false, has_picture: false };
    expect(mismatch(oneMember, { member })).toBeNull();
    expect(mismatch(oneMember, { member: { member_id: "M1" } })).not.toBeNull();
  });

  it("accepts the groups with members and with none", () => {
    expect(mismatch(groups, { groups: [{ group_id: "G1", name: "Cousins", members: [{ account_id: "A1", name: "Anna" }] }] })).toBeNull();
    expect(mismatch(groups, { groups: [{ group_id: "G2", name: "Empty", members: [] }] })).toBeNull();
  });

  it("accepts who has a library by a grant of their own, with both lists filled and both empty", () => {
    expect(
      mismatch(access, {
        accounts: [{ account_id: "A1", name: "Anna", level: "owner" }],
        groups: [{ group_id: "G1", name: "Cousins", level: "reader" }],
      }),
    ).toBeNull();
    expect(mismatch(access, { accounts: [], groups: [] })).toBeNull();
  });

  it("accepts one group as it is made or changed", () => {
    expect(mismatch(oneGroup, { group: { group_id: "G1", name: "Cousins", members: [{ account_id: "A1", name: "Anna" }] } })).toBeNull();
  });

  it("accepts the name an invitation carries", () => {
    expect(mismatch(joinLook, { name: "Anna" })).toBeNull();
  });

  const link = { link_id: "L1", album_id: "AL1", on: true, review: false, guests_see: true, changed: "2026-12-14T10:00:00Z", files: 3 };

  it("accepts a collect link with an end and one that never ends", () => {
    expect(mismatch(collectLink, link)).toBeNull();
    expect(mismatch(collectLink, { ...link, ends: "2027-01-01T00:00:00Z" })).toBeNull();
    expect(mismatch(collectLink, { link_id: "L1" })).not.toBeNull();
  });

  it("accepts the collect answer with and without a share origin", () => {
    expect(mismatch(collectAnswer, { link, token: "tok" })).toBeNull();
    expect(mismatch(collectAnswer, { link, token: "tok", share_origin: "https://share.example" })).toBeNull();
    expect(mismatch(collectAnswer, { link })).not.toBeNull();
    expect(mismatch(oneCollectLink, { link })).toBeNull();
  });

  it("accepts the waiting files and the ids that moved", () => {
    expect(mismatch(waiting, { assets: [{ id: "a1", version: "v1", guest_name: "Anna", added: "2026-12-14T10:00:00Z" }] })).toBeNull();
    expect(mismatch(waiting, { assets: [] })).toBeNull();
    expect(mismatch(waiting, { assets: [{ id: "a1" }] })).not.toBeNull();
    expect(mismatch(movedAssets, { assets: ["a1", "a2"] })).toBeNull();
  });
});

describe("the device shapes", () => {
  it("accepts a device that logged in with its password, one a code added, and the answer that makes a code", () => {
    const phone = { device_id: "d", name: "Anna's iPhone", created: "2026-12-21T10:00:00Z" };
    expect(mismatch(devices, { devices: [phone, { ...phone, last_used: "2026-12-21T10:05:00Z", by: "code" }] })).toBeNull();
    expect(mismatch(deviceCode, { code: `pc1_${"a".repeat(64)}`, origin: "https://photos.example", ends: "2026-12-21T10:05:00Z" })).toBeNull();
    expect(mismatch(deviceCode, { code: "pc1_", ends: "2026-12-21T10:05:00Z" })).not.toBeNull();
  });
});

describe("the sign-in shapes", () => {
  it("accepts the start, the waiting and the signed-in answers of the contract", () => {
    expect(mismatch(signInStart, { code: `si1_${"a".repeat(64)}`, secret: "b".repeat(64), number: 47, ends: "2026-12-15T10:00:00Z" })).toBeNull();
    expect(mismatch(signInWaited, { state: "waiting" })).toBeNull();
    expect(mismatch(signInWaited, { account: { account_id: "a", login: "l", name: "n", role: "member" } })).toBeNull();
  });
});
