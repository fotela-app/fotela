import { describe, expect, it } from "vitest";
import type { FaceQueue } from "../api/shapes";
import { answered, groupsOf, moved, pinned, shownOf, startReview, suggestionsOf, undone, type Question } from "./review";

const box = (n: number) => [n, n, 100, 100];
const queue = (faces: number[], groups: number[][] = []): FaceQueue => ({
  suggestions: [{ person_id: "P", name: "Mum", faces: faces.map((n) => ({ asset: `a${n}`, box: box(n), similarity: 0.7 })) }],
  groups: groups.map((members, i) => ({ group_id: `g${i}`, faces: members.map((n) => ({ asset: `a${n}`, box: box(n) })), size: members.length })),
  unmatched: [],
  more: false,
});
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
    const list = groupsOf(queue([], [[1, 2, 3]]), review.hidden);
    const named = list[0]!.kind === "group" ? list[0]!.faces.slice(0, 2) : [];
    review = answered(review, list, list[0]!, { verdict: "name", person_id: "N", name: "Ann", created: true, faces: named });
    expect(groupsOf(queue([], [[1, 2, 3]]), review.hidden)).toEqual([]);
    // The unticked face, proposed again in another group, is asked; the named ones are not.
    expect(assets(groupsOf(queue([], [[], [2, 3]]), review.hidden))).toEqual(["a3"]);
  });
});
