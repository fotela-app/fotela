// What one button for many groups will do, said before anything is sent.
import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { LessCertain, SimilarKind } from "../api/queries";
import type { SimilarGroup, SimilarPhoto } from "../api/shapes";
import { formatBytes, formatMeasure, t, type MessageKey } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog, Disclosure, Row, rowLook, Rows, Switch } from "../ui";
import { keyOf, planMany, type Rule, type Take } from "./choice";
import { readGroups, useManyRun } from "./run";

/** How many groups "See what is kept" draws at a time, so that thousands do not stop the page. */
const DRAWN = 40;

const ASK = {
  recommended: "similar.askRecommended",
  largest: "similar.askLargest",
  smallest: "similar.askSmallest",
  best: "similar.askBest",
  raw: "similar.askRaw",
  all: "similar.askAll",
} as const satisfies Record<Rule, MessageKey>;

const LESS_CERTAIN = [
  ["lined_up", "similar.askLinedUp"],
  ["same_second", "similar.askSameSecond"],
  ["kept_before", "similar.askKeptBefore"],
  ["raw_pair", "similar.askRawPair"],
  ["not_measured", "similar.askNotMeasured"],
] as const;

function sizeOf(photo: SimilarPhoto): string {
  if (photo.width === undefined || photo.height === undefined) return formatBytes(photo.bytes);
  const megapixels = (photo.width * photo.height) / 1e6;
  return t("similar.megapixels", { n: formatMeasure(megapixels >= 10 ? Math.round(megapixels) : Math.round(megapixels * 10) / 10) });
}

/** One group of "See what is kept": small pictures, and a press on another keeps that one. */
function Seen({ take: { group, pick }, changed, onKeep }: { take: Take; changed: boolean; onKeep: (assetId: string) => void }) {
  const kept = group.photos.filter((photo) => pick.fate[photo.asset_id] === "keep");
  return (
    <li className="flex min-w-0 flex-wrap items-center gap-2.25">
      {group.photos.map((photo) => {
        const fate = pick.fate[photo.asset_id];
        const keep = fate === "keep";
        return (
          <button
            key={photo.asset_id}
            type="button"
            translate="no"
            aria-pressed={keep}
            aria-label={t("similar.keepNamed", { name: photo.name ?? t("similar.noName") })}
            onClick={() => {
              if (!keep || kept.length > 1) onKeep(photo.asset_id);
            }}
            className="flex w-21 cursor-pointer flex-col items-center gap-1 border-0 bg-transparent p-0"
          >
            <img
              loading="lazy"
              decoding="async"
              alt=""
              src={`/t/${photo.asset_id}/256?v=${photo.v}`}
              className={`h-14 w-full rounded-[5px] bg-tile object-cover ${keep ? "outline-2 outline-offset-1 outline-accent" : ""} ${fate === "trash" ? "opacity-50" : ""}`}
            />
            <span data-format className={`text-xs ${keep ? "font-semibold text-accent" : "text-muted"}`}>
              {keep ? t("similar.keep") : sizeOf(photo)}
            </span>
          </button>
        );
      })}
      {changed ? <span className="rounded-full bg-field px-2 py-0.5 text-xs text-muted">{t("similar.changedByYou")}</span> : null}
    </li>
  );
}

function SeenList({ takes, hand, onKeep }: { takes: Take[]; hand: ReadonlyMap<string, string>; onKeep: (key: string, assetId: string) => void }) {
  const [shown, setShown] = useState(DRAWN);
  const sentinel = useRef<HTMLLIElement>(null);
  const more = takes.length > shown;
  useEffect(() => {
    const element = sentinel.current;
    if (!more || !element) return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) setShown((was) => was + DRAWN);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [more, shown]);
  return (
    <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
      {takes.slice(0, shown).map((take) => {
        const key = keyOf(take.group);
        return <Seen key={key} take={take} changed={hand.has(key)} onKeep={(assetId) => onKeep(key, assetId)} />;
      })}
      {more ? <li ref={sentinel} aria-hidden="true" className="h-px" /> : null}
    </ul>
  );
}

/** With `ticked` empty every group of the list is read first, so that "all" is what is there now. */
export function ManyDialog({
  slug,
  kind,
  only,
  rule,
  label,
  ticked,
  external,
  onClose,
  onStarted,
}: {
  slug: string;
  kind: SimilarKind;
  only: LessCertain | undefined;
  rule: Rule;
  /** The words of the button that was pressed, the title until the groups are read. */
  label: string;
  ticked: readonly SimilarGroup[];
  external: boolean;
  onClose: () => void;
  onStarted: () => void;
}) {
  const { run, start } = useManyRun();
  const [read, setRead] = useState<{ groups: readonly SimilarGroup[] } | { error: unknown } | undefined>(ticked.length > 0 ? { groups: ticked } : undefined);
  const [attempt, setAttempt] = useState(0);
  const [include, setInclude] = useState<ReadonlySet<LessCertain>>(new Set());
  const [hand, setHand] = useState<ReadonlyMap<string, string>>(new Map());
  const [merge, setMerge] = useState(true);
  const mergeHint = useId();

  useEffect(() => {
    if (ticked.length > 0) return;
    let gone = false;
    readGroups(slug, kind, only).then(
      (groups) => {
        if (!gone) setRead({ groups });
      },
      (error: unknown) => {
        if (!gone) setRead({ error });
      },
    );
    return () => {
      gone = true;
    };
  }, [slug, kind, only, ticked, attempt]);

  const meant = ticked.length > 0 ? "all" : only;
  const plan = useMemo(
    () => (read !== undefined && "groups" in read ? planMany(read.groups, { rule, meant, include, hand }) : null),
    [read, rule, meant, include, hand],
  );
  const all = rule === "all";
  const taken = plan?.takes.length ?? 0;
  const busy = run?.phase === "running" || run?.phase === "undoing";
  const title =
    plan === null ? label : t(rule === "best" && kind === "shots" ? "similar.askSharpest" : ASK[rule], { count: taken });
  const facts =
    plan === null || all || taken === 0
      ? []
      : [
          plan.counts.faces > 0 ? t("similar.manyFaces", { count: plan.counts.faces }) : null,
          plan.counts.videos > 0 ? t("similar.manyVideos", { count: plan.counts.videos }) : null,
          kind !== "shots" && plan.counts.stay > 0 ? t("similar.manyStay", { count: plan.counts.stay }) : null,
          rule === "raw" && plan.withoutRaw > 0 ? t("similar.manyNoRaw", { count: plan.withoutRaw }) : null,
          kind === "shots" ? t("similar.notCopies") : null,
        ].filter((fact) => fact !== null);
  const asked = plan === null ? [] : LESS_CERTAIN.filter(([one]) => plan.asked[one] !== undefined);

  return (
    <Dialog title={title} onClose={onClose}>
      <div className="mt-3 flex flex-col gap-3">
        {read === undefined ? <output className="block text-muted">{t("similar.reading")}</output> : null}
        {read !== undefined && "error" in read ? (
          <div className="flex flex-col items-start gap-3">
            <ErrorText error={read.error} />
            <Button
              onClick={() => {
                setRead(undefined);
                setAttempt((was) => was + 1);
              }}
            >{t("common.tryAgain")}</Button>
          </div>
        ) : null}
        {plan !== null && taken === 0 ? <p className="m-0">{t("similar.nothingToDo")}</p> : null}
        {plan !== null && taken > 0 ? (
          all ? (
            <p className="m-0">{t("similar.allHint")}</p>
          ) : (
            <>
              <p data-format className="m-0">
                <strong>
                  {external
                    ? t("similar.goesExternal", { count: plan.counts.trash })
                    : t("similar.goes", { count: plan.counts.trash, size: formatBytes(plan.counts.bytes) })}
                </strong>{" "}
                {t("similar.restorable")}
              </p>
              {external ? <p className="m-0">{t("similar.externalStay")}</p> : null}
            </>
          )
        ) : null}
        {facts.length > 0 ? (
          <ul className="m-0 flex list-disc flex-col gap-1 pl-4 marker:text-attention">
            {facts.map((fact) => (
              <li key={fact} data-format>
                {fact}
              </li>
            ))}
          </ul>
        ) : null}
        {plan !== null && !all ? (
          <Rows>
            <Row label={t("similar.merge")} hint={<span id={mergeHint}>{t("similar.mergeMany")}</span>}>
              <Switch label={t("similar.merge")} describedBy={mergeHint} checked={merge} onChange={setMerge} />
            </Row>
          </Rows>
        ) : null}
        {plan !== null && asked.length > 0 ? (
          <>
            <h3 className="m-0 text-base font-semibold">{t("similar.lessCertain")}</h3>
            <Rows>
              {asked.map(([one, words]) => (
                <label key={one} className={rowLook}>
                  <input
                    type="checkbox"
                    checked={include.has(one)}
                    onChange={(event) => {
                      const next = new Set(include);
                      if (event.target.checked) next.add(one);
                      else next.delete(one);
                      setInclude(next);
                    }}
                    className="m-0 size-4 flex-none accent-accent"
                  />
                  <span className="flex min-w-0 flex-col gap-0.5">
                    <span data-format className="break-words">
                      {t(words, { count: plan.asked[one]! })}
                    </span>
                    {one === "same_second" ? <span className="text-xs text-muted">{t("similar.sameSecondHint")}</span> : null}
                    {one === "not_measured" ? <span className="text-xs text-muted">{t("similar.notMeasuredHint")}</span> : null}
                  </span>
                </label>
              ))}
            </Rows>
          </>
        ) : null}
        {plan !== null && !all && taken > 0 ? (
          <Disclosure summary={t("similar.seeKept")}>
            <SeenList takes={plan.takes} hand={hand} onKeep={(key, assetId) => setHand(new Map(hand).set(key, assetId))} />
          </Disclosure>
        ) : null}
      </div>
      {/* The dialog scrolls; this stays at its foot, over its padding. */}
      <div className="sticky -bottom-5 -mx-5 -mb-5 flex flex-wrap items-center justify-end gap-2 bg-surface px-5 pt-3 pb-5">
        {plan !== null && plan.leftOut > 0 ? (
          <span data-format className="mr-auto text-muted max-rail:w-full">
            {t("similar.leftOut", { count: plan.leftOut })}
          </span>
        ) : null}
        <Button className="max-rail:flex-1" onClick={onClose}>
          {t("common.cancel")}
        </Button>
        {plan !== null ? (
          <Button
            variant="go"
            className="max-rail:flex-[2]"
            disabled={taken === 0 || busy}
            onClick={() => {
              void start({ slug, kind, rule, takes: plan.takes, merge: !all && merge });
              onStarted();
            }}
          >
            {all ? t("similar.keepAll") : <span data-format>{t("similar.move", { count: plan.counts.trash })}</span>}
          </Button>
        ) : null}
      </div>
    </Dialog>
  );
}
