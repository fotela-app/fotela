import { describe, expect, it } from "vitest";
import type { FaceQueue } from "../api/shapes";
import { answered, moved, pinned, questionsOf, shownOf, startReview, undone, type Kind, type Question, type Suggestion } from "./review";

const box = (n: number) => [n, n, 100, 100];
const groupsOf = (groups: number[][], prefix: string) =>
  groups.map((members, i) => ({ group_id: `${prefix}${i}`, faces: members.map((n) => ({ asset: `a${n}`, box: box(n) })), size: members.length }));
const queue = (faces: number[], groups: number[][] = [], few: number[][] = []): FaceQueue => ({
  suggestions: [{ person_id: "P", name: "Mum", faces: faces.map((n) => ({ asset: `a${n}`, box: box(n), similarity: 0.7 })) }],
  groups: groupsOf(groups, "g"),
  few: groupsOf(few, "f"),
  unmatched: [],
  more: false,
});
const suggestionsOf = (q: FaceQueue, hidden: ReadonlySet<string>) =>
  questionsOf(q, "suggestions", hidden).filter((one): one is Suggestion => one.kind === "suggestion");
const listOf = (q: FaceQueue, mode: Kind, hidden: ReadonlySet<string>) => questionsOf(q, mode, hidden);
/** The photo a suggestion asks about, or the photos of a group. */
const assetOf = (one: Question | undefined) => (one === undefined ? undefined : one.kind === "suggestion" ? one.face.asset : one.faces.map((face) => face.asset).join(","));
const assets = (list: readonly Question[]) => list.map(assetOf);

describe("the review of a visit", () => {
  it("shows the next question after an answer, and a reread that still has the answered face does not bring it back", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2, 3]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "yes", person_id: "P", face: list[0]!.face });
    const reread = suggestionsOf(queue([1, 2, 3]), review.hidden);
    expect(assets(reread)).toEqual(["a2", "a3"]);
    expect(assetOf(shownOf(reread, review.at.suggestions))).toBe("a2");
  });

  it("after the last question, goes back to the first still open", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2, 3]), review.hidden);
    review = moved(review, list, "suggestions", 1);
    review = moved(review, list, "suggestions", 1);
    review = answered(review, list, list[2]!, { verdict: "skip" });
    expect(assetOf(shownOf(suggestionsOf(queue([1, 2, 3]), review.hidden), review.at.suggestions))).toBe("a1");
  });

  it("undo opens the last question again and shows it, in its own kind", () => {
    let review = startReview;
    const list = suggestionsOf(queue([1, 2]), review.hidden);
    review = answered(review, list, list[0]!, { verdict: "no", person_id: "P", face: list[0]!.face });
    review = { ...review, mode: "groups" };
    review = undone(review);
    expect(review.mode).toBe("suggestions");
    expect(review.done).toEqual([]);
    const again = suggestionsOf(queue([1, 2]), review.hidden);
    expect(assetOf(shownOf(again, review.at.suggestions))).toBe("a1");
  });

  it("keeps the question shown when a reread puts others before it", () => {
    let review = startReview;
    const list = suggestionsOf(queue([2, 3]), review.hidden);
    review = pinned(review, "suggestions", shownOf(list, review.at.suggestions)!.key);
    expect(assetOf(shownOf(suggestionsOf(queue([1, 2, 3]), review.hidden), review.at.suggestions))).toBe("a2");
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

  it("lists the groups of a few photos apart, each list with its own place, and undo goes back to the list answered in", () => {
    let review = startReview;
    const q = queue([1], [[2, 3, 4, 5, 6]], [[7, 8], [9, 10]]);
    expect(assets(listOf(q, "groups", review.hidden))).toEqual(["a2,a3,a4,a5,a6"]);
    const few = listOf(q, "few", review.hidden);
    expect(assets(few)).toEqual(["a7,a8", "a9,a10"]);
    review = moved(review, few, "few", 1);
    expect(assetOf(shownOf(listOf(q, "few", review.hidden), review.at.few))).toBe("a9,a10");
    expect(assetOf(shownOf(listOf(q, "groups", review.hidden), review.at.groups))).toBe("a2,a3,a4,a5,a6");
    review = answered(review, few, few[1]!, { verdict: "notFace", faces: [{ asset: "a9", box: box(9) }, { asset: "a10", box: box(10) }] });
    review = { ...review, mode: "suggestions" };
    review = undone(review);
    expect(review.mode).toBe("few");
    expect(assetOf(shownOf(listOf(q, "few", review.hidden), review.at.few))).toBe("a9,a10");
  });
});
