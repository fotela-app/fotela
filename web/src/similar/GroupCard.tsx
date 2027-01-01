import { useEffect, useId, useRef, useState } from "react";
import type { SimilarGroup, SimilarPhoto } from "../api/shapes";
import { formatBytes, formatMeasure, formatMoment, t, wallClock } from "../i18n";
import { useWide } from "../shell/useWide";
import { Button, CheckIcon, EllipsisIcon, Segmented, TrashIcon } from "../ui";
import { countsOf, isRaw, keyOf, knowsSharpest, matchesDirectly, pickBy, pickOne, pressed, type Fate, type Pick, type Rule } from "./choice";
import { Compare } from "./Compare";

type Choice = Extract<Rule, "recommended" | "largest" | "smallest" | "best">;

const CHOICES = [
  ["recommended", "similar.ruleRecommended"],
  ["largest", "similar.ruleLargest"],
  ["smallest", "similar.ruleSmallest"],
  ["best", "similar.ruleBest"],
] as const;
// Of similar shots the recommended one is the sharpest, so it has one button.
const SHARPEST = ["best", "similar.ruleSharpest"] as const;
const SHOT_CHOICES = [
  SHARPEST,
  ["largest", "similar.ruleLargest"],
  ["smallest", "similar.ruleSmallest"],
] as const;

const REASONS = {
  most_detail: "similar.reasonMostDetail",
  raw: "similar.reasonRaw",
  has_details: "similar.reasonHasDetails",
  has_video: "similar.reasonHasVideo",
  whole_picture: "similar.reasonWholePicture",
  sharpest: "similar.reasonSharpest",
  only_difference_is_size: "similar.reasonSize",
  imported_first: "similar.reasonImportedFirst",
} as const;

const KINDS = {
  lined_up: "similar.linedUp",
  same_second: "similar.sameSecond",
  kept_before: "similar.keptBefore",
  raw_pair: "similar.rawPair",
  not_measured: "similar.notMeasured",
} as const;

const FATES = { keep: "similar.keep", trash: "similar.toTrash", stay: "similar.stays" } as const;
const FATE_ICONS = { keep: CheckIcon, trash: TrashIcon, stay: EllipsisIcon };

const chip = "rounded-full px-2 py-0.5 text-xs whitespace-nowrap";
const badge = "absolute top-1.75 left-1.75 rounded-full bg-badge px-2 py-0.5 text-xs text-on-badge";

const area = (photo: SimilarPhoto) => (photo.width ?? 0) * (photo.height ?? 0);

function megapixels(pixels: number): string {
  const mp = pixels / 1e6;
  return t("similar.megapixels", { n: formatMeasure(mp >= 10 ? Math.round(mp) : Math.round(mp * 10) / 10) });
}

/** The seconds between the first and the last photo, of those with a time. */
function secondsWithin(group: SimilarGroup): number | null {
  const times = group.photos.flatMap((photo) => wallClock(photo.captured)?.getTime() ?? []);
  return times.length < 2 ? null : Math.round((Math.max(...times) - Math.min(...times)) / 1000);
}

/** The warnings of one photo, in words. */
function warningsOf(group: SimilarGroup, pick: Pick, photo: SimilarPhoto): string[] {
  const fate = pick.fate[photo.asset_id];
  const kept = group.photos.filter((one) => pick.fate[one.asset_id] === "keep");
  const said: string[] = [];
  if (fate === "trash" && photo.video && !kept.some((one) => one.video)) said.push(t("similar.videoGoes"));
  if (fate === "trash" && photo.named_faces > 0) said.push(t("similar.facesStay", { count: photo.named_faces }));
  if (fate !== "keep" && !kept.some((one) => matchesDirectly(group, one.asset_id, photo.asset_id))) said.push(t("similar.onlyThroughAnother"));
  if ((photo.kept_with?.length ?? 0) > 0) said.push(t("similar.keptTogether"));
  else if (group.photos.some((one) => (one.kept_with?.length ?? 0) > 0)) said.push(t("similar.newSince"));
  return said;
}

type PhotoProps = { group: SimilarGroup; pick: Pick; photo: SimilarPhoto; narrow: boolean; onLook: () => void; onFate: () => void };

function PhotoCard({ group, pick, photo, narrow, onLook, onFate }: PhotoProps) {
  const [failed, setFailed] = useState<string | null>(null);
  // The preview's own shape, which is already the right way up.
  const [shape, setShape] = useState<string>();
  const fate: Fate = pick.fate[photo.asset_id] ?? "stay";
  const FateIcon = FATE_ICONS[fate];
  const name = photo.name ?? t("similar.noName");
  const shots = group.kind === "shots";
  const chips = (!shots ? CHOICES : knowsSharpest(group) ? [SHARPEST] : []).filter(([rule]) => group.choices[rule] === photo.asset_id);
  const moment = photo.captured === undefined ? null : formatMoment(photo.captured);
  const size = formatBytes(photo.bytes);
  return (
    <li data-fate={fate} className={`flex flex-none snap-start flex-col items-start gap-1 ${narrow ? "w-47" : "w-62.5"}`}>
      <button
        type="button"
        aria-label={t("similar.lookLarge", { name })}
        onClick={onLook}
        style={{ aspectRatio: shape ?? (area(photo) > 0 ? `${photo.width} / ${photo.height}` : "3 / 2") }}
        className={`relative block w-full cursor-pointer overflow-hidden rounded border-0 bg-tile p-0 ${fate === "keep" ? "outline-3 outline-offset-2 outline-accent" : ""}`}
      >
        {failed === photo.v ? null : (
          <img
            loading="lazy"
            decoding="async"
            alt=""
            src={`/t/${photo.asset_id}/1440?v=${photo.v}`}
            onError={() => setFailed(photo.v)}
            onLoad={({ currentTarget: { naturalWidth, naturalHeight } }) => {
              if (naturalWidth > 0 && naturalHeight > 0) setShape(`${naturalWidth} / ${naturalHeight}`);
            }}
            className={`block size-full object-contain ${fate === "trash" ? "opacity-50" : ""}`}
          />
        )}
        {isRaw(photo) ? <span className={badge}>{t("similar.raw")}</span> : photo.video ? <span className={badge}>{t("similar.live")}</span> : null}
      </button>
      <Button
        variant={fate === "keep" ? "go" : "plain"}
        aria-pressed={fate === "keep"}
        aria-label={t("similar.fateOf", { name, fate: t(FATES[fate]) })}
        onClick={onFate}
        className={`mt-1.5 ${fate === "trash" ? "text-danger!" : ""}`}
      >
        <FateIcon size={14} />
        {t(FATES[fate])}
      </Button>
      <div className="flex min-h-5 min-w-0 flex-wrap gap-1">
        {chips.map(([rule, label]) => (
          <span key={rule} className={`${chip} ${rule === "recommended" || shots ? "bg-tint font-semibold text-tint-ink" : "bg-field"}`}>
            {t(label)}
          </span>
        ))}
      </div>
      <div className="min-w-0 self-stretch wrap-anywhere">
        <p data-format className="m-0 font-semibold">
          {area(photo) > 0 ? t("similar.facts", { megapixels: megapixels(area(photo)), size }) : size}
        </p>
        {photo.width === undefined || photo.height === undefined ? null : (
          <p data-format className="m-0 text-muted">
            {t("similar.pixels", { width: formatMeasure(photo.width), height: formatMeasure(photo.height) })}
          </p>
        )}
        <p translate={photo.name === undefined ? undefined : "no"} className="m-0">
          {name}
        </p>
        <p data-format className={`m-0 ${moment === null ? "text-muted" : ""}`}>
          {moment ?? t("similar.noDate")}
        </p>
        <p translate={photo.camera === undefined ? undefined : "no"} className={`m-0 ${photo.camera === undefined ? "text-muted" : ""}`}>
          {photo.camera ?? t("similar.noCamera")}
        </p>
        {warningsOf(group, pick, photo).map((warning) => (
          <p key={warning} data-format className="m-0 text-warn-ink before:mr-1.5 before:inline-block before:size-1.5 before:rounded-full before:bg-attention before:align-middle">
            {warning}
          </p>
        ))}
      </div>
    </li>
  );
}

/** One group: its photos, what happens to each of them, and the buttons that settle it. */
export function GroupCard({
  slug,
  group,
  pick,
  external,
  ticked,
  merge,
  busy,
  onTick,
  onPick,
  onMerge,
  onSettle,
}: {
  slug: string;
  group: SimilarGroup;
  pick: Pick;
  /** The files are in an external library. */
  external: boolean;
  ticked: boolean;
  /** One setting for the whole page. */
  merge: boolean;
  /** A run is under way. */
  busy: boolean;
  onTick: () => void;
  onPick: (pick: Pick) => void;
  onMerge: (merge: boolean) => void;
  onSettle: (pick: Pick) => void;
}) {
  const id = useId();
  const wide = useWide();
  // The photo the comparison was opened from.
  const [comparing, setComparing] = useState<string | null>(null);
  const [oneHasToStay, setOneHasToStay] = useState(false);
  const shots = group.kind === "shots";
  const { keep, trash, bytes } = countsOf(group, pick);
  const mergeable = keep === 1 && trash > 0;

  const change = (next: Pick) => {
    setOneHasToStay(false);
    onPick(next);
  };
  const press = (assetId: string) => {
    const next = pressed(group, pick, assetId);
    if (next === null) setOneHasToStay(true);
    else change(next);
  };

  // A phone shows one photo and a bit: it starts at the kept one.
  const row = useRef<HTMLUListElement>(null);
  const keptAt = group.photos.findIndex((photo) => pick.fate[photo.asset_id] === "keep");
  const start = useRef(keptAt);
  useEffect(() => {
    const list = row.current;
    const first = list?.firstElementChild;
    const kept = list?.children[start.current];
    if (wide || !list || !(first instanceof HTMLElement) || !(kept instanceof HTMLElement)) return;
    list.scrollLeft = kept.offsetLeft - first.offsetLeft;
  }, [wide]);

  const labelled = group.label === "raw_and_jpeg";
  // The label says so already.
  const kinds = (Object.keys(KINDS) as (keyof typeof KINDS)[]).filter((kind) => group.less_certain.includes(kind) && !(labelled && kind === "raw_pair"));
  const reason = !shots && Object.hasOwn(REASONS, group.reason) ? REASONS[group.reason as keyof typeof REASONS] : undefined;
  const seconds = shots ? secondsWithin(group) : null;
  const most = Math.max(...group.photos.map(area));
  const kept = group.photos[keptAt];
  const loses =
    mergeable && kept !== undefined && area(kept) > 0 && area(kept) < most * 0.9 && group.choices.best !== kept.asset_id
      ? t("similar.loses", { kept: megapixels(area(kept)), lost: megapixels(most) })
      : null;
  const notes = [
    labelled && group.photos.some((photo) => isRaw(photo) && pick.fate[photo.asset_id] === "keep") ? t("similar.ownVersion") : null,
    loses,
    external ? t("similar.externalStay") : null,
  ].filter((note) => note !== null);
  const choices = !shots ? CHOICES : knowsSharpest(group) ? SHOT_CHOICES : SHOT_CHOICES.filter((choice) => choice !== SHARPEST);

  return (
    <section data-group={keyOf(group)} aria-labelledby={`${id}-count ${id}-name`} className="min-w-0 border-t border-line py-4.5 first:border-t-0">
      <header className="mb-2.5 flex min-w-0 flex-wrap items-center gap-x-2.25 gap-y-1">
        <label className="-ml-3 inline-flex size-11 flex-none items-center justify-center rail:pointer-fine:ml-0 rail:pointer-fine:size-7">
          <input type="checkbox" checked={ticked} onChange={onTick} aria-label={t("similar.tick", { count: group.photos.length })} className="size-5 accent-accent rail:pointer-fine:size-4" />
        </label>
        <h2 id={`${id}-count`} tabIndex={-1} data-format className="m-0 scroll-mt-36 text-md font-bold">
          {t("similar.photos", { count: group.photos.length })}
        </h2>
        <span id={`${id}-name`} translate={group.photos[0]?.name === undefined ? undefined : "no"} className="sr-only">
          {group.photos[0]?.name ?? t("similar.noName")}
        </span>
        {labelled ? <span className={`${chip} border border-line`}>{t("similar.rawPair")}</span> : null}
        {kinds.map((kind) => (
          <span key={kind} className={`${chip} border border-line`}>
            {t(KINDS[kind])}
          </span>
        ))}
        {reason === undefined ? null : <span className="min-w-0 text-muted">{t("similar.recommended", { reason: t(reason) })}</span>}
        {seconds === null ? null : (
          <span data-format className="text-muted">
            {t("similar.within", { count: seconds })}
          </span>
        )}
        {external || bytes === 0 ? null : (
          <span data-format className="ml-auto text-muted">
            {t("similar.frees", { size: formatBytes(bytes) })}
          </span>
        )}
      </header>
      <ul ref={row} className="m-0 -mx-1.5 flex min-w-0 list-none snap-x scroll-px-1.5 items-start gap-4 overflow-x-auto p-1.5">
        {group.photos.map((photo) => (
          <PhotoCard
            key={photo.asset_id}
            group={group}
            pick={pick}
            photo={photo}
            narrow={group.photos.length >= 4}
            onLook={() => setComparing(photo.asset_id)}
            onFate={() => press(photo.asset_id)}
          />
        ))}
      </ul>
      <output className="block text-warn-ink">{oneHasToStay ? t("similar.oneHasToStay") : ""}</output>
      {notes.map((note) => (
        <p key={note} data-format className="m-0 mt-2 text-muted">
          {note}
        </p>
      ))}
      <footer className="mt-3.5 flex min-w-0 flex-wrap items-center gap-x-3.5 gap-y-3">
        <Segmented
          uneven
          label={t("similar.which")}
          value={pick.rule as Choice | undefined}
          options={choices.map(([value, label]) => ({ value, label: t(label) }))}
          onChange={(rule) => change(pickBy(group, rule)!)}
        />
        <label className={`flex min-h-11 min-w-0 items-center gap-2 ${mergeable ? "" : "text-muted"}`}>
          <input
            type="checkbox"
            checked={merge && mergeable}
            disabled={!mergeable}
            onChange={(event) => onMerge(event.target.checked)}
            aria-label={t("similar.merge")}
            aria-describedby={`${id}-merge`}
            className="size-4 flex-none accent-accent"
          />
          <span className="min-w-0">
            {t("similar.merge")}
            <span id={`${id}-merge`} className="block text-xs text-muted">
              {t(mergeable ? "similar.mergeHint" : "similar.mergeOne")}
            </span>
          </span>
        </label>
        <div className="ml-auto flex min-w-0 flex-wrap justify-end gap-1.5">
          <Button variant={trash > 0 ? "plain" : "go"} disabled={busy} onClick={() => onSettle(pickBy(group, "all")!)}>
            {t("similar.keepAll")}
          </Button>
          {trash > 0 ? (
            <Button variant="go" data-format disabled={busy} onClick={() => onSettle(pick)}>
              {t("similar.moveN", { count: trash })}
            </Button>
          ) : null}
        </div>
      </footer>
      {comparing === null ? null : (
        <Compare slug={slug} group={group} pick={pick} at={comparing} onKeep={(assetId) => change(pickOne(group, assetId))} onClose={() => setComparing(null)} />
      )}
    </section>
  );
}
