// What is wrong with the server, decided in one place for everything that says so: the row at the foot of the
// sidebar, the sidebar of administration and the Overview.
import { type ReactNode, useEffect, useState } from "react";
import { useBackup, useSearchModel, useServerState, useWatch } from "../api/queries";
import type { Backup, SearchModel, ServerState, WatchState } from "../api/shapes";
import { formatAgo, formatInstant, formatPercent, t } from "../i18n";
import { Said } from "../screens/console/parts";
import { useAdministrator } from "./SettingsFrame";

export type AdminSection = "libraries" | "imports" | "search" | "faces" | "duplicates" | "places" | "backup" | "maintenance" | "address" | "system";
/** One thing wrong: the page it is put right on, its name, a few words for the foot of the sidebar, and a line more. */
export type Trouble = { section: AdminSection; tone: "attention" | "bad"; title: string; short: string; detail?: ReactNode };
/** What has been read of the server so far. */
export type Reads = { backup?: Backup; server?: ServerState; search?: SearchModel; watch?: WatchState };

type State = { kind: "done"; time: string } | { kind: "incomplete" } | { kind: "notYet" } | { kind: "none" };

/**
 * How the backup stands. Backed up only as the server sees it before it empties the trash (`BackupDesk::purge_refusal`):
 * the newest backup is complete and no attempt has failed since.
 */
export function backupState(answer: Backup): State {
  if (answer.dir === undefined) return { kind: "none" };
  if (answer.failed !== undefined) return { kind: "incomplete" };
  if (answer.last === undefined) return { kind: "notYet" };
  return answer.last.complete ? { kind: "done", time: answer.last.time } : { kind: "incomplete" };
}

function backupTroubles(backup: Backup): Trouble[] {
  const bad = { section: "backup", tone: "bad" } as const;
  const attention = { section: "backup", tone: "attention" } as const;
  // An attempt that failed is said also where no folder is known: `backup.json` could not be read.
  if (backup.failed !== undefined) return [{ ...bad, title: t("admin.backupFailed"), short: t("admin.backupFailedShort") }];
  const state = backupState(backup);
  if (state.kind === "incomplete") {
    const count = backup.last?.problem_count ?? 0;
    const detail = count > 0 ? { detail: t("backup.notCopied", { count }) } : {};
    return [{ ...bad, title: t("admin.backupIncomplete"), short: t("admin.backupIncompleteShort"), ...detail }];
  }
  // What a backup that runs is about to put right is not said.
  if (backup.running !== undefined) return [];
  if (state.kind === "none") {
    const detail = backup.settable ? { detail: t("admin.chooseFolder") } : {};
    return [{ ...attention, title: t("admin.noBackup"), short: t("admin.noBackupShort"), ...detail }];
  }
  if (state.kind === "notYet") return [{ ...attention, title: t("admin.noBackupYet"), short: t("admin.noBackupYetShort") }];
  return [];
}

function storageTroubles({ originals }: ServerState): Trouble[] {
  if (originals === undefined) return [];
  const { away, trouble, late, damaged, trouble_since: since } = originals;
  const bad = { section: "system", tone: "bad" } as const;
  const attention = { section: "system", tone: "attention" } as const;
  const found: Trouble[] = [];
  if (damaged > 0) found.push({ ...bad, title: t("server.farDamaged", { count: damaged }), short: t("admin.damagedShort") });
  if (away) {
    const detail = since === undefined ? {} : { detail: <span data-format>{t("server.farSince", { date: formatInstant(since) })}</span> };
    found.push({ ...bad, title: t("admin.storageAway"), short: t("admin.storageAwayShort"), ...detail });
  } else if (trouble !== undefined) {
    found.push({ ...attention, title: t("admin.storageTrouble"), short: t("admin.storageTroubleShort") });
  } else if (late) {
    found.push({ ...attention, title: t("admin.storageLate"), short: t("admin.storageLateShort") });
  }
  return found;
}

function watchTroubles({ folders, problem }: WatchState): Trouble[] {
  const attention = { section: "imports", tone: "attention" } as const;
  const found: Trouble[] = [];
  if (problem !== undefined) found.push({ ...attention, title: t("admin.notFollowed"), short: t("admin.notFollowedShort") });
  const wrong = folders.filter((folder) => !folder.reachable || folder.problem !== null);
  const [first] = wrong;
  if (first !== undefined) {
    const title = t("admin.folders", { count: wrong.length });
    const detail = wrong.length === 1 ? {
      detail: (
        <span translate="no" className="break-all">
          {first.dir}
        </span>
      ),
    } : {};
    found.push({ ...attention, title, short: title, ...detail });
  }
  return found;
}

/** Whether search was never set up: nothing serves, and the model chosen for this server's own helper is not here. */
export function neverSetUp(search: SearchModel): boolean {
  const chosen = search.packs.find((pack) => pack.id === search.model);
  // A shared helper's models are installed by whoever runs it.
  return search.serving === undefined && search.helper.shared !== true && chosen !== undefined && !chosen.installed;
}

function searchTroubles(search: SearchModel): Trouble[] {
  const { ready, reason, download } = search;
  if (ready || reason === undefined || download !== undefined || neverSetUp(search)) return [];
  const title = t("admin.searchUnusable");
  return [{ section: "search", tone: "attention", title, short: title, detail: <Said>{reason}</Said> }];
}

/** Everything wrong with the server, as far as it has been read, in the order it is said. */
export function troublesOf({ backup, server, watch, search }: Reads): Trouble[] {
  return [
    ...(backup === undefined ? [] : backupTroubles(backup)),
    ...(server === undefined ? [] : storageTroubles(server)),
    ...(watch === undefined ? [] : watchTroubles(watch)),
    ...(search === undefined ? [] : searchTroubles(search)),
  ];
}

/**
 * How the server stands, read only by an administrator. `every` reads the server's state again that often, and search
 * while something of it is under way; without it all is read once, and again when the window is looked at (a backup that
 * runs is followed everywhere). `complete`: all of it has been read.
 */
export function useStanding({ every }: { every?: number } = {}) {
  const enabled = useAdministrator();
  const backup = useBackup({ enabled });
  const server = useServerState({ enabled, ...(every === undefined ? {} : { every }) });
  const search = useSearchModel({ enabled, follow: every !== undefined });
  const watch = useWatch({ enabled });
  const reads: Reads = {
    ...(backup.data === undefined ? {} : { backup: backup.data }),
    ...(server.data === undefined ? {} : { server: server.data }),
    ...(search.data === undefined ? {} : { search: search.data }),
    ...(watch.data === undefined ? {} : { watch: watch.data }),
  };
  const all = [backup, server, search, watch];
  return {
    troubles: troublesOf(reads),
    reads,
    complete: all.every((one) => one.data !== undefined),
    failed: all.some((one) => one.isError && one.data === undefined),
  };
}

/** The tone of the worst of `troubles`; none when there is none. */
export function worstOf(troubles: Trouble[]): Trouble["tone"] | undefined {
  return troubles.some((one) => one.tone === "bad") ? "bad" : troubles[0]?.tone;
}

/** The tone of the dot that stands for the whole server: fine only when all of it has been read. */
export function toneOf({ troubles, complete }: ReturnType<typeof useStanding>): "ok" | Trouble["tone"] | undefined {
  return worstOf(troubles) ?? (complete ? "ok" : undefined);
}

/** "2 hours ago", said again each minute. */
export function Ago({ iso }: { iso: string }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000);
    return () => window.clearInterval(timer);
  }, []);
  return <time dateTime={iso}>{formatAgo(iso, now)}</time>;
}

/** How the server stands, in one line: the second of the rows that lead to administration. */
export function StandingLine({ standing }: { standing: ReturnType<typeof useStanding> }): ReactNode {
  const { troubles, reads } = standing;
  const [first] = troubles;
  if (troubles.length > 1) return t("admin.things", { count: troubles.length });
  if (first !== undefined) return first.short;
  const running = reads.backup?.running;
  if (running !== undefined) {
    const { bytes_done: done, bytes_total: total } = running;
    if (total === 0) return t("admin.backingUp");
    return <span data-format>{t("admin.backingUpShare", { percent: formatPercent(Math.floor((100 * Math.min(done, total)) / total)) })}</span>;
  }
  const state = reads.backup === undefined ? undefined : backupState(reads.backup);
  if (state?.kind === "done") {
    return (
      <>
        {t("admin.backedUp")} <Ago iso={state.time} />
      </>
    );
  }
  return t("admin.overview");
}
