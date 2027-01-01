import { describe, expect, it } from "vitest";
import type { LessCertain } from "../api/queries";
import type { SimilarGroup, SimilarPhoto } from "../api/shapes";
import { countsOf, firstRule, keepOf, keyOf, pickBy, pickOne, planMany, pressed, type Rule } from "./choice";

const photo = (id: string, matches: string[] = [], more: Partial<SimilarPhoto> = {}): SimilarPhoto => ({
  asset_id: id,
  v: "v",
  bytes: 10,
  mime: "image/jpeg",
  position: false,
  video: false,
  named_faces: 0,
  matches: matches.map((asset_id) => ({ asset_id, how: "fingerprint" })),
  ...more,
});
const raw = (id: string, matches: string[] = []) => photo(id, matches, { mime: "image/x-adobe-dng" });

const group = (photos: SimilarPhoto[], more: Partial<SimilarGroup> = {}): SimilarGroup => {
  const first = photos[0]!.asset_id;
  return { id: first, kind: "copies", photos, choices: { recommended: first, largest: first, smallest: first, best: first }, reason: "most_detail", less_certain: [], decided: 0, ...more };
};

/** Two copies, `<name>1` and `<name>2`. */
const pair = (name: string, less: LessCertain[] = []) => group([photo(`${name}1`, [`${name}2`]), photo(`${name}2`)], { less_certain: less });

const plan = (groups: SimilarGroup[], o: Partial<Parameters<typeof planMany>[1]> = {}) =>
  planMany(groups, { rule: "recommended", meant: undefined, include: new Set(), hand: new Map(), ...o });
const taken = (p: ReturnType<typeof planMany>) => p.takes.map((t) => t.group.id);

describe("a choice for one group", () => {
  it("each rule keeps the photo the server named for it", () => {
    const g = group([photo("a", ["b", "c", "d"]), photo("b", ["c", "d"]), photo("c", ["d"]), photo("d")], {
      choices: { recommended: "a", largest: "b", smallest: "c", best: "d" },
    });
    for (const [rule, kept] of [["recommended", "a"], ["largest", "b"], ["smallest", "c"], ["best", "d"]] as [Rule, string][]) {
      expect(keepOf(g, pickBy(g, rule)!, false, "op")).toMatchObject({ keep: [kept], trash: ["a", "b", "c", "d"].filter((id) => id !== kept) });
    }
    expect(keepOf(g, pickBy(g, "all")!, true, "op")).toEqual({ op_id: "op", keep: ["a", "b", "c", "d"], trash: [], merge: false, decided: 0 });
  });

  it("a photo that matches only through another stays", () => {
    const g = group([photo("a", ["b"]), photo("b", ["c"]), photo("c")]);
    expect(pickBy(g, "recommended")!.fate).toEqual({ a: "keep", b: "trash", c: "stay" });
    expect(pickOne(g, "c").fate).toEqual({ a: "stay", b: "trash", c: "keep" });
  });

  it("of similar shots all but the kept one go", () => {
    const g = group([photo("a"), photo("b"), photo("c")], { kind: "shots" });
    expect(pickBy(g, "best")!.fate).toEqual({ a: "keep", b: "trash", c: "trash" });
  });

  it("keeping the RAW sends its JPEG and the copies of that away and keeps every RAW", () => {
    const g = group([photo("jpeg", ["raw", "copy"]), raw("raw", ["copy"]), photo("copy"), raw("other"), photo("far", ["copy"])]);
    expect(pickBy(g, "raw")!.fate).toEqual({ jpeg: "trash", raw: "keep", copy: "trash", other: "keep", far: "stay" });
    expect(pickBy(pair("p"), "raw")).toBeNull();
  });

  it("pressing the last kept photo changes nothing", () => {
    const g = pair("p");
    const first = pickBy(g, "recommended")!;
    expect(pressed(g, first, "p1")).toBeNull();
    const both = pressed(g, first, "p2")!;
    expect(both).toEqual({ fate: { p1: "keep", p2: "keep" } });
    const left = pressed(g, both, "p2")!;
    expect(left.fate).toEqual({ p1: "keep", p2: "stay" });
    expect(pressed(g, left, "p2")!.fate).toEqual({ p1: "keep", p2: "trash" });
  });

  it("a video counts only when the kept photo has none", () => {
    const g = group([photo("a", ["b", "c"]), photo("b", [], { video: true, named_faces: 2, bytes: 3 }), photo("c", [], { bytes: 4 })]);
    expect(countsOf(g, pickBy(g, "recommended")!)).toEqual({ keep: 1, trash: 2, stay: 0, faces: 1, videos: 1, bytes: 7 });
    const live = group([photo("a", ["b"], { video: true }), photo("b", [], { video: true })]);
    expect(countsOf(live, pickBy(live, "recommended")!).videos).toBe(0);
  });

  it("merging is sent only where one photo is kept", () => {
    const g = group([photo("a", ["b", "c"]), photo("b"), photo("c")], { decided: 7 });
    const one = pickBy(g, "recommended")!;
    expect(keepOf(g, one, true, "op")).toEqual({ op_id: "op", keep: ["a"], trash: ["b", "c"], merge: true, decided: 7 });
    expect(keepOf(g, one, false, "op").merge).toBe(false);
    expect(keepOf(g, pressed(g, one, "b")!, true, "op")).toMatchObject({ keep: ["a", "b"], trash: ["c"], merge: false });
  });
});

describe("a choice for many groups", () => {
  it("a less certain group is left out until its kind is included", () => {
    const groups = [pair("a"), pair("b", ["lined_up"]), pair("c", ["lined_up", "same_second"])];
    const first = plan(groups);
    expect(taken(first)).toEqual(["a1"]);
    expect(first).toMatchObject({ asked: { lined_up: 2, same_second: 1 }, leftOut: 2, counts: { trash: 1, bytes: 10 } });
    expect(Object.keys(first.asked)).toEqual(["lined_up", "same_second"]);
    const second = plan(groups, { include: new Set<LessCertain>(["lined_up"]) });
    expect(taken(second)).toEqual(["a1", "b1"]);
    expect(second.asked).toEqual(first.asked);
    expect(second).toMatchObject({ leftOut: 1, counts: { keep: 2, trash: 2, bytes: 20 } });
  });

  it("only the sharpest asks about shots that could not be measured", () => {
    const groups = [pair("a"), pair("b", ["not_measured"])].map((g) => ({ ...g, kind: "shots" as const }));
    expect(groups.map(firstRule)).toEqual(["best", "largest"]);
    const sharpest = plan(groups, { rule: "best" });
    expect(taken(sharpest)).toEqual(["a1"]);
    expect(sharpest).toMatchObject({ asked: { not_measured: 1 }, leftOut: 1 });
    expect(taken(plan(groups, { rule: "best", include: new Set<LessCertain>(["not_measured"]) }))).toEqual(["a1", "b1"]);
    expect(taken(plan(groups, { rule: "best", meant: "all" }))).toEqual(["a1", "b1"]);
    for (const rule of ["largest", "smallest", "all"] as const) {
      expect(plan(groups, { rule })).toMatchObject({ asked: {}, leftOut: 0 });
    }
  });

  it("ticked groups are all meant", () => {
    const p = plan([pair("a", ["lined_up"]), pair("b", ["kept_before", "raw_pair"])], { meant: "all" });
    expect(taken(p)).toEqual(["a1", "b1"]);
    expect(p.asked).toEqual({});
    expect(p.leftOut).toBe(0);
  });

  it("a list narrowed to a kind does not ask about that kind", () => {
    const p = plan([pair("a", ["lined_up"]), pair("b", ["lined_up", "same_second"])], { meant: "lined_up" });
    expect(taken(p)).toEqual(["a1"]);
    expect(p).toMatchObject({ asked: { same_second: 1 }, leftOut: 1 });
  });

  it("RAW pairs are not asked about when the RAW is kept", () => {
    const g = group([raw("r", ["j"]), photo("j")], { less_certain: ["raw_pair"] });
    const p = plan([g], { rule: "raw" });
    expect(p.asked).toEqual({});
    expect(p).toMatchObject({ leftOut: 0, counts: { trash: 1 } });
    expect(plan([g])).toMatchObject({ asked: { raw_pair: 1 }, leftOut: 1 });
  });

  it("a group picked by hand keeps that photo and the others follow the rule", () => {
    const a = pair("a");
    const p = plan([a, pair("b")], { hand: new Map([[keyOf(a), "a2"]]) });
    expect(p.takes.map((t) => t.pick.fate)).toEqual([{ a1: "trash", a2: "keep" }, { b1: "keep", b2: "trash" }]);
  });

  it("a group without a RAW is counted and left alone", () => {
    const p = plan([pair("a", ["lined_up"]), group([raw("r", ["j"]), photo("j")])], { rule: "raw" });
    expect(taken(p)).toEqual(["r"]);
    expect(p.asked).toEqual({});
    expect(p).toMatchObject({ withoutRaw: 1, leftOut: 0 });
  });

  it("a group from which nothing would go is taken only when every photo is kept", () => {
    const alone = group([photo("a"), photo("b")]);
    expect(plan([alone]).takes).toEqual([]);
    expect(taken(plan([alone], { rule: "all" }))).toEqual(["a"]);
  });
});
