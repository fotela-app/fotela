import { useNavigate, useRouter, useRouterState } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { useAsset, useLibraries, useMoveToTrash, useRestore, useTimeline } from "../api/queries";
import { ApiError } from "../api/client";
import type { Item } from "../api/shapes";
import { formatDay, formatDuration, formatTime, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, CloseIcon, DetailsIcon, DownloadIcon, IconButton, NextIcon, BackIcon, TrashIcon } from "../ui";
import { typeLabel } from "./timeline/groups";
import { Details } from "./viewer/Details";
import { neighbours } from "./viewer/neighbours";
import { OriginalLink, Stage } from "./viewer/Stage";

// Whether the details are open is remembered for the session.
let detailsOpen = false;

const AHEAD = 12;

/** A field or a player takes the arrow keys for itself. */
function keepsArrows(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target instanceof HTMLVideoElement) return true;
  return target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName);
}

function Caption({ item }: { item: Item }) {
  const label = typeLabel(item) ?? t("viewer.video");
  return (
    <p className="m-0 flex min-w-0 flex-wrap justify-center gap-x-3 px-4 py-2 text-sm text-viewer-muted">
      {item.name !== undefined ? (
        <span translate="no" className="max-w-full break-words">
          {item.name}
        </span>
      ) : null}
      <span translate={typeLabel(item) === null ? undefined : "no"}>{label}</span>
      {item.duration_ms ? <span data-format>{formatDuration(item.duration_ms)}</span> : null}
    </p>
  );
}

function When({ captured }: { captured: string | undefined }) {
  const day = captured === undefined ? null : formatDay(captured);
  const time = captured === undefined ? null : formatTime(captured);
  if (captured === undefined || day === null) return <span>{t("viewer.noDate")}</span>;
  return (
    <>
      <time dateTime={captured}>{day}</time>
      {time !== null ? (
        <time dateTime={captured} className="text-sm text-viewer-muted rail:text-base">
          {time}
        </time>
      ) : null}
    </>
  );
}

export function Viewer({ slug, undated, assetId }: { slug: string; undated: boolean; assetId: string }) {
  const router = useRouter();
  const navigate = useNavigate();
  const fromTimeline = useRouterState({ select: (state) => state.location.state.fromTimeline === true });
  const timeline = useTimeline(slug, undated);
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = timeline;
  const items = useMemo(() => data?.pages.flatMap((page) => page.items) ?? [], [data]);
  const found = items.find((one) => one.id === assetId);
  const direct = useAsset(assetId, { enabled: found === undefined });
  const item: Item | undefined = found ?? direct.data;
  const { previous, next, index } = neighbours(items, assetId);

  const [details, setDetails] = useState(detailsOpen);
  const toggleDetails = () => {
    detailsOpen = !details;
    setDetails(detailsOpen);
  };

  // The window is a modal dialog for as long as this is there.
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (!element.open) element.showModal();
    return () => element.close();
  }, []);

  const close = () => {
    if (fromTimeline) router.history.back();
    else if (undated) void navigate({ to: "/no-date/$slug", params: { slug }, replace: true });
    else void navigate({ to: "/photos/$slug", params: { slug }, replace: true });
  };

  const open = (id: string) => {
    const state = fromTimeline ? { fromTimeline: true } : {};
    if (undated) {
      void navigate({ to: "/no-date/$slug/$assetId", params: { slug, assetId: id }, replace: true, resetScroll: false, state });
    } else {
      void navigate({ to: "/photos/$slug/$assetId", params: { slug, assetId: id }, replace: true, resetScroll: false, state });
    }
  };

  // A step that waits for a page must not land after the viewer moved on or went.
  const here = useRef(assetId);
  useEffect(() => {
    here.current = assetId;
  }, [assetId]);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const stepTo = async (by: -1 | 1) => {
    if (by < 0) {
      if (previous !== undefined) open(previous);
      return;
    }
    if (next !== undefined) return open(next);
    if (index < 0 || !hasNextPage) return;
    const from = assetId;
    const result = await fetchNextPage({ cancelRefetch: false });
    if (!alive.current || here.current !== from) return;
    const after = neighbours(result.data?.pages.flatMap((page) => page.items) ?? [], from).next;
    if (after !== undefined) open(after);
  };

  // Keep a page ahead of where the viewer is.
  const loaded = items.length;
  useEffect(() => {
    if (index < 0 || !hasNextPage || isFetching || isFetchNextPageError) return;
    if (loaded - index <= AHEAD) void fetchNextPage({ cancelRefetch: false });
  }, [index, loaded, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage]);

  // Whoever may write can move the picture to the trash, and undo it for the last one moved.
  const libraries = useLibraries();
  const level = libraries.data?.find((one) => one.slug === slug)?.level;
  const mayWrite = level !== undefined && level !== "reader";
  const trash = useMoveToTrash(slug);
  const restore = useRestore(slug);
  const [moved, setMoved] = useState<string | null>(null);
  const moveToTrash = () => {
    if (trash.isPending || restore.isPending) return;
    const id = assetId;
    const onward = next ?? previous;
    restore.reset();
    trash.mutate(id, {
      onSuccess: () => {
        if (!alive.current) return;
        setMoved(id);
        if (here.current !== id) return;
        if (onward !== undefined) open(onward);
        else close();
      },
    });
  };
  const undo = () => {
    if (moved === null || trash.isPending || restore.isPending) return;
    const id = moved;
    trash.reset();
    restore.mutate(id, {
      onSuccess: () => {
        if (!alive.current) return;
        setMoved(null);
        open(id);
      },
    });
  };

  const canNext = index >= 0 && (next !== undefined || hasNextPage);
  const canPrevious = previous !== undefined;

  const notFound = direct.error instanceof ApiError && direct.error.status === 404;
  const body =
    item !== undefined ? null : direct.isError ? (
      notFound ? (
        <p>{t("common.notFound")}</p>
      ) : (
        <div className="flex flex-col items-start gap-4">
          <ErrorText error={direct.error} />
          <Button onClick={() => void direct.refetch()}>{t("common.tryAgain")}</Button>
        </div>
      )
    ) : (
      <p aria-busy="true">{t("common.loading")}</p>
    );

  const nav = "inline-flex size-12 cursor-pointer items-center justify-center rounded-full border-0 bg-badge text-on-badge disabled:cursor-default disabled:opacity-25 rail:pointer-events-auto";

  // On a phone the date needs the width: the two actions are icons there, their names kept for a screen reader.
  const action = "inline-flex size-12 flex-none cursor-pointer items-center justify-center gap-2 rounded border-0 bg-transparent text-inherit hover:bg-icon-hover rail:w-auto rail:px-3";

  return (
    <dialog
      ref={dialog}
      aria-label={t("viewer.photo")}
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
      onKeyDown={(event) => {
        if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        if (keepsArrows(event.target)) return;
        event.preventDefault();
        void stepTo(event.key === "ArrowLeft" ? -1 : 1);
      }}
      className="m-0 h-dvh max-h-none w-screen max-w-none flex-col bg-viewer p-0 text-viewer-ink open:flex wide:flex-row"
    >
      <div className="viewer-dark relative flex min-h-0 min-w-0 flex-1 flex-col">
        <header className="flex min-w-0 items-center gap-2 pt-[calc(0.25rem+env(safe-area-inset-top))] pr-[calc(0.5rem+env(safe-area-inset-right))] pb-1 pl-[calc(0.5rem+env(safe-area-inset-left))]">
          <IconButton label={t("common.close")} onClick={close} className="size-12">
            <CloseIcon size={26} />
          </IconButton>
          <h1 className="m-0 flex min-w-0 flex-1 flex-col text-base font-normal rail:flex-row rail:flex-wrap rail:items-baseline rail:gap-x-3">
            <When captured={item?.captured} />
          </h1>
          <button type="button" aria-pressed={details} title={t("viewer.details")} onClick={toggleDetails} className={`${action} aria-pressed:bg-icon-hover`}>
            <DetailsIcon size={26} />
            <span className="sr-only rail:not-sr-only">{t("viewer.details")}</span>
          </button>
          {mayWrite ? (
            <button type="button" title={t("viewer.moveToTrash")} aria-disabled={trash.isPending} onClick={moveToTrash} className={action}>
              <TrashIcon size={26} />
              <span className="sr-only rail:not-sr-only">{t("viewer.moveToTrash")}</span>
            </button>
          ) : null}
          {item !== undefined ? (
            <OriginalLink item={item} title={t("viewer.original")} className={action}>
              <DownloadIcon size={26} />
              <span className="sr-only rail:not-sr-only">{t("viewer.original")}</span>
            </OriginalLink>
          ) : null}
        </header>
        {moved !== null ? (
          <output className="flex flex-wrap items-center justify-center gap-3 px-4 py-1 text-sm">
            <span>{t("viewer.movedToTrash")}</span>
            <Button onClick={undo}>
              {t("viewer.undo")}
            </Button>
          </output>
        ) : null}
        {trash.isError || restore.isError ? (
          <div className="px-4">
            <ErrorText error={trash.error ?? restore.error} />
          </div>
        ) : null}
        {item === undefined ? (
          <div className="min-w-0 flex-1 p-4">{body}</div>
        ) : (
          <>
            <Stage key={item.id} item={item} />
            <Caption item={item} />
          </>
        )}
        <div className="flex justify-between px-2 pb-[calc(0.5rem+env(safe-area-inset-bottom))] rail:pointer-events-none rail:absolute rail:inset-x-2 rail:top-1/2 rail:-translate-y-1/2 rail:pt-0 rail:pr-[env(safe-area-inset-right)] rail:pb-0 rail:pl-[env(safe-area-inset-left)]">
          <button type="button" aria-label={t("viewer.previous")} title={t("viewer.previous")} disabled={!canPrevious} onClick={() => void stepTo(-1)} className={nav}>
            <BackIcon size={24} />
          </button>
          <button type="button" aria-label={t("viewer.next")} title={t("viewer.next")} disabled={!canNext} onClick={() => void stepTo(1)} className={nav}>
            <NextIcon size={24} />
          </button>
        </div>
      </div>
      {details ? (
        <aside className="max-h-[60%] min-w-0 flex-none overflow-auto bg-surface p-4 text-ink wide:max-h-none wide:w-[340px] wide:flex-none">
          <Details assetId={assetId} slug={slug} />
        </aside>
      ) : null}
    </dialog>
  );
}
