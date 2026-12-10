import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { t } from "../i18n";
import { errorMessage } from "../shell/ErrorText";
import { AlbumIcon, Button, CloseIcon, HeartIcon, IconButton, TagIcon, TrashIcon } from "../ui";
import { AlbumDialog } from "./AlbumDialog";
import { selection, useScope, useSelectionCount, type Scope } from "./selection";
import { TagDialog } from "./TagDialog";
import { useBatch } from "./useBatch";

/** Where the actions are drawn: the phone's bar, or the toolbar above the photos on a wider screen. */
type Look = "bar" | "toolbar";

/**
 * An action. In the phone's bar a bordered button with its icon (and its text, for a removal: the removals share the
 * close icon with Clear selection). In the toolbar a round icon button, a removal with its text from 1100 px.
 */
function Action({
  label,
  icon,
  busy,
  look,
  removal = false,
  onClick,
}: {
  label: string;
  icon: ReactNode;
  busy: boolean;
  look: Look;
  removal?: boolean;
  onClick: () => void;
}) {
  const press = () => {
    if (!busy) onClick();
  };
  const waiting = "aria-disabled:cursor-default aria-disabled:opacity-45";
  if (look === "bar") {
    return (
      <Button aria-label={label} title={label} aria-disabled={busy || undefined} onClick={press} className={waiting}>
        {icon}
        <span className={removal ? undefined : "hidden rail:inline"}>{label}</span>
      </Button>
    );
  }
  if (!removal) {
    return (
      <IconButton label={label} aria-disabled={busy || undefined} onClick={press} className={waiting}>
        {icon}
      </IconButton>
    );
  }
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-disabled={busy || undefined}
      onClick={press}
      className={`inline-flex h-11 flex-none items-center gap-2 rounded-full px-3 hover:bg-icon-hover ${waiting}`}
    >
      {icon}
      <span className="hidden wide:inline">{label}</span>
    </button>
  );
}

/** What can be done to the selection, each opening its dialog or starting its batch. */
function Actions({ scope, look }: { scope: Scope; look: Look }) {
  const count = useSelectionCount();
  const batch = useBatch();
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
      <Action label={t("organise.addToAlbum")} icon={<AlbumIcon />} busy={busy} look={look} onClick={() => setDialog("album")} />
      <Action
        label={unfavourite ? t("organise.unfavourite") : t("organise.favourite")}
        icon={<HeartIcon />}
        busy={busy}
        look={look}
        onClick={() =>
          void batch.start(unfavourite ? "unfavourite" : "favourite", slug, "favorite.set", { value: !unfavourite }, ids())
        }
      />
      <Action label={t("organise.tag")} icon={<TagIcon />} busy={busy} look={look} onClick={() => setDialog("tag")} />
      {scope.album ? (
        <Action
          label={t("organise.removeFromAlbum")}
          icon={<CloseIcon />}
          busy={busy}
          look={look}
          removal
          onClick={() => void batch.start("removeFromAlbum", slug, "album.remove", { album_id: scope.album!.id }, ids())}
        />
      ) : null}
      {scope.tag !== undefined ? (
        <Action
          label={t("organise.removeTag")}
          icon={<CloseIcon />}
          busy={busy}
          look={look}
          removal
          onClick={() => void batch.start("untag", slug, "tag.remove", { tag: scope.tag }, ids())}
        />
      ) : null}
      <Action
        label={t("organise.trash")}
        icon={<TrashIcon />}
        busy={busy}
        look={look}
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

/** On a phone, the bar that takes the place of the top bar while anything is selected. */
export function SelectionBar() {
  const count = useSelectionCount();
  const scope = useScope();
  if (scope === null) return null;
  return (
    <header className="sticky top-0 z-20 flex min-h-14 flex-wrap items-center gap-x-3 gap-y-2 border-b border-line bg-surface px-4 py-1">
      <IconButton label={t("organise.clear")} onClick={() => selection.clear()}>
        <CloseIcon />
      </IconButton>
      <strong className="mr-2">{t("organise.selected", { count })}</strong>
      <Actions scope={scope} look="bar" />
    </header>
  );
}

/** On a wider screen, in the toolbar above the photos while anything is selected: how many, Clear, and the actions. */
export function SelectionTools() {
  const count = useSelectionCount();
  const scope = useScope();
  if (scope === null || count === 0) return null;
  return (
    <div className="flex min-w-0 items-center gap-1">
      <span className="mr-2 inline-flex h-7.5 flex-none items-center gap-1 rounded-full bg-tint pr-1 pl-3 text-sm font-semibold text-tint-ink">
        <span>{t("organise.selected", { count })}</span>
        <button
          type="button"
          aria-label={t("organise.clear")}
          title={t("organise.clear")}
          onClick={() => selection.clear()}
          className="rounded-full px-2 py-1 hover:bg-icon-hover"
        >
          {t("organise.clearShort")}
        </button>
      </span>
      <Actions scope={scope} look="toolbar" />
    </div>
  );
}

/** The line under the bar: progress while a batch runs, then what changed and what did not. */
export function BatchResult() {
  const { run, tryAgain, dismiss } = useBatch();
  if (run === null) return null;
  const outcome = run.outcome;
  return (
    // Over the toolbar above the photos, which is kept at the same place.
    <output className="sticky top-14 z-30 flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-surface px-4 py-2">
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
