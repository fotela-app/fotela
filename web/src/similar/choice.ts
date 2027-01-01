// What a choice means for each photo of a group, and for many groups at once.
import type { KeepGroup, LessCertain } from "../api/queries";
import type { SimilarGroup, SimilarPhoto } from "../api/shapes";

export type Rule = "recommended" | "largest" | "smallest" | "best" | "raw" | "all";
export type Fate = "keep" | "trash" | "stay";
/** What happens to each photo of a group, by its id, and the choice it comes from while nothing was changed by hand. */
export type Pick = { rule?: Rule; fate: Readonly<Record<string, Fate>> };
export type Counts = { keep: number; trash: number; stay: number; faces: number; videos: number; bytes: number };
export type Take = { group: SimilarGroup; pick: Pick };
export type Plan = { takes: Take[]; asked: Partial<Record<LessCertain, number>>; leftOut: number; withoutRaw: number; counts: Counts };

const missing = () => new Error("not written yet");

export function keyOf(_group: SimilarGroup): string {
  throw missing();
}

export function isRaw(_photo: SimilarPhoto): boolean {
  throw missing();
}

export function matchesDirectly(_group: SimilarGroup, _a: string, _b: string): boolean {
  throw missing();
}

export function pickBy(_group: SimilarGroup, _rule: Rule): Pick | null {
  throw missing();
}

export function pickOne(_group: SimilarGroup, _assetId: string): Pick {
  throw missing();
}

export function pressed(_group: SimilarGroup, _pick: Pick, _assetId: string): Pick | null {
  throw missing();
}

export function countsOf(_group: SimilarGroup, _pick: Pick): Counts {
  throw missing();
}

export function keepOf(_group: SimilarGroup, _pick: Pick, _merge: boolean, _opId: string): KeepGroup {
  throw missing();
}

export function planMany(
  _groups: readonly SimilarGroup[],
  _o: { rule: Rule; meant: "all" | LessCertain | undefined; include: ReadonlySet<LessCertain>; hand: ReadonlyMap<string, string> },
): Plan {
  throw missing();
}
