import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { t } from "../i18n";
import { errorMessage } from "../shell/ErrorText";
import { AlbumIcon, Button, CloseIcon, HeartIcon, IconButton, TagIcon, TrashIcon } from "../ui";
import { AlbumDialog } from "./AlbumDialog";
import { selection, useScope, useSelectionCount } from "./selection";
import { TagDialog } from "./TagDialog";
import { useBatch } from "./useBatch";

/** An action: an icon alone on a phone, icon and text from the rail up (always text when `text`: the
 *  removals share the close icon with Clear selection, so an icon alone would not tell them apart). */
function Action({
  label,
  icon,
  busy,
  text = false,
  onClick,
}: {
  label: string;
  icon: ReactNode;
  busy: boolean;
  text?: boolean;
  onClick: () => void;
}) {
  return (
    <Button
      aria-label={label}
      title={label}
      aria-disabled={busy || undefined}
      onClick={() => {
        if (!busy) onClick();
      }}
      className="aria-disabled:opacity-45 aria-disabled:cursor-default"
    >
      {icon}
      <span className={text ? undefined : "hidden rail:inline"}>{label}</span>
    </Button>
  );
}

/** The bar that takes the place of the top bar while anything is selected. */
export function SelectionBar() {
  const count = useSelectionCount();
  const scope = useScope();
  const batch = useBatch();
  // Read from the store, so the label follows items given for ids already selected (the count unchanged).
  const everyFavourite = useSyncExternalStore(selection.subscribe, () =>
    selection.ids().every((id) => selection.item(id)?.favorite === true),
  );
  const [dialog, setDialog] = useState<"album" | "tag" | null>(null);
  const busy = batch.run !== null && batch.run.outcome === undefined;

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || dialog !== null || selection.count() === 0) return;
      // Any open dialog on the page (the bar's or another screen's) takes Escape for itself.
      if (document.querySelector("dialog[open]") !== null) return;
      const target = event.target;
      if (target instanceof HTMLElement && ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) return;
      selection.clear();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dialog]);

  if (scope === null) return null;
  const slug = scope.slug;
  const ids = () => selection.ids();
  const unfavourite = scope.favorites === true || (count > 0 && everyFavourite);

  return (
    <header className="sticky top-0 z-20 flex min-h-16 flex-wrap items-center gap-x-3 gap-y-2 border-b border-line bg-surface px-4 py-2">
      <IconButton label={t("organise.clear")} onClick={() => selection.clear()}>
        <CloseIcon />
      </IconButton>
      <strong className="mr-2">{t("organise.selected", { count })}</strong>
      <Action label={t("organise.addToAlbum")} icon={<AlbumIcon />} busy={busy} onClick={() => setDialog("album")} />
      <Action
        label={unfavourite ? t("organise.unfavourite") : t("organise.favourite")}
        icon={<HeartIcon />}
        busy={busy}
        onClick={() =>
          void batch.start(unfavourite ? "unfavourite" : "favourite", slug, "favorite.set", { value: !unfavourite }, ids())
        }
      />
      <Action label={t("organise.tag")} icon={<TagIcon />} busy={busy} onClick={() => setDialog("tag")} />
      {scope.album ? (
        <Action
          label={t("organise.removeFromAlbum")}
          icon={<CloseIcon />}
          busy={busy}
          text
          onClick={() => void batch.start("removeFromAlbum", slug, "album.remove", { album_id: scope.album!.id }, ids())}
        />
      ) : null}
      {scope.tag !== undefined ? (
        <Action
          label={t("organise.removeTag")}
          icon={<CloseIcon />}
          busy={busy}
          text
          onClick={() => void batch.start("untag", slug, "tag.remove", { tag: scope.tag }, ids())}
        />
      ) : null}
      <Action
        label={t("organise.trash")}
        icon={<TrashIcon />}
        busy={busy}
        onClick={() => void batch.start("trash", slug, "asset.trash", {}, ids())}
      />
      {dialog === "album" ? (
        <AlbumDialog
          slug={slug}
          onClose={() => setDialog(null)}
          onChosen={(album) => {
            setDialog(null);
            void batch.start("addToAlbum", slug, "album.add", { album_id: album.album_id }, ids());
          }}
        />
      ) : null}
      {dialog === "tag" ? (
        <TagDialog
          slug={slug}
          onClose={() => setDialog(null)}
          onAdd={(tag) => {
            setDialog(null);
            void batch.start("tag", slug, "tag.add", { tag }, ids());
          }}
          onRemove={(tag) => {
            setDialog(null);
            void batch.start("untag", slug, "tag.remove", { tag }, ids());
          }}
        />
      ) : null}
    </header>
  );
}

/** The line under the bar: progress while a batch runs, then what changed and what did not. */
export function BatchResult() {
  const { run, tryAgain, dismiss } = useBatch();
  if (run === null) return null;
  const outcome = run.outcome;
  return (
    <output className="sticky top-16 z-10 flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-surface px-4 py-2">
      <span className="min-w-0 flex-1 break-words">
        {outcome === undefined ? (
          <>
            <span className="block">{t(`organise.progress.${run.verb}`, { done: run.done, total: run.total })}</span>
            <progress max={run.total} value={run.done} className="w-full" />
          </>
        ) : (
          <>
            {outcome.status === "done" ? (
              <span className="block font-semibold">{t(`organise.done.${run.verb}`, { count: outcome.changed })}</span>
            ) : (
              <span className="block font-semibold">
                {t("organise.stopped", { count: outcome.changed, reason: errorMessage(outcome.error) })}
              </span>
            )}
            {outcome.leftOut.length > 0 ? (
              <span className="block">
                {t("organise.leftOut", { count: outcome.leftOut.length })}
                {run.leftOutNames.length > 0 ? (
                  <>
                    {" "}
                    <span translate="no">{run.leftOutNames.join(", ")}</span>
                  </>
                ) : null}
              </span>
            ) : null}
          </>
        )}
      </span>
      {outcome?.status === "stopped" ? <Button onClick={() => void tryAgain()}>{t("common.tryAgain")}</Button> : null}
      {outcome !== undefined ? <Button onClick={dismiss}>{t("organise.dismiss")}</Button> : null}
    </output>
  );
}
