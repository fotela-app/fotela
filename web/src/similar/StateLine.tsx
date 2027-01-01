import type { ReactNode } from "react";
import type { SimilarState } from "../api/shapes";
import { formatAgo, t } from "../i18n";
import { CheckIcon, ClockIcon, DuplicatesIcon, FolderIcon, LaterIcon, progressBar } from "../ui";

const HOUR = 3600;

/** About how long is left: in minutes under two hours, in hours under two days, else in days. */
function timeLeft(seconds: number): string {
  if (seconds < 2 * HOUR) return t("similar.minutesLeft", { count: Math.max(1, Math.ceil(seconds / 60)) });
  if (seconds < 48 * HOUR) return t("similar.hoursLeft", { count: Math.round(seconds / HOUR) });
  return t("similar.daysLeft", { count: Math.round(seconds / HOUR / 24) });
}

/** What keeps cropped copies and similar shots from being looked for; nothing for a reason this page does not know. */
function limit(limited: SimilarState["limited"]): string | undefined {
  const count = limited?.photos ?? 0;
  switch (limited?.reason) {
    case "search_off":
      return t("similar.noSearch");
    case "search_paused":
      return t("similar.searchPaused", { count });
    case "search_waiting":
      return t("similar.searchAway", { count });
    case "search_passed_over":
      return t("similar.searchPassed", { count });
    case "model_unmeasured":
      return t("similar.modelUnmeasured");
    default:
      return undefined;
  }
}

type Line = {
  icon: ReactNode;
  ink: string;
  bold: string;
  /** The bold words without their numbers: what a screen reader is told. */
  said: string;
  quiet?: string | undefined;
  /** A line of its own. */
  under?: string | undefined;
  bar?: boolean;
};

function waiting({ waiting }: SimilarState): Line {
  const line = (bold: string, ink = "text-muted", quiet?: string): Line => ({ icon: <LaterIcon />, ink, bold, said: bold, quiet, bar: true });
  switch (waiting?.reason) {
    case "search_indexing":
      return { ...line(t("similar.waitSearch", { count: waiting.photos ?? 0 }), "text-muted", t("similar.waitSearchHint")), said: t("similar.waitSearchNow") };
    case "faces":
      return line(t("similar.waitFaces"));
    case "backup":
      return line(t("similar.waitBackup"));
    case "look_only":
      return line(t("similar.waitLookOnly"), "text-attention");
    case "disk_full":
      return line(t("similar.waitDisk"), "text-attention", t("similar.waitDiskHint"));
    default:
      return line(t("similar.waitOther"));
  }
}

const STEPS: Partial<Record<string, readonly ["similar.comparing" | "similar.measuring", "similar.comparingNow" | "similar.measuringNow"]>> = {
  comparing: ["similar.comparing", "similar.comparingNow"],
  measuring: ["similar.measuring", "similar.measuringNow"],
};

function lineOf(state: SimilarState): Line {
  const { progress } = state;
  switch (state.state) {
    case "looking": {
      const [step, now] = STEPS[state.step ?? ""] ?? (["similar.looking", "similar.lookingNow"] as const);
      const said = t(now);
      const looking = { icon: <DuplicatesIcon />, ink: "text-muted", said, under: limit(state.limited) };
      if (progress === undefined) return { ...looking, bold: said };
      const numbers = { done: progress.done, total: progress.total };
      return {
        ...looking,
        bold: t(step, numbers),
        quiet: state.seconds_left === undefined ? undefined : timeLeft(state.seconds_left),
        bar: true,
      };
    }
    case "paused":
      return {
        icon: <ClockIcon />,
        ink: "text-muted",
        bold: progress === undefined ? t("similar.pausedNow") : t("similar.paused", { count: Math.max(0, progress.total - progress.done) }),
        said: t("similar.pausedNow"),
        under: limit(state.limited),
        bar: true,
      };
    case "waiting":
      return waiting(state);
    case "done": {
      const unread = progress?.passed_over ?? 0;
      const quiet = [
        state.last_looked === undefined ? undefined : t("similar.lastLooked", { ago: formatAgo(state.last_looked) }),
        unread === 0 ? undefined : t("similar.unread", { count: unread }),
        limit(state.limited),
      ].filter((one) => one !== undefined);
      return { icon: <CheckIcon />, ink: "text-good", bold: t("similar.upToDate"), said: t("similar.upToDate"), quiet: quiet.join(" ") };
    }
    default: {
      const out = state.external_left_out === true;
      const bold = out ? t("similar.leftOutExternal") : t("similar.off");
      return { icon: out ? <FolderIcon /> : <DuplicatesIcon />, ink: "text-muted", bold, said: bold };
    }
  }
}

/** One line: how far the looking is, with its bar. `action` stands at its right. */
export function StateLine({ state, action }: { state: SimilarState; action?: ReactNode }): ReactNode {
  const { icon, ink, bold, said, quiet, under, bar } = lineOf(state);
  const { progress } = state;
  return (
    <div className="flex min-w-0 items-center gap-3 py-2">
      <span className={`flex flex-none ${ink}`}>{icon}</span>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        {/* The numbers change every few seconds, so they stand outside what is announced. */}
        <output className="sr-only">{said}</output>
        <p className="flex min-w-0 flex-wrap gap-x-2.5 wrap-anywhere" data-format>
          <span className="font-semibold">{bold}</span>
          {quiet === undefined || quiet === "" ? null : <span className="text-muted">{quiet}</span>}
        </p>
        {under === undefined ? null : (
          <p className="text-xs wrap-anywhere text-muted" data-format>
            {under}
          </p>
        )}
        {bar === true && progress !== undefined ? (
          <progress aria-label={bold} className={`${progressBar} w-full rail:max-w-105`} value={Math.min(progress.done, progress.total)} max={Math.max(progress.total, 1)} />
        ) : null}
      </div>
      {action === undefined || action === null ? null : <div className="flex flex-none">{action}</div>}
    </div>
  );
}
