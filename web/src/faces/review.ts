// The review queue as this visit sees it: the server's questions less what was answered or skipped here, plus what was
// taken back with undo, a cursor per kind of question pinned to a face (never to a position, which a reread would
// move), and the answers given, newest last, for undo.
import type { FaceQueue } from "../api/shapes";
import { faceKey, type Answer, type Face } from "./answers";

/**
 * The lists of questions, each a tab: "Is this …?", "Who is this?" about a group of many photos, and about a group of
 * a few (mostly strangers). Each question carries the list it is in.
 */
export type Kind = "suggestions" | "groups" | "few";
export type Suggestion = { kind: "suggestion"; mode: "suggestions"; key: string; person_id: string; name: string; face: Face };
export type Group = { kind: "group"; mode: "groups" | "few"; key: string; group_id: string; faces: Face[]; size: number };
export type Question = Suggestion | Group;
export type Unmatched = { key: string; person_id: string; verdict: string; face: Face };

/** Which questions are on screen: a list of questions, or the decisions that match no face any more. */
export type Mode = Kind | "unmatched";

const faceMark = (face: Face) => `f:${faceKey(face)}`;
const groupMark = (id: string) => `g:${id}`;

/** One answer of this visit, and the marks it hid. */
export type Done = { question: Question; answer: Answer; hides: string[] };

export type Review = {
  /** Faces, groups and unmatched decisions answered or skipped in this visit: a reread does not bring them back. */
  hidden: ReadonlySet<string>;
  done: readonly Done[];
  /** The key of the question shown, per list. */
  at: Partial<Readonly<Record<Kind, string>>>;
  /** null: the first kind that has questions. */
  mode: Mode | null;
  /**
   * Questions taken back with undo, asked again as they were: a reread made after the answer reached the server no
   * longer lists them, and the server may not ask them again until it next proposes.
   */
  back: readonly Question[];
};

export const startReview: Review = { hidden: new Set(), done: [], at: {}, mode: null, back: [] };

/** The questions taken back first, as they were asked, then those listed that are not among them. */
function withBack<Q extends Question>(again: Q[], listed: Q[]): Q[] {
  const keys = new Set(again.map((one) => one.key));
  return [...again, ...listed.filter((one) => !keys.has(one.key))];
}

/** The questions of one list: those taken back first, then those the server lists, less what was answered here. */
export function questionsOf(queue: FaceQueue | undefined, mode: Kind, hidden: ReadonlySet<string>, back: readonly Question[] = []): Question[] {
  const mine = back.filter((one) => one.mode === mode);
  return mode === "suggestions" ? suggestionsOf(queue, hidden, mine) : groupsOf(queue, mode, hidden, mine);
}

function suggestionsOf(queue: FaceQueue | undefined, hidden: ReadonlySet<string>, back: readonly Question[]): Suggestion[] {
  const again = back.filter((one): one is Suggestion => one.kind === "suggestion" && !hidden.has(one.key));
  const listed = (queue?.suggestions ?? []).flatMap((person) =>
    person.faces.flatMap((one) => {
      const face = { asset: one.asset, box: one.box };
      const key = faceMark(face);
      return hidden.has(key) ? [] : [{ kind: "suggestion" as const, mode: "suggestions" as const, key, person_id: person.person_id, name: person.name, face }];
    }),
  );
  return withBack(again, listed);
}

/** A group keeps the faces of it not answered here; a group with none left, or skipped, is gone. */
function groupsOf(queue: FaceQueue | undefined, mode: "groups" | "few", hidden: ReadonlySet<string>, back: readonly Question[]): Group[] {
  const open = (group: { group_id: string; faces: readonly Face[]; size: number }): Group[] => {
    const key = groupMark(group.group_id);
    const faces = group.faces.filter((face) => !hidden.has(faceMark(face)));
    return hidden.has(key) || faces.length === 0 ? [] : [{ kind: "group" as const, mode, key, group_id: group.group_id, faces, size: group.size }];
  };
  const again = back.flatMap((one) => (one.kind === "group" ? open(one) : []));
  return withBack(again, (queue?.[mode] ?? []).flatMap(open));
}

export function unmatchedOf(queue: FaceQueue | undefined, hidden: ReadonlySet<string>): Unmatched[] {
  return (queue?.unmatched ?? []).flatMap((one) => {
    const face = { asset: one.asset, box: one.box };
    const key = `u:${one.person_id}:${faceKey(face)}`;
    return hidden.has(key) ? [] : [{ key, person_id: one.person_id, verdict: one.verdict, face }];
  });
}

/** The question shown: the one the cursor is on, else the first. */
export function shownOf(list: readonly Question[], at: string | undefined): Question | undefined {
  return list.find((one) => one.key === at) ?? list[0];
}

/** What an answer hides: the face asked about, or the group and the faces it answered for (unticked ones stay open). */
function hidesOf(question: Question, answer: Answer): string[] {
  if (question.kind === "suggestion") return [question.key];
  if (answer.verdict === "name" || answer.verdict === "notFace") return [question.key, ...answer.faces.map(faceMark)];
  return [question.key];
}

/** The answer recorded, the question hidden, and the cursor on the next question still open (from the start after the last). */
export function answered(review: Review, list: readonly Question[], question: Question, answer: Answer): Review {
  const hides = hidesOf(question, answer);
  const hidden = new Set([...review.hidden, ...hides]);
  const index = list.findIndex((one) => one.key === question.key);
  const onward = [...list.slice(index + 1), ...list.slice(0, Math.max(index, 0))].find((one) => !hidden.has(one.key));
  return {
    ...review,
    hidden,
    done: [...review.done, { question, answer, hides }],
    at: { ...review.at, [question.mode]: onward?.key },
  };
}

/** The last answer taken back: its question open again and shown. The caller sends `undoOf` of it. */
export function undone(review: Review): Review {
  const last = review.done.at(-1);
  if (last === undefined) return review;
  const hidden = new Set(review.hidden);
  for (const mark of last.hides) hidden.delete(mark);
  const mode = last.question.mode;
  const back = [...review.back.filter((one) => one.key !== last.question.key), last.question];
  return { hidden, done: review.done.slice(0, -1), at: { ...review.at, [mode]: last.question.key }, mode, back };
}

/** The cursor moved by one question (J, K), staying at the ends. */
export function moved(review: Review, list: readonly Question[], mode: Kind, by: -1 | 1): Review {
  const shown = shownOf(list, review.at[mode]);
  if (shown === undefined) return review;
  const index = list.indexOf(shown);
  const to = list[Math.min(list.length - 1, Math.max(0, index + by))]!;
  return { ...review, at: { ...review.at, [mode]: to.key } };
}

/** The cursor set on the question shown, so that a reread that adds questions before it does not change it. */
export function pinned(review: Review, mode: Kind, key: string): Review {
  return review.at[mode] === key ? review : { ...review, at: { ...review.at, [mode]: key } };
}

/** An unmatched decision looked at and let go of: hidden here. */
export function dismissed(review: Review, key: string): Review {
  return { ...review, hidden: new Set([...review.hidden, key]) };
}
