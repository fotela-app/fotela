// The review queue as this visit sees it: the server's questions less what was answered or skipped here, plus what was
// taken back with undo, the question on screen per kind of question, held as it was shown (never a position, which a
// reread would move, nor a key, whose question a reread may change), and the answers given, newest last, for undo.
import type { FaceQueue } from "../api/shapes";
import { faceKey, type Answer, type Face } from "./answers";

/**
 * The lists of questions, each a tab: "Is this …?", "Who is this?" about a group of many photos, and about a group of
 * a few (mostly strangers); and the questions skipped, of either kind, asked apart. Each question carries the list it is
 * in.
 */
export type Kind = "suggestions" | "groups" | "few" | "skipped";
/** "Is this Mum?" about `face`, and the faces near-identical to it (`alike`) that the same answer answers. */
export type Suggestion = { kind: "suggestion"; mode: "suggestions" | "skipped"; key: string; person_id: string; name: string; face: Face; alike: Face[] };
export type Group = { kind: "group"; mode: "groups" | "few" | "skipped"; key: string; group_id: string; faces: Face[]; size: number };
export type Question = Suggestion | Group;
export type Unmatched = { key: string; person_id: string; verdict: string; face: Face };

/** Which questions are on screen: a list of questions, or the decisions that match no face any more. */
export type Mode = Kind | "unmatched";

const faceMark = (face: Face) => `f:${faceKey(face)}`;
// A question's key names its list too: a face skipped in one list is asked in another, as another question.
const suggestionKey = (mode: Suggestion["mode"], face: Face) => `${mode}|${faceMark(face)}`;
const groupKey = (mode: Group["mode"], id: string) => `${mode}|g:${id}`;

/** Whether a question is still to be answered here: neither it nor (for a suggestion) its face was answered. */
export const isOpen = (question: Question, hidden: ReadonlySet<string>): boolean =>
  !hidden.has(question.key) && (question.kind === "group" || !hidden.has(faceMark(question.face)));

const facesOf = (question: Question): Face[] => (question.kind === "suggestion" ? [question.face, ...question.alike] : question.faces);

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

/**
 * The questions of one list: those taken back first, then those the server lists, less what was answered here. A face
 * taken back here is asked in the list it was taken back in, and in no other while it is open there: the server may
 * list it elsewhere until it has the undo (a skip taken back, say).
 */
export function questionsOf(queue: FaceQueue | undefined, mode: Kind, hidden: ReadonlySet<string>, back: readonly Question[] = []): Question[] {
  const mine = back.filter((one) => one.mode === mode);
  const elsewhere = back.filter((one) => one.mode !== mode && isOpen(one, hidden)).flatMap(facesOf).map(faceMark);
  const listedHidden = elsewhere.length === 0 ? hidden : new Set([...hidden, ...elsewhere]);
  if (mode === "suggestions") return suggestionsOf(queue?.suggestions, mode, hidden, listedHidden, mine);
  if (mode !== "skipped") return groupsOf(queue?.[mode], mode, hidden, listedHidden, mine);
  return [
    ...suggestionsOf(queue?.skipped.suggestions, mode, hidden, listedHidden, mine),
    ...groupsOf(queue?.skipped.groups, mode, hidden, listedHidden, mine),
  ];
}

function suggestionsOf(
  listed: FaceQueue["suggestions"] | undefined,
  mode: Suggestion["mode"],
  hidden: ReadonlySet<string>,
  listedHidden: ReadonlySet<string>,
  back: readonly Question[],
): Suggestion[] {
  const again = back.filter((one): one is Suggestion => one.kind === "suggestion" && isOpen(one, hidden));
  const fresh = (listed ?? []).flatMap((person) =>
    person.faces.flatMap((one) => {
      const face = { asset: one.asset, box: one.box };
      const key = suggestionKey(mode, face);
      const alike = one.alike.filter((other) => !listedHidden.has(faceMark(other)));
      return listedHidden.has(key) || listedHidden.has(faceMark(face)) ? [] : [{ kind: "suggestion" as const, mode, key, person_id: person.person_id, name: person.name, face, alike }];
    }),
  );
  return withBack(again, fresh);
}

/** A group keeps the faces of it not answered here; a group with none left, or skipped, is gone. */
function groupsOf(
  listed: FaceQueue["groups"] | undefined,
  mode: Group["mode"],
  hidden: ReadonlySet<string>,
  listedHidden: ReadonlySet<string>,
  back: readonly Question[],
): Group[] {
  const open =
    (hiding: ReadonlySet<string>) =>
    (group: { group_id: string; faces: readonly Face[]; size: number }): Group[] => {
      const key = groupKey(mode, group.group_id);
      const faces = group.faces.filter((face) => !hiding.has(faceMark(face)));
      return hiding.has(key) || faces.length === 0 ? [] : [{ kind: "group" as const, mode, key, group_id: group.group_id, faces, size: group.size }];
    };
  const again = back.flatMap((one) => (one.kind === "group" ? open(hidden)(one) : []));
  return withBack(again, (listed ?? []).flatMap(open(listedHidden)));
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
  if (at === undefined || !isOpen(at, hidden)) return list[0];
  const open = (face: Face) => !hidden.has(faceMark(face));
  if (at.kind === "suggestion") return { ...at, alike: at.alike.filter(open) };
  const faces = at.faces.filter(open);
  return faces.length === 0 ? list[0] : { ...at, faces };
}

/** Where `question` is in `list`: -1 when a reread no longer lists it. */
export const placeOf = (list: readonly Question[], question: Question): number => list.findIndex((one) => one.key === question.key);

/**
 * What an answer hides: the question, and the faces it answered for (faces unticked stay open). A skip hides the
 * question in its list only: its faces are asked in the list of those skipped.
 */
function hidesOf(question: Question, answer: Answer): string[] {
  return answer.verdict === "skip" ? [question.key] : [question.key, ...answer.faces.map(faceMark)];
}

/** The answer recorded, the question hidden, and the cursor on the next question still open (from the start after the last). */
export function answered(review: Review, list: readonly Question[], question: Question, answer: Answer): Review {
  const hides = hidesOf(question, answer);
  const hidden = new Set([...review.hidden, ...hides]);
  const index = placeOf(list, question);
  const onward = [...list.slice(index + 1), ...list.slice(0, Math.max(index, 0))].find((one) => isOpen(one, hidden));
  return {
    ...review,
    hidden,
    done: [...review.done, { question, answer, hides }],
    at: { ...review.at, [question.mode]: onward },
  };
}

/**
 * The last answer taken back: its question open again and shown. The caller sends `undoOf` of it. A face is asked in
 * one list: a question taken back earlier in another list about the same faces (a skipped question answered, then the
 * answer and the skip taken back) is dropped.
 */
export function undone(review: Review): Review {
  const last = review.done.at(-1);
  if (last === undefined) return review;
  const hidden = new Set(review.hidden);
  for (const mark of last.hides) hidden.delete(mark);
  const mode = last.question.mode;
  const these = new Set(facesOf(last.question).map(faceMark));
  const elsewhere = (one: Question) => one.mode !== mode && facesOf(one).some((face) => these.has(faceMark(face)));
  const back = [...review.back.filter((one) => one.key !== last.question.key && !elsewhere(one)), last.question];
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

/** The cursor on the next question, after the last on the first: S where a question is asked again (records nothing). */
export function passed(review: Review, list: readonly Question[], mode: Kind): Review {
  const shown = shownOf(list, review.at[mode], review.hidden);
  if (shown === undefined) return review;
  const to = list[(placeOf(list, shown) + 1) % list.length];
  return to === undefined || to.key === shown.key ? review : { ...review, at: { ...review.at, [mode]: to } };
}

/** The question shown held as it is, so that a reread neither moves it nor changes it. */
export function pinned(review: Review, mode: Kind, question: Question): Review {
  return review.at[mode]?.key === question.key ? review : { ...review, at: { ...review.at, [mode]: question } };
}

/** An unmatched decision looked at and let go of: hidden here. */
export function dismissed(review: Review, key: string): Review {
  return { ...review, hidden: new Set([...review.hidden, key]) };
}
