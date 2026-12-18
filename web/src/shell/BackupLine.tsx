import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { useBackup } from "../api/queries";
import type { Backup } from "../api/shapes";
import { formatAgo, t } from "../i18n";
import { useAdministrator } from "./SettingsFrame";
import { useCurrentLibrary } from "./useCurrentLibrary";

type State = { kind: "done"; time: string } | { kind: "incomplete" } | { kind: "notYet" } | { kind: "none" };

/**
 * What the line says. Backed up only as the server sees it before it empties the trash (`BackupDesk::purge_refusal`):
 * the newest backup is complete and no attempt has failed since.
 */
export function backupState(answer: Backup): State {
  if (answer.dir === undefined) return { kind: "none" };
  if (answer.failed !== undefined) return { kind: "incomplete" };
  if (answer.last === undefined) return { kind: "notYet" };
  return answer.last.complete ? { kind: "done", time: answer.last.time } : { kind: "incomplete" };
}

const DOT: Record<State["kind"], string> = { done: "bg-accent", incomplete: "bg-danger", notYet: "bg-muted", none: "bg-muted" };
const SAID = { incomplete: "shell.backupIncomplete", notYet: "shell.noBackupYet", none: "shell.noBackup" } as const;

/** "2 hours ago", said again each minute. */
function Ago({ iso }: { iso: string }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000);
    return () => window.clearInterval(timer);
  }, []);
  return <time dateTime={iso}>{formatAgo(iso, now)}</time>;
}

/**
 * The foot of the full sidebar, for administrators only (`GET /api/backup` is theirs): whether this server is backed up,
 * leading to Settings › Backup. Nobody else asks for it.
 */
export function BackupLine() {
  const administrator = useAdministrator();
  const backup = useBackup({ enabled: administrator });
  const library = useCurrentLibrary();
  if (!administrator || backup.data === undefined) return null;
  const state = backupState(backup.data);
  return (
    <div className="mt-auto hidden pt-5 wide:block">
      <Link
        to="/settings/$section"
        params={{ section: "backup" }}
        search={{ library: library?.slug }}
        className="flex items-start gap-2.25 rounded-lg px-3 py-1 text-xs hover:bg-hover"
      >
        <span aria-hidden="true" className={`mt-1.25 size-1.75 flex-none rounded-full ${DOT[state.kind]}`} />
        <span className="min-w-0 break-words">
          <span className="block font-semibold">{t("shell.thisServer")}</span>
          <span className="block text-muted">
            {state.kind === "done" ? (
              <>
                {t("shell.backedUp")} <Ago iso={state.time} />
              </>
            ) : (
              t(SAID[state.kind])
            )}
          </span>
        </span>
      </Link>
    </div>
  );
}
