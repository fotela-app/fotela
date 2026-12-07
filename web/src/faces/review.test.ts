import { describe, expect, it } from "vitest";
import type { FaceQueue } from "../api/shapes";
import { answered, moved, passed, pinned, questionsOf, shownOf, startReview, statusOf, undone, type Kind, type Question, type Review, type Suggestion } from "./review";

const box = (n: number) => [n, n, 100, 100];
const groupsOf = (groups: number[][], prefix: string) =>
  groups.map((members, i) => ({ group_id: `${prefix}${i}`, faces: members.map((n) => ({ asset: `a${n}`, box: box(n) })), size: members.length }));
const at = (n: number) => ({ asset: `a${n}`, box: box(n) });
/** Mum's faces `faces`, each with the faces `alike` lists for it; groups of many photos; groups of a few. */
const queue = (faces: number[], groups: number[][] = [], few: number[][] = [], alike: Record<number, number[]> = {}): FaceQueue => ({
  suggestions: [{ person_id: "P", name: "Mum", faces: faces.map((n) => ({ ...at(n), similarity: 0.7, alike: (alike[n] ?? []).map(at) })) }],
  groups: groupsOf(groups, "g"),
  few: groupsOf(few, "f"),
  skipped: { suggestions: [], groups: [] },
  unmatched: [],
  counts: { people: 1, suggestions: faces.length, groups: groups.length, few: few.length, skipped: 0, unmatched: 0 },
  more: false,
  current: true,
});
const suggestionsOf = (q: FaceQueue, hidden: ReadonlySet<string>) =>
  questionsOf(q, "suggestions", hidden).filter((one): one is Suggestion => one.kind === "suggestion");
const listOf = (q: FaceQueue, mode: Kind, hidden: ReadonlySet<string>) => questionsOf(q, mode, hidden);
/** The photo a suggestion asks about, or the photos of a group. */
const assetOf = (one: Question | undefined) => (one === undefined ? undefined : one.kind === "suggestion" ? one.face.asset : one.faces.map((face) => face.asset).join(","));
const assets = (list: readonly Question[]) => list.map(assetOf);
const alikeOf = (one: Question | undefined) => (one?.kind === "suggestion" ? one.alike.map((face) => face.asset) : undefined);

describe("the review of a visit", () => {
  it("shows the next question after an answer, and a reread that still has the answered face does not bring it back", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2, 3]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "yes", person_id: "P", faces: [list[0]!.face] });
    const reread = suggestionsOf(queue([1, 2, 3]), review.hidden);
    expect(assets(reread)).toEqual(["a2", "a3"]);
    expect(assetOf(shownOf(reread, review.at.suggestions, review.hidden))).toBe("a2");
  });

  it("after the last question, goes back to the first still open", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2, 3]), review.hidden);
    review = moved(review, list, "suggestions", 1);
    review = moved(review, list, "suggestions", 1);
    review = answered(review, list, list[2]!, { verdict: "skip", faces: [list[2]!.face] });
    expect(assetOf(shownOf(suggestionsOf(queue([1, 2, 3]), review.hidden), review.at.suggestions, review.hidden))).toBe("a1");
  });

  it("undo opens the last question again and shows it, in its own kind", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "no", person_id: "P", faces: [list[0]!.face] });
    review = { ...review, mode: "groups" };
    review = undone(review);
    expect(review.mode).toBe("suggestions");
    expect(review.done).toEqual([]);
    const again = suggestionsOf(queue([1, 2]), review.hidden);
    expect(assetOf(shownOf(again, review.at.suggestions, review.hidden))).toBe("a1");
  });

  it("keeps the question shown when a reread puts others before it", () => {
    let review = startReview;
    const list = suggestionsOf(queue([2, 3]), review.hidden);
    review = pinned(review, "suggestions", shownOf(list, review.at.suggestions, review.hidden)!);
    expect(assetOf(shownOf(suggestionsOf(queue([1, 2, 3]), review.hidden), review.at.suggestions, review.hidden))).toBe("a2");
  });

  it("hides a named group and the faces it named, and leaves its unticked faces to be asked again elsewhere", () => {
    let review = startReview;
    const list = listOf(queue([], [[1, 2, 3]]), "groups", review.hidden);
    const named = list[0]!.kind === "group" ? list[0]!.faces.slice(0, 2) : [];
    review = answered(review, list, list[0]!, { verdict: "name", person_id: "N", name: "Ann", created: true, faces: named });
    expect(listOf(queue([], [[1, 2, 3]]), "groups", review.hidden)).toEqual([]);
    // The unticked face, proposed again in another group, is asked; the named ones are not.
    expect(assets(listOf(queue([], [[], [2, 3]]), "groups", review.hidden))).toEqual(["a3"]);
  });

  it("a suggestion carries its near-identical faces, and answering it with some of them leaves the others open", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 5], [], [], { 1: [2, 3, 4] }), review.hidden);
    expect(alikeOf(list[0])).toEqual(["a2", "a3", "a4"]);
    // Yes to the face and two of those alike; the third was unticked.
    review = answered(review, list, list[0]!, { verdict: "yes", person_id: "P", faces: [list[0]!.face, at(2), at(3)] });
    // Read again before the server proposes again, it asks about the one left out on its own.
    expect(assets(suggestionsOf(queue([4, 5]), review.hidden))).toEqual(["a4", "a5"]);
    // Listed alike another face, those answered are not shown again.
    expect(alikeOf(suggestionsOf(queue([5], [], [], { 5: [2, 4] }), review.hidden)[0])).toEqual(["a4"]);
    // Undo takes the whole answer back.
    review = undone(review);
    expect(review.hidden.size).toBe(0);
    expect(alikeOf(shownOf(suggestionsOf(queue([1, 5], [], [], { 1: [2, 3, 4] }), review.hidden), review.at.suggestions, review.hidden))).toEqual(["a2", "a3", "a4"]);
  });

  it("the question on screen does not change when the queue is read again, until it is answered or moved from", () => {
    let review = startReview;
    const first = suggestionsOf(queue([1, 2], [], [], { 1: [3] }), review.hidden);
    review = pinned(review, "suggestions", shownOf(first, review.at.suggestions, review.hidden)!);
    // Read again: no longer listed, or listed after another with other faces alike.
    for (const reread of [queue([2, 6]), queue([2, 1], [], [], { 1: [4, 5] })]) {
      const shown = shownOf(suggestionsOf(reread, review.hidden), review.at.suggestions, review.hidden);
      expect([assetOf(shown), alikeOf(shown)]).toEqual(["a1", ["a3"]]);
    }
    // Moved from (J): from a question no longer listed, to the first listed.
    const gone = suggestionsOf(queue([2, 6]), review.hidden);
    const onward = moved(review, gone, "suggestions", 1);
    expect(assetOf(shownOf(gone, onward.at.suggestions, onward.hidden))).toBe("a2");
    // Answered: the first question still open is shown.
    review = answered(review, gone, first[0]!, { verdict: "no", person_id: "P", faces: [at(1), at(3)] });
    expect(assetOf(shownOf(gone, review.at.suggestions, review.hidden))).toBe("a2");
  });

  it("does not hold a group on screen once every face of it was answered in another list", () => {
    let review = startReview;
    const q = queue([2], [[1, 2], [3, 4]]);
    const groups = listOf(q, "groups", review.hidden);
    review = pinned(review, "groups", groups[0]!);
    // Face a2 is asked about as "Is this Mum?" too, and a1 was answered with it as a face alike.
    const asked = suggestionsOf(q, review.hidden);
    review = answered(review, asked, asked[0]!, { verdict: "yes", person_id: "P", faces: [at(2), at(1)] });
    expect(assetOf(shownOf(listOf(q, "groups", review.hidden), review.at.groups, review.hidden))).toBe("a3,a4");
  });

  it("lists the groups of a few photos apart, each list with its own place, and undo goes back to the list answered in", () => {
    let review = startReview;
    const q = queue([1], [[2, 3, 4, 5, 6]], [[7, 8], [9, 10]]);
    expect(assets(listOf(q, "groups", review.hidden))).toEqual(["a2,a3,a4,a5,a6"]);
    const few = listOf(q, "few", review.hidden);
    expect(assets(few)).toEqual(["a7,a8", "a9,a10"]);
    review = moved(review, few, "few", 1);
    expect(assetOf(shownOf(listOf(q, "few", review.hidden), review.at.few, review.hidden))).toBe("a9,a10");
    expect(assetOf(shownOf(listOf(q, "groups", review.hidden), review.at.groups, review.hidden))).toBe("a2,a3,a4,a5,a6");
    review = answered(review, few, few[1]!, { verdict: "notFace", faces: [{ asset: "a9", box: box(9) }, { asset: "a10", box: box(10) }] });
    review = { ...review, mode: "suggestions" };
    review = undone(review);
    expect(review.mode).toBe("few");
    expect(assetOf(shownOf(listOf(q, "few", review.hidden), review.at.few, review.hidden))).toBe("a9,a10");
  });
});

describe("skipped questions", () => {
  /** `queue` with Mum's faces `skipped` and the groups `skippedGroups` asked apart. */
  const withSkipped = (q: FaceQueue, skipped: number[], skippedGroups: number[][] = []): FaceQueue => ({
    ...q,
    skipped: {
      suggestions: skipped.length === 0 ? [] : [{ person_id: "P", name: "Mum", faces: skipped.map((n) => ({ ...at(n), similarity: 0.6, alike: [] })) }],
      groups: groupsOf(skippedGroups, "g"),
    },
  });

  it("are a list of their own, suggestions first, and a skip hides a question only in the list it was skipped in", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "skip", faces: [list[0]!.face] });
    // The server has the skip: it lists the face among the skipped, with a group of skipped faces.
    const reread = withSkipped(queue([2]), [1], [[7, 8]]);
    expect(assets(listOf(reread, "suggestions", review.hidden))).toEqual(["a2"]);
    expect(assets(listOf(reread, "skipped", review.hidden))).toEqual(["a1", "a7,a8"]);
    // Answered there, a face is gone from every list.
    const skipped = listOf(reread, "skipped", review.hidden);
    review = answered(review, skipped, skipped[0]!, { verdict: "yes", person_id: "P", faces: [at(1)] });
    expect(assets(listOf(withSkipped(queue([1, 2]), [1]), "suggestions", review.hidden))).toEqual(["a2"]);
    expect(assets(listOf(reread, "skipped", review.hidden))).toEqual(["a7,a8"]);
  });

  it("taken back are asked where they were skipped, and not among the skipped the server still lists", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "skip", faces: [list[0]!.face] });
    review = undone(review);
    // A reread made before the server had the undo still lists the face among the skipped.
    const reread = withSkipped(queue([2]), [1]);
    expect(assets(questionsOf(reread, "suggestions", review.hidden, review.back))).toEqual(["a1", "a2"]);
    expect(assets(questionsOf(reread, "skipped", review.hidden, review.back))).toEqual([]);
    // Skipped again, it is among the skipped once more.
    const again = questionsOf(reread, "suggestions", review.hidden, review.back);
    review = answered(review, again, again[0]!, { verdict: "skip", faces: [at(1)] });
    expect(assets(questionsOf(reread, "skipped", review.hidden, review.back))).toEqual(["a1"]);
  });

  it("answered, then the answer and the skip taken back, are asked in their first list only", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "skip", faces: [at(1)] });
    const skipped = questionsOf(withSkipped(queue([2]), [1]), "skipped", review.hidden, review.back);
    review = answered(review, skipped, skipped[0]!, { verdict: "yes", person_id: "P", faces: [at(1)] });
    review = undone(review);
    review = undone(review);
    // The server has both undos: the face is asked in the list of questions again.
    const reread = queue([1, 2]);
    expect(assets(questionsOf(reread, "suggestions", review.hidden, review.back))).toEqual(["a1", "a2"]);
    expect(assets(questionsOf(reread, "skipped", review.hidden, review.back))).toEqual([]);
  });

  it("are passed with S, after the last to the first, recording nothing", () => {
    const q = withSkipped(queue([]), [1, 2], [[7, 8]]);
    let review: Review = { ...startReview, mode: "skipped" };
    const list = listOf(q, "skipped", review.hidden);
    const shown = () => assetOf(shownOf(list, review.at.skipped, review.hidden));
    expect(shown()).toBe("a1");
    review = passed(review, list, "skipped");
    review = passed(review, list, "skipped");
    expect(shown()).toBe("a7,a8");
    review = passed(review, list, "skipped");
    expect(shown()).toBe("a1");
    expect(review.done).toEqual([]);
  });
});

describe("what the review is doing when a list has nothing to ask", () => {
  const idle = { progress: { done: 917, total: 917, running: false }, current: true, sending: false, sentAt: 100, readAt: 200 };

  it("finds faces while they are being found, with how far it has got", () => {
    expect(statusOf({ ...idle, progress: { done: 412, total: 917, running: true } })).toEqual({ kind: "finding", done: 412, total: 917 });
  });

  it("updates while answers are on their way, were answered after the queue was read, or are not all taken in yet", () => {
    expect(statusOf({ ...idle, sending: true }).kind).toBe("updating");
    expect(statusOf({ ...idle, sentAt: 300 }).kind).toBe("updating");
    expect(statusOf({ ...idle, current: false }).kind).toBe("updating");
    expect(statusOf({ ...idle, current: undefined }).kind).toBe("updating");
  });

  it("is finished when nothing is running, saying how many photos were checked once finding has run to the end", () => {
    expect(statusOf(idle)).toEqual({ kind: "finished", checked: 917 });
    expect(statusOf({ ...idle, progress: { done: 0, total: 0, running: false } })).toEqual({ kind: "finished", checked: null });
    expect(statusOf({ ...idle, progress: { done: 900, total: 917, running: false } })).toEqual({ kind: "finished", checked: null });
  });
});
