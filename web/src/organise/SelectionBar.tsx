import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { useTakenOut } from "../faces/takenOut";
import { t } from "../i18n";
import { errorMessage } from "../shell/ErrorText";
import { useWide } from "../shell/useWide";
import { AlbumIcon, Button, capsule, circle, CloseIcon, HeartIcon, progressBar, TagIcon, tool, TrashIcon, word } from "../ui";
import { AlbumDialog } from "./AlbumDialog";
import { selection, useScope, useSelectionCount, type Scope } from "./selection";
import { TagDialog } from "./TagDialog";
import { useBatch } from "./useBatch";

/** An action: its icon in the toolbar's capsule, a removal with its text where there is room (the icon is Clear's too). */
function Action({ label, icon, busy, removal = false, onClick }: { label: string; icon: ReactNode; busy: boolean; removal?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-disabled={busy || undefined}
      onClick={() => {
        if (!busy) onClick();
      }}
      className={tool}
    >
      {icon}
      {removal ? <span className="hidden @min-[760px]:inline">{label}</span> : null}
    </button>
  );
}

/** What can be done to the selection, each opening its dialog or starting its batch. */
function Actions({ scope }: { scope: Scope }) {
  const count = useSelectionCount();
  const batch = useBatch();
  const { takeOut } = useTakenOut();
  // Read from the store, so the label follows items given for ids already selected (the count unchanged).
  const everyFavourite = useSyncExternalStore(selection.subscribe, () =>
    selection.ids().every((id) => selection.item(id)?.favorite === true),
  );
  const [dialog, setDialog] = useState<"album" | "tag" | null>(null);
  const busy = batch.run !== null && batch.run.outcome === undefined;
  const slug = scope.slug;
  const ids = () => selection.ids();
  const unfavourite = scope.favorites === true || (count > 0 && everyFavourite);
  return (
    <>
      <Action label={t("organise.addToAlbum")} icon={<AlbumIcon size={18} />} busy={busy} onClick={() => setDialog("album")} />
      <Action
        label={unfavourite ? t("organise.unfavourite") : t("organise.favourite")}
        icon={<HeartIcon size={18} />}
        busy={busy}
       
        onClick={() =>
          void batch.start(unfavourite ? "unfavourite" : "favourite", slug, "favorite.set", { value: !unfavourite }, ids())
        }
      />
      <Action label={t("organise.tag")} icon={<TagIcon size={18} />} busy={busy} onClick={() => setDialog("tag")} />
      {scope.album ? (
        <Action
          label={t("organise.removeFromAlbum")}
          icon={<CloseIcon size={18} />}
          busy={busy}
         
          removal
          onClick={() => void batch.start("removeFromAlbum", slug, "album.remove", { album_id: scope.album!.id }, ids())}
        />
      ) : null}
      {scope.tag !== undefined ? (
        <Action
          label={t("organise.removeTag")}
          icon={<CloseIcon size={18} />}
          busy={busy}
         
          removal
          onClick={() => void batch.start("untag", slug, "tag.remove", { tag: scope.tag }, ids())}
        />
      ) : null}
      {scope.person ? (
        <Action
          label={t("faces.notThem", { name: scope.person.name })}
          icon={<CloseIcon size={18} />}
          busy={busy}
          removal
          onClick={() => {
            takeOut(slug, scope.person!, ids().map((id) => ({ asset: id, faces: selection.item(id)?.person_faces ?? [] })));
            selection.clear();
          }}
        />
      ) : null}
      <Action
        label={t("organise.trash")}
        icon={<TrashIcon size={18} />}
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
    </>
  );
}

/** Escape anywhere clears the selection, unless a field or an open dialog takes it. For the frame, which is always there. */
export function useEscapeClears(): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || selection.count() === 0) return;
      // Any open dialog on the page (the selection's or another screen's) takes Escape for itself.
      if (document.querySelector("dialog[open]") !== null) return;
      const target = event.target;
      if (target instanceof HTMLElement && ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) return;
      selection.clear();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** What can be done to the selection, one group in the toolbar above the photos. */
export function SelectionTools() {
  const count = useSelectionCount();
  const scope = useScope();
  if (scope === null || count === 0) return null;
  return (
    <div className={capsule}>
      <Actions scope={scope} />
    </div>
  );
}

/** Clears the selection: a word at the toolbar's right, on a phone a cross at its left. */
export function ClearSelection() {
  const wide = useWide();
  return (
    <button type="button" aria-label={t("organise.clear")} title={t("organise.clear")} onClick={() => selection.clear()} className={wide ? word : circle}>
      {wide ? t("organise.clearShort") : <CloseIcon />}
    </button>
  );
}

/** The line at the top of the page: progress while a batch runs, then what changed and what did not. */
export function BatchResult() {
  const { run, tryAgain, dismiss } = useBatch();
  if (run === null) return null;
  const outcome = run.outcome;
  return (
    // Over the toolbar above the photos, which is kept at the same place.
    <output className="sticky top-0 z-30 flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-surface px-4 py-2">
      <span className="min-w-0 flex-1 break-words">
        {outcome === undefined ? (
          <>
            <span className="block">{t(`organise.progress.${run.verb}`, { done: run.done, total: run.total })}</span>
            <progress max={run.total} value={run.done} className={`${progressBar} w-full`} />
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
