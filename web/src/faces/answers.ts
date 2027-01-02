// What a person answers about faces, as the journal records it: each answer is a list of operations, each with its
// own op_id made once, and each answer has the operations that take it back.
import { opId } from "../api/opId";
import type { Face } from "../api/shapes";

export type { Face };

/** One face of one photo, as a key: the same face in two answers has the same key. */
export const faceKey = (face: Face): string => `${face.asset}:${face.box.join(",")}`;

/** The square crop of a face, `size` px (the server takes 96 to 320). */
export function cropUrl(face: Face, size: number): string {
  return `/t/${encodeURIComponent(face.asset)}/face?box=${face.box.join(",")}&size=${Math.min(320, Math.max(96, Math.round(size)))}`;
}

export type FaceOp =
  | { op: "person.create" | "person.rename"; args: { person_id: string; name: string } }
  | { op: "person.merge"; args: { person_id: string; into: string } }
  | { op: "person.delete"; args: { person_id: string } }
  | { op: "face.assign" | "face.reject" | "face.clear"; args: { person_id: string; faces: Face[] } }
  | { op: "face.ignore" | "face.skip"; args: { faces: Face[]; value: boolean } };

/** One operation as sent to `/ops`: its op_id is made once, and a resend carries the same one. */
export type FaceRecord = FaceOp & { op_id: string };

const record = (op: FaceOp): FaceRecord => ({ ...op, op_id: opId() });

/**
 * An answer. `yes`, `no`: these faces are, or are not, this person (a face asked about and those alike it). `name`:
 * these faces are this person, made by the answer when `created`. `notFace`: not a face, or nobody the family knows.
 * `skip`: to be asked again later, apart.
 */
export type Answer =
  | { verdict: "yes" | "no"; person_id: string; faces: Face[] }
  | { verdict: "notFace" | "skip"; faces: Face[] }
  | { verdict: "name"; person_id: string; name: string; created: boolean; faces: Face[] };

const skipOf = (faces: Face[], value: boolean): FaceRecord => record({ op: "face.skip", args: { faces, value } });

/** What recording the answer sends, in order: a new person is made before faces are given to it. */
export function recordsOf(answer: Answer): FaceRecord[] {
  switch (answer.verdict) {
    case "yes":
      return [record({ op: "face.assign", args: { person_id: answer.person_id, faces: answer.faces } })];
    case "no":
      return [record({ op: "face.reject", args: { person_id: answer.person_id, faces: answer.faces } })];
    case "notFace":
      return [record({ op: "face.ignore", args: { faces: answer.faces, value: true } })];
    case "name":
      return [
        ...(answer.created ? [record({ op: "person.create", args: { person_id: answer.person_id, name: answer.name } })] : []),
        record({ op: "face.assign", args: { person_id: answer.person_id, faces: answer.faces } }),
      ];
    case "skip":
      return [skipOf(answer.faces, true)];
  }
}

/**
 * What takes the answer back, sent after it: the decision cleared, and a person the answer made removed; a skip taken
 * back. An answer about faces that were `skipped` ended their skip (the journal's rule): taking it back skips them again.
 */
export function undoOf(answer: Answer, skipped = false): FaceRecord[] {
  const again = skipped && answer.verdict !== "skip" ? [skipOf(answer.faces, true)] : [];
  return [...takenBack(answer), ...again];
}

function takenBack(answer: Answer): FaceRecord[] {
  switch (answer.verdict) {
    case "yes":
    case "no":
      return [record({ op: "face.clear", args: { person_id: answer.person_id, faces: answer.faces } })];
    case "notFace":
      return [record({ op: "face.ignore", args: { faces: answer.faces, value: false } })];
    case "name":
      return [
        record({ op: "face.clear", args: { person_id: answer.person_id, faces: answer.faces } }),
        ...(answer.created ? [record({ op: "person.delete", args: { person_id: answer.person_id } })] : []),
      ];
    case "skip":
      return [skipOf(answer.faces, false)];
  }
}

/** The most faces one operation names (journal.rs, `MAX_FACES`). */
const MAX_FACES = 1000;

function inOps(op: "face.assign" | "face.reject" | "face.clear", person_id: string, faces: readonly Face[]): FaceRecord[] {
  const records: FaceRecord[] = [];
  for (let at = 0; at < faces.length; at += MAX_FACES) records.push(record({ op, args: { person_id, faces: faces.slice(at, at + MAX_FACES) } }));
  return records;
}

/** These faces are not this person's. Rejected, never cleared: cleared, they would match again. */
export const takeOutRecords = (person_id: string, faces: readonly Face[]): FaceRecord[] => inOps("face.reject", person_id, faces);

/** What takes that back: a face someone had `named` is named again, a `matched` one has nothing said about it. */
export const putBackRecords = (person_id: string, named: readonly Face[], matched: readonly Face[]): FaceRecord[] => [
  ...inOps("face.assign", person_id, named),
  ...inOps("face.clear", person_id, matched),
];

/** A decision that matches no face any more, let go of: the face is neither this person nor not. */
export const forgetOf = (person_id: string, face: Face): FaceRecord[] => [record({ op: "face.clear", args: { person_id, faces: [face] } })];

/** A person's name as typed: trimmed, 1 to 200 characters (as the journal takes it), else null. */
export function checkName(name: string): string | null {
  const trimmed = name.trim();
  const length = Array.from(trimmed).length;
  return length >= 1 && length <= 200 ? trimmed : null;
}
