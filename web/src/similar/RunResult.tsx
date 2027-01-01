import type { ReactNode } from "react";
import { t } from "../i18n";
import { errorMessage } from "../shell/ErrorText";
import { Button } from "../ui";
import { useManyRun } from "./run";

/** What the last settling did, with Undo. `onShow` is given the photos of the groups that had changed. */
export function RunResult({ slug, onShow }: { slug: string; onShow: (assets: string[]) => void }): ReactNode {
  const { run, tryAgain, undo, dismiss } = useManyRun();
  const ended = run !== null && run.slug === slug && run.phase !== "running" ? run : null;
  // One group settled by itself may be anywhere down the list: the line stands over the page, above a phone's tabs.
  const single = ended?.total === 1;
  return (
    // There before it has anything to say, so that a screen reader hears what comes into it.
    <output
      className={
        single
          ? "fixed inset-x-0 bottom-[calc(4rem+env(safe-area-inset-bottom))] z-30 mx-auto block w-fit max-w-[calc(100vw-1rem)] rounded-xl bg-surface shadow-panel rail:bottom-4"
          : `block ${ended === null ? "" : "mt-2"}`
      }
    >
      {ended === null ? null : (
        <span className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 rounded-xl bg-tint px-3 py-2.75">
          <span className={`flex min-w-0 flex-col gap-1 break-words ${single ? "flex-auto" : "flex-[1_1_16rem]"}`}>
            {ended.phase === "undone" ? (
              <span className="font-semibold">{t(ended.merged ? "similar.undoneMerged" : "similar.undone")}</span>
            ) : (
              <>
                {ended.settled > 0 ? (
                  <span data-format className="font-semibold">
                    {ended.trashed > 0
                      ? `${t("similar.settled", { count: ended.settled })} ${t("similar.movedToTrash", { count: ended.trashed })}`
                      : t("similar.allKept", { count: ended.settled })}
                  </span>
                ) : null}
                {ended.changed.length > 0 ? (
                  <span className="flex flex-wrap items-center gap-x-2">
                    <span data-format>{t("similar.hadChanged", { count: ended.changed.length })}</span>
                    <Button variant="bare" onClick={() => onShow(ended.changed.flat())}>
                      {t("similar.showThem")}
                    </Button>
                  </span>
                ) : null}
                {ended.stopped ? <span data-format>{t("similar.stoppedRest", { count: ended.total - ended.done })}</span> : null}
                {ended.error !== undefined ? (
                  <span className="text-danger">
                    {t("similar.couldNotGoOn")} {errorMessage(ended.error)}
                  </span>
                ) : null}
                {ended.phase === "undoing" ? <span>{t("similar.undoing")}</span> : null}
              </>
            )}
          </span>
          {ended.phase === "finished" && ended.error !== undefined ? <Button onClick={() => void tryAgain()}>{t("common.tryAgain")}</Button> : null}
          {ended.phase === "finished" && (ended.settled > 0 || ended.error !== undefined) ? (
            <Button onClick={() => void undo()}>{t("similar.undo")}</Button>
          ) : null}
          {ended.phase === "undoing" ? null : <Button onClick={dismiss}>{t("organise.dismiss")}</Button>}
        </span>
      )}
    </output>
  );
}
