import { type ReactNode, useState } from "react";
import type { LessCertain, SimilarKind } from "../api/queries";
import type { SimilarGroup, SimilarPage } from "../api/shapes";
import { t } from "../i18n";
import { Menu, menuEntry } from "../screens/viewer/Menu";
import { useWide } from "../shell/useWide";
import { Button, progressBar } from "../ui";
import { ChevronDownIcon } from "../ui/icons";
import { isRaw, type Rule } from "./choice";
import { ManyDialog } from "./ManyDialog";
import { useManyRun } from "./run";

type Label = "similar.keepRecommended" | "similar.keepLargest" | "similar.keepSmallest" | "similar.keepBest" | "similar.keepSharpest" | "similar.keepRaw" | "similar.keepAll";
type Act = [Rule, Label];

const COPIES: Act[] = [
  ["recommended", "similar.keepRecommended"],
  ["largest", "similar.keepLargest"],
  ["smallest", "similar.keepSmallest"],
  ["best", "similar.keepBest"],
  ["raw", "similar.keepRaw"],
  ["all", "similar.keepAll"],
];
// Of similar shots the recommended one is the sharpest, so it has one button.
const SHOTS: Act[] = [
  ["best", "similar.keepSharpest"],
  ["largest", "similar.keepLargest"],
  ["smallest", "similar.keepSmallest"],
  ["all", "similar.keepAll"],
];

/** The buttons that settle many groups, their dialog, and the line while it runs. `filter` stands at its right. */
export function ManyBar({
  slug,
  kind,
  only,
  page,
  ticked,
  filter,
  onUntick,
}: {
  slug: string;
  kind: SimilarKind;
  only: LessCertain | undefined;
  page: SimilarPage;
  ticked: readonly SimilarGroup[];
  filter: ReactNode;
  onUntick: () => void;
}): ReactNode {
  const wide = useWide();
  const { run, stop } = useManyRun();
  // What was pressed, with the groups ticked then.
  const [asked, setAsked] = useState<{ rule: Rule; label: Label; ticked: readonly SimilarGroup[] } | null>(null);
  // A run does not begin while another one runs or is taken back.
  const busy = run?.phase === "running" || run?.phase === "undoing";
  const going = run !== null && run.slug === slug && run.phase === "running" && run.total > 1 ? run : null;
  const hasRaw = page.less_certain.raw_pair !== 0 || ticked.some((group) => group.photos.some(isRaw));
  const acts = kind === "shots" ? SHOTS : COPIES.filter(([rule]) => rule !== "raw" || hasRaw);
  const where = ticked.length > 0 ? t("similar.inTicked", { count: ticked.length }) : t("similar.inAll", { count: page.total });
  const named = (label: Label) => t("similar.actsIn", { act: t(label), where });
  const ask = (rule: Rule, label: Label) => setAsked({ rule, label, ticked });
  const right =
    ticked.length > 0 ? (
      <Button variant="bare" onClick={onUntick}>
        {t("similar.untick")}
      </Button>
    ) : (
      filter
    );

  return (
    // Under the page's toolbar, so that the buttons are there wherever the list is.
    <div className="sticky top-13 z-10 flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 rounded-xl bg-group px-3 py-2.25">
      {going !== null ? (
        <>
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <span data-format className="font-semibold">
              {t("similar.running", { done: going.done, count: going.total })}
            </span>
            <progress aria-label={t("similar.settledBar")} max={going.total} value={going.done} className={`${progressBar} w-full`} />
          </div>
          <Button onClick={stop}>{t("similar.stop")}</Button>
        </>
      ) : wide ? (
        <>
          <span data-format className="font-semibold whitespace-nowrap">
            {where}
          </span>
          <div className="flex min-w-0 flex-wrap gap-1.5">
            {acts.map(([rule, label], at) => (
              <Button key={rule} variant={at === 0 ? "go" : "plain"} disabled={busy} aria-label={named(label)} onClick={() => ask(rule, label)}>
                {t(label)}
              </Button>
            ))}
          </div>
          <span className="flex-1" />
          {right}
        </>
      ) : (
        <>
          <Menu
            label={where}
            icon={
              <>
                <span data-format>{where}</span>
                <ChevronDownIcon />
              </>
            }
            // Wide enough for the menu, which opens toward the left from the button's right edge.
            className="inline-flex min-h-11 min-w-52 cursor-pointer items-center justify-center gap-1.5 rounded-full border border-transparent bg-accent px-4 font-semibold text-on-accent"
          >
            {(close) =>
              acts.map(([rule, label]) => (
                <button
                  key={rule}
                  type="button"
                  role="menuitem"
                  disabled={busy}
                  aria-label={named(label)}
                  onClick={() => {
                    close();
                    ask(rule, label);
                  }}
                  className={menuEntry}
                >
                  {t(label)}
                </button>
              ))
            }
          </Menu>
          <span className="flex-1" />
          {right}
        </>
      )}
      {asked !== null ? (
        <ManyDialog
          slug={slug}
          kind={kind}
          only={only}
          rule={asked.rule}
          label={t(asked.label)}
          ticked={asked.ticked}
          external={page.external}
          onClose={() => setAsked(null)}
          onStarted={() => {
            setAsked(null);
            onUntick();
          }}
        />
      ) : null}
    </div>
  );
}
