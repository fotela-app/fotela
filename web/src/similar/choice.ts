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

const LESS_CERTAIN: readonly LessCertain[] = ["lined_up", "same_second", "kept_before", "raw_pair", "not_measured"];

/** A group with other photos is another group. */
export function keyOf(group: SimilarGroup): string {
  return group.photos.map((photo) => photo.asset_id).sort().join(" ");
}

export function isRaw(photo: SimilarPhoto): boolean {
  return photo.mime === "image/x-adobe-dng";
}

export function matchesDirectly(group: SimilarGroup, a: string, b: string): boolean {
  // Similar shots were all compared with the first shot.
  if (a === b || group.kind === "shots") return true;
  const names = (from: string, to: string) => group.photos.some((photo) => photo.asset_id === from && photo.matches?.some((match) => match.asset_id === to) === true);
  return names(a, b) || names(b, a);
}

/** The photos named stay; what matches one of them directly goes. */
function keeping(group: SimilarGroup, kept: readonly string[]): Record<string, Fate> {
  return Object.fromEntries(
    group.photos.map(({ asset_id }): [string, Fate] => {
      if (kept.includes(asset_id)) return [asset_id, "keep"];
      return [asset_id, kept.some((id) => matchesDirectly(group, id, asset_id)) ? "trash" : "stay"];
    }),
  );
}

/** Whether the sharpest of similar shots is known. It is not where a photo cannot be measured, as a RAW cannot. */
export function knowsSharpest(group: SimilarGroup): boolean {
  return !group.less_certain.includes("not_measured");
}

/** The choice a group begins with. Where the sharpest is not known, the server's best is the largest. */
export function firstRule(group: SimilarGroup): Rule {
  if (group.kind !== "shots") return "recommended";
  return knowsSharpest(group) ? "best" : "largest";
}

export function pickBy(group: SimilarGroup, rule: Rule): Pick | null {
  if (rule === "all") return { rule, fate: Object.fromEntries(group.photos.map((photo): [string, Fate] => [photo.asset_id, "keep"])) };
  if (rule === "raw") {
    const raws = group.photos.filter(isRaw).map((photo) => photo.asset_id);
    return raws.length === 0 ? null : { rule, fate: keeping(group, raws) };
  }
  return { rule, fate: keeping(group, [group.choices[rule]]) };
}

export function pickOne(group: SimilarGroup, assetId: string): Pick {
  return { fate: keeping(group, [assetId]) };
}

const AFTER_PRESS: Record<Fate, Fate> = { trash: "keep", keep: "stay", stay: "trash" };

/** `null` when no photo would be kept. */
export function pressed(_group: SimilarGroup, pick: Pick, assetId: string): Pick | null {
  const was = pick.fate[assetId];
  if (was === undefined) return null;
  const fate = { ...pick.fate, [assetId]: AFTER_PRESS[was] };
  return Object.values(fate).includes("keep") ? { fate } : null;
}

export function countsOf(group: SimilarGroup, pick: Pick): Counts {
  const counts: Counts = { keep: 0, trash: 0, stay: 0, faces: 0, videos: 0, bytes: 0 };
  const keptVideo = group.photos.some((photo) => photo.video && pick.fate[photo.asset_id] === "keep");
  for (const photo of group.photos) {
    const fate = pick.fate[photo.asset_id] ?? "stay";
    counts[fate] += 1;
    if (fate !== "trash") continue;
    if (photo.named_faces > 0) counts.faces += 1;
    if (photo.video && !keptVideo) counts.videos += 1;
    counts.bytes += photo.bytes;
  }
  return counts;
}

export function keepOf(group: SimilarGroup, pick: Pick, merge: boolean, opId: string): KeepGroup {
  const those = (fate: Fate) => group.photos.map((photo) => photo.asset_id).filter((id) => pick.fate[id] === fate);
  const keep = those("keep");
  const trash = those("trash");
  // With several kept, which of them should gain what the others had would be a guess.
  return { op_id: opId, keep, trash, merge: merge && keep.length === 1 && trash.length > 0, decided: group.decided };
}

export function planMany(
  groups: readonly SimilarGroup[],
  o: { rule: Rule; meant: "all" | LessCertain | undefined; include: ReadonlySet<LessCertain>; hand: ReadonlyMap<string, string> },
): Plan {
  const plan: Plan = { takes: [], asked: {}, leftOut: 0, withoutRaw: 0, counts: { keep: 0, trash: 0, stay: 0, faces: 0, videos: 0, bytes: 0 } };
  const asks = (kind: LessCertain) => o.meant !== "all" && o.meant !== kind && !(kind === "raw_pair" && o.rule === "raw") && !(kind === "not_measured" && o.rule !== "best");
  for (const group of groups) {
    const byHand = o.hand.get(keyOf(group));
    const pick = byHand === undefined ? pickBy(group, o.rule) : pickOne(group, byHand);
    if (pick === null) {
      plan.withoutRaw += 1;
      continue;
    }
    const counts = countsOf(group, pick);
    // Before the kinds are counted: including one could not bring such a group in.
    if (counts.trash === 0 && o.rule !== "all") continue;
    const asked = LESS_CERTAIN.filter((kind) => group.less_certain.includes(kind) && asks(kind));
    for (const kind of asked) plan.asked[kind] = (plan.asked[kind] ?? 0) + 1;
    if (asked.some((kind) => !o.include.has(kind))) {
      plan.leftOut += 1;
      continue;
    }
    plan.takes.push({ group, pick });
    for (const key of Object.keys(counts) as (keyof Counts)[]) plan.counts[key] += counts[key];
  }
  return plan;
}
