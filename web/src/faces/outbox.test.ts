import { describe, expect, it } from "vitest";
import { ApiError } from "../api/client";
import { recordsOf, undoOf, type FaceRecord } from "./answers";
import { createOutbox } from "./outbox";

const face = { asset: "A1", box: [100, 200, 300, 400] };
const ULID = /^[0-9A-HJKMNP-TV-Z]{26}$/;

/** A server that answers each send with the next of `answers` (then 200), and remembers what came. */
function server(answers: (number | "network")[] = []) {
  const got: { slug: string; record: FaceRecord }[] = [];
  const waits: number[] = [];
  const outbox = createOutbox({
    send: async (slug, record) => {
      got.push({ slug, record });
      const next = answers.shift();
      if (next === "network") throw new ApiError("offline", "network");
      if (next !== undefined && next !== 200) throw new ApiError(`refused ${next}`, "answer", next);
      return { seq: got.length, op_id: record.op_id, duplicate: false };
    },
    sleep: async (ms) => {
      waits.push(ms);
    },
  });
  const drained: string[][] = [];
  outbox.onDrained((slugs) => drained.push(slugs));
  const settle = async () => {
    for (let i = 0; i < 50; i++) await Promise.resolve();
  };
  return { outbox, got, waits, drained, settle };
}

describe("an answer's records", () => {
  it("make a new person before giving it the group's faces, each with its own op_id", () => {
    const records = recordsOf({ verdict: "name", person_id: "P", name: "Mum", created: true, faces: [face, face] });
    expect(records.map((one) => one.op)).toEqual(["person.create", "face.assign"]);
    expect(records[0]!.args).toEqual({ person_id: "P", name: "Mum" });
    expect(records[1]!.args).toEqual({ person_id: "P", faces: [face, face] });
    expect(records[0]!.op_id).toMatch(ULID);
    expect(records[0]!.op_id).not.toBe(records[1]!.op_id);
  });

  it("give faces to a person who exists without making one", () => {
    expect(recordsOf({ verdict: "name", person_id: "P", name: "Mum", created: false, faces: [face] }).map((one) => one.op)).toEqual(["face.assign"]);
  });

  it("are taken back by clearing the decision, unignoring, unskipping, or removing the person the answer made", () => {
    expect(undoOf({ verdict: "yes", person_id: "P", faces: [face] })).toMatchObject([{ op: "face.clear", args: { person_id: "P", faces: [face] } }]);
    expect(undoOf({ verdict: "no", person_id: "P", faces: [face] })).toMatchObject([{ op: "face.clear", args: { person_id: "P", faces: [face] } }]);
    expect(undoOf({ verdict: "notFace", faces: [face] })).toMatchObject([{ op: "face.ignore", args: { faces: [face], value: false } }]);
    expect(undoOf({ verdict: "name", person_id: "P", name: "Mum", created: true, faces: [face] }).map((one) => one.op)).toEqual(["face.clear", "person.delete"]);
    expect(recordsOf({ verdict: "skip", faces: [face] })).toMatchObject([{ op: "face.skip", args: { faces: [face], value: true } }]);
    expect(undoOf({ verdict: "skip", faces: [face] })).toMatchObject([{ op: "face.skip", args: { faces: [face], value: false } }]);
  });

  it("given to a skipped question ended its skip, so that taking them back skips it again", () => {
    const back = undoOf({ verdict: "yes", person_id: "P", faces: [face] }, true);
    expect(back.map((one) => [one.op, one.args])).toEqual([
      ["face.clear", { person_id: "P", faces: [face] }],
      ["face.skip", { faces: [face], value: true }],
    ]);
    expect(undoOf({ verdict: "notFace", faces: [face] }, true).map((one) => one.op)).toEqual(["face.ignore", "face.skip"]);
  });
});

describe("the outbox", () => {
  it("sends records one at a time in the order they were given, and says which libraries it sent to once empty", async () => {
    const { outbox, got, drained, settle } = server();
    const first = recordsOf({ verdict: "yes", person_id: "P", faces: [face] });
    const second = undoOf({ verdict: "yes", person_id: "P", faces: [face] });
    outbox.enqueue("family", first);
    outbox.enqueue("family", second);
    await settle();
    expect(got.map((one) => one.record.op)).toEqual(["face.assign", "face.clear"]);
    expect(outbox.state().waiting).toBe(0);
    expect(drained).toEqual([["family"]]);
  });

  it("resends a record whose answer was lost with the same op_id, after 1, 2 and 4 s", async () => {
    const { outbox, got, waits, settle } = server(["network", 503, "network"]);
    const [record] = recordsOf({ verdict: "no", person_id: "P", faces: [face] });
    outbox.enqueue("family", [record!]);
    await settle();
    expect(got).toHaveLength(4);
    expect(new Set(got.map((one) => one.record.op_id))).toEqual(new Set([record!.op_id]));
    expect(waits).toEqual([1000, 2000, 4000]);
    expect(outbox.state()).toMatchObject({ waiting: 0, stopped: null });
  });

  it("stops after the last resend, keeps what waits, and Try again sends it with the same op_ids", async () => {
    const { outbox, got, drained, settle } = server(["network", "network", "network", "network"]);
    const records = recordsOf({ verdict: "name", person_id: "P", name: "Mum", created: true, faces: [face] });
    outbox.enqueue("family", records);
    await settle();
    expect(outbox.state().waiting).toBe(2);
    expect(outbox.state().stopped).toBeInstanceOf(ApiError);
    expect(drained).toEqual([]);
    outbox.tryAgain();
    await settle();
    expect(got.map((one) => one.record.op_id)).toEqual([...Array(5).fill(records[0]!.op_id), records[1]!.op_id]);
    expect(outbox.state()).toMatchObject({ waiting: 0, stopped: null });
  });

  it("says when the server last answered a record, and not for one it has not answered", async () => {
    const { outbox, settle } = server([]);
    expect(outbox.state().sentAt).toBe(0);
    const before = Date.now();
    outbox.enqueue("family", recordsOf({ verdict: "yes", person_id: "P", faces: [face] }));
    await settle();
    expect(outbox.state().sentAt).toBeGreaterThanOrEqual(before);
    const { outbox: lost, settle: settleLost } = server(["network", "network", "network", "network"]);
    lost.enqueue("family", recordsOf({ verdict: "yes", person_id: "P", faces: [face] }));
    await settleLost();
    expect(lost.state().sentAt).toBe(0);
  });

  it("drops a record the server refuses, says why, and sends the rest", async () => {
    const { outbox, got, settle } = server([400]);
    outbox.enqueue("family", recordsOf({ verdict: "yes", person_id: "P", faces: [face] }));
    outbox.enqueue("family", recordsOf({ verdict: "notFace", faces: [face] }));
    await settle();
    expect(got.map((one) => one.record.op)).toEqual(["face.assign", "face.ignore"]);
    expect(outbox.state()).toMatchObject({ waiting: 0, stopped: null, refused: "refused 400" });
  });

  it("stops at once when logged out, and forgets everything when cleared", async () => {
    const { outbox, got, settle } = server([401]);
    outbox.enqueue("family", recordsOf({ verdict: "yes", person_id: "P", faces: [face] }));
    await settle();
    expect(got).toHaveLength(1);
    expect(outbox.state().waiting).toBe(1);
    outbox.clear();
    expect(outbox.state()).toMatchObject({ waiting: 0, stopped: null });
    outbox.tryAgain();
    await settle();
    expect(got).toHaveLength(1);
  });
});
