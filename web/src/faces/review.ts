// The review queue as this visit sees it: the server's questions less what was answered or skipped here, plus what was
// taken back with undo, the question on screen per kind of question, held as it was shown (never a position, which a
// reread would move, nor a key, whose question a reread may change), and the answers given, newest last, for undo.
import type { FaceQueue } from "../api/shapes";
import { faceKey, type Answer, type Face } from "./answers";

/**
 * The lists of questions, each a tab: "Is this …?", "Who is this?" about a group of many photos, and about a group of
 * a few (mostly strangers). Each question carries the list it is in.
 */
export type Kind = "suggestions" | "groups" | "few";
/** "Is this Mum?" about `face`, and the faces near-identical to it (`alike`) that the same answer answers. */
export type Suggestion = { kind: "suggestion"; mode: "suggestions"; key: string; person_id: string; name: string; face: Face; alike: Face[] };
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
  /** The question shown, per list, as it was when it was first shown: a reread does not change it. */
  at: Partial<Readonly<Record<Kind, Question>>>;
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
      const alike = one.alike.filter((other) => !hidden.has(faceMark(other)));
      return hidden.has(key) ? [] : [{ kind: "suggestion" as const, mode: "suggestions" as const, key, person_id: person.person_id, name: person.name, face, alike }];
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

/**
 * How many questions a tab has left: the server's count of its whole list, less those it listed that were answered here,
 * plus those taken back here that it no longer lists. 0 when the list is empty here, unless the server cut it (`limit`)
 * and has more to send. Before the queue is read, `fallback` (the library's face state).
 */
export function countOf(queue: FaceQueue | undefined, mode: Mode, review: Pick<Review, "hidden" | "back">, fallback: number): number {
  if (queue === undefined) return fallback;
  const left = (list: (hidden: ReadonlySet<string>, back: readonly Question[]) => readonly unknown[]) =>
    Math.max(0, queue.counts[mode] - list(new Set(), []).length + list(review.hidden, review.back).length);
  return mode === "unmatched" ? left((hidden) => unmatchedOf(queue, hidden)) : left((hidden, back) => questionsOf(queue, mode, hidden, back));
}

/** What the review is doing while a list has nothing to ask: still checking (finding faces, or taking answers in), or done. */
export type Status = { kind: "finding"; done: number; total: number } | { kind: "updating" } | { kind: "finished"; checked: number | null };

/**
 * Finding while faces are still being found; updating while answers are on their way, or were answered after the queue
 * was last read (`sentAt` after `readAt`), or while the server has not yet asked again from every answer (`current`);
 * else finished, with how many photos were checked once finding has run to the end. Never from a read being under
 * way: the queue is read every 400 ms while the server catches up, and the status would blink with it.
 */
export function statusOf(at: {
  progress: { done: number; total: number; running: boolean };
  current: boolean | undefined;
  sending: boolean;
  sentAt: number;
  readAt: number;
}): Status {
  const { done, total, running } = at.progress;
  if (running) return { kind: "finding", done, total };
  if (at.sending || at.sentAt > at.readAt || at.current !== true) return { kind: "updating" };
  return { kind: "finished", checked: total > 0 && done >= total ? total : null };
}

export function unmatchedOf(queue: FaceQueue | undefined, hidden: ReadonlySet<string>): Unmatched[] {
  return (queue?.unmatched ?? []).flatMap((one) => {
    const face = { asset: one.asset, box: one.box };
    const key = `u:${one.person_id}:${faceKey(face)}`;
    return hidden.has(key) ? [] : [{ key, person_id: one.person_id, verdict: one.verdict, face }];
  });
}

/**
 * The question shown: the one on screen as it was first shown, while it is not answered (a reread neither moves nor
 * changes it), less faces answered since; else the first. A group whose every face was answered since (in another
 * list) is gone.
 */
export function shownOf(list: readonly Question[], at: Question | undefined, hidden: ReadonlySet<string>): Question | undefined {
  if (at === undefined || hidden.has(at.key)) return list[0];
  const open = (face: Face) => !hidden.has(faceMark(face));
  if (at.kind === "suggestion") return { ...at, alike: at.alike.filter(open) };
  const faces = at.faces.filter(open);
  return faces.length === 0 ? list[0] : { ...at, faces };
}

/** Where `question` is in `list`: -1 when a reread no longer lists it. */
export const placeOf = (list: readonly Question[], question: Question): number => list.findIndex((one) => one.key === question.key);

/** What an answer hides: the question, and the faces it answered for (faces unticked stay open). */
function hidesOf(question: Question, answer: Answer): string[] {
  return answer.verdict === "skip" ? [question.key] : [question.key, ...answer.faces.map(faceMark)];
}

/** The answer recorded, the question hidden, and the cursor on the next question still open (from the start after the last). */
export function answered(review: Review, list: readonly Question[], question: Question, answer: Answer): Review {
  const hides = hidesOf(question, answer);
  const hidden = new Set([...review.hidden, ...hides]);
  const index = placeOf(list, question);
  const onward = [...list.slice(index + 1), ...list.slice(0, Math.max(index, 0))].find((one) => !hidden.has(one.key));
  return {
    ...review,
    hidden,
    done: [...review.done, { question, answer, hides }],
    at: { ...review.at, [question.mode]: onward },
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
  return { hidden, done: review.done.slice(0, -1), at: { ...review.at, [mode]: last.question }, mode, back };
}

/** The cursor moved by one question (J, K), staying at the ends; from a question no longer listed, to the first. */
export function moved(review: Review, list: readonly Question[], mode: Kind, by: -1 | 1): Review {
  const shown = shownOf(list, review.at[mode], review.hidden);
  if (shown === undefined) return review;
  const index = placeOf(list, shown);
  const to = index === -1 ? list[0] : list[Math.min(list.length - 1, Math.max(0, index + by))];
  return to === undefined ? review : { ...review, at: { ...review.at, [mode]: to } };
}

/** The question shown held as it is, so that a reread neither moves it nor changes it. */
export function pinned(review: Review, mode: Kind, question: Question): Review {
  return review.at[mode]?.key === question.key ? review : { ...review, at: { ...review.at, [mode]: question } };
}

/** An unmatched decision looked at and let go of: hidden here. */
export function dismissed(review: Review, key: string): Review {
  return { ...review, hidden: new Set([...review.hidden, key]) };
}
