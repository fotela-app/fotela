import { useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { useNavigate, useRouter, useRouterState } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { monthQuery, useAsset, useCollection, type CollectionFilter, useFacesOn, useLibraries, useMonth, useMonths, useMoveToTrash, useOp, useRestore, useTimeline } from "../api/queries";
import { ApiError } from "../api/client";
import type { AssetFace, Item, TimelinePage } from "../api/shapes";
import { formatDay, formatDuration, formatTime, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { AlbumDialog } from "../organise/AlbumDialog";
import { AlbumIcon, Button, CloseIcon, DetailsIcon, FaceBoxIcon, HeartIcon, IconButton, NextIcon, BackIcon, TrashIcon } from "../ui";
import { typeLabel } from "./timeline/groups";
import type { Address } from "./timeline/Tile";
import { Details } from "./viewer/Details";
import { acrossMonths, neighbours } from "./viewer/neighbours";
import { Download } from "./viewer/Download";
import { FaceBoxes, FaceQuestion, FacesRow, shownFaces } from "./viewer/Faces";
import { Stage } from "./viewer/Stage";

/** The icon rail's width: below it the actions leave the top bar for the row of the arrows. */
const RAIL = "(min-width: 600px)";

function subscribeRail(listener: () => void) {
  if (typeof window.matchMedia !== "function") return () => {};
  const query = window.matchMedia(RAIL);
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
}

function useRail(): boolean {
  return useSyncExternalStore(subscribeRail, () => typeof window.matchMedia !== "function" || window.matchMedia(RAIL).matches);
}

// Whether the details are open, and the faces' boxes drawn, is remembered for the session.
let detailsOpen = false;
let boxesShown = false;

const AHEAD = 12;

/** The nearest month in the direction (-1 newer, 1 older) that has any photo; `months` is newest first. */
function nearest(months: readonly { month: string; count: number }[], at: number, by: -1 | 1): string | undefined {
  if (at < 0) return undefined;
  const side = by < 0 ? months.slice(0, at).reverse() : months.slice(at + 1);
  return side.find((one) => one.count > 0)?.month;
}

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

/** What the viewer steps through: the dated months, the cursor list of the undated, or a collection's. */
export type Source =
  | { kind: "dated" }
  | { kind: "undated" }
  /** `back` is the grid's address; the viewer's is `back.to + "/$assetId"`, with `back`'s params and search. */
  | { kind: "collection"; filter: CollectionFilter; back: Address };

export function Viewer({ slug, source, assetId }: { slug: string; source: Source; assetId: string }) {
  const undated = source.kind === "undated";
  // An album shown to an account that may have no grant on its library: no request to a library route is made, and
  // nothing that changes or details a photo is offered (the details read the library's albums and tags).
  const shared = source.kind === "collection" && "shared" in source.filter;
  // Undated and a collection: pages of a cursor list. Dated: whole months.
  const listed = source.kind !== "dated";
  const router = useRouter();
  const navigate = useNavigate();
  const fromTimeline = useRouterState({ select: (state) => state.location.state.fromTimeline === true });
  const client = useQueryClient();
  // Listed: pages of a cursor list. Dated: whole months, which the timeline may or may not have loaded.
  const timeline = useTimeline(slug, undated, { enabled: undated });
  const collection = useCollection(slug, source.kind === "collection" ? source.filter : { undated: true }, { enabled: source.kind === "collection" });
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = source.kind === "collection" ? collection : timeline;
  const items = useMemo(() => data?.pages.flatMap((page) => page.items) ?? [], [data]);
  // Looked for month by month, stopping at the first hit: a large library may have many months read.
  let cachedMonth: Item | undefined;
  if (!listed) {
    for (const [, list] of client.getQueriesData<Item[]>({ queryKey: ["timeline", slug, "month"] })) {
      cachedMonth = list?.find((one) => one.id === assetId);
      if (cachedMonth !== undefined) break;
    }
  }
  const found = listed ? items.find((one) => one.id === assetId) : cachedMonth;
  const direct = useAsset(assetId, { enabled: found === undefined });
  const item: Item | undefined = found ?? direct.data;
  const month = listed ? undefined : item?.captured?.slice(0, 7);
  const monthsQuery = useMonths(slug, { enabled: !listed && !shared });
  const months = monthsQuery.data ?? [];
  const at = month === undefined ? -1 : months.findIndex((one) => one.month === month);
  const newer = nearest(months, at, -1);
  const older = nearest(months, at, 1);
  const own = useMonth(slug, month ?? "", { enabled: !listed && month !== undefined });
  const newerQuery = useMonth(slug, newer ?? "", { enabled: false });
  const olderQuery = useMonth(slug, older ?? "", { enabled: false });
  const monthItems = (name: string): Item[] | undefined =>
    name === month ? own.data : name === newer ? newerQuery.data : name === older ? olderQuery.data : undefined;
  const near = listed
    ? { ...neighbours(items, assetId), needs: [] as string[] }
    : acrossMonths(months, monthItems, month ?? "", assetId);
  // A photo that leaves its list while shown (unfavourited in Favourites, its tag removed in that tag) keeps the
  // neighbours it had, so that Previous and Next still step on from where it was.
  const [kept, setKept] = useState<{ id: string; previous: string | undefined; next: string | undefined } | null>(null);
  if (listed && near.index >= 0 && (kept?.id !== assetId || kept.previous !== near.previous || kept.next !== near.next)) {
    setKept({ id: assetId, previous: near.previous, next: near.next });
  }
  const left = listed && near.index < 0 && kept?.id === assetId ? kept : null;
  const previous = left !== null ? left.previous : near.previous;
  const next = left !== null ? left.next : near.next;
  const { index, needs } = near;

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
    else if (source.kind === "collection") void navigate({ ...source.back, replace: true } as never);
    else if (undated) void navigate({ to: "/no-date/$slug", params: { slug }, replace: true });
    else void navigate({ to: "/photos/$slug", params: { slug }, replace: true });
  };

  const open = (id: string) => {
    const state = fromTimeline ? { fromTimeline: true } : {};
    if (source.kind === "collection") {
      const { back } = source;
      void navigate({ to: `${back.to}/$assetId`, params: { ...back.params, assetId: id }, ...(back.search ? { search: back.search } : {}), replace: true, resetScroll: false, state } as never);
    } else if (undated) {
      void navigate({ to: "/no-date/$slug/$assetId", params: { slug, assetId: id }, replace: true, resetScroll: false, state });
    } else {
      void navigate({ to: "/photos/$slug/$assetId", params: { slug, assetId: id }, search: true, replace: true, resetScroll: false, state });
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

  // Dated: the neighbour in a month that is not loaded yet, read first; undefined when there is none or the read fails.
  const fromMonth = async (by: -1 | 1): Promise<string | undefined> => {
    const wanted = by < 0 ? newer : older;
    if (listed || index < 0 || wanted === undefined || !needs.includes(wanted)) return undefined;
    try {
      const list = await client.fetchQuery(monthQuery(slug, wanted));
      return (by < 0 ? list.at(-1) : list[0])?.id;
    } catch {
      // The month stays unread; the arrow can be pressed again.
      return undefined;
    }
  };

  const stepTo = async (by: -1 | 1) => {
    if (!listed) {
      const known = by < 0 ? previous : next;
      if (known !== undefined) return open(known);
      const from = assetId;
      const arrived = await fromMonth(by);
      if (arrived !== undefined && alive.current && here.current === from) open(arrived);
      return;
    }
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

  // Read the adjacent month ahead when the viewer is near the end of its own.
  const inMonth = own.data?.length ?? 0;
  const position = own.data?.findIndex((one) => one.id === assetId) ?? -1;
  useEffect(() => {
    if (listed || position < 0) return;
    if (position <= AHEAD && newer !== undefined) void client.prefetchQuery(monthQuery(slug, newer));
    if (inMonth - 1 - position <= AHEAD && older !== undefined) void client.prefetchQuery(monthQuery(slug, older));
  }, [listed, client, slug, position, inMonth, newer, older]);

  // Keep a page ahead of where the viewer is.
  const loaded = items.length;
  useEffect(() => {
    if (!listed || index < 0 || !hasNextPage || isFetching || isFetchNextPageError) return;
    if (loaded - index <= AHEAD) void fetchNextPage({ cancelRefetch: false });
  }, [listed, index, loaded, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage]);

  // Whoever may write can move the picture to the trash, and undo it for the last one moved.
  const libraries = useLibraries({ enabled: !shared });
  const level = libraries.data?.find((one) => one.slug === slug)?.level;
  const mayWrite = level !== undefined && level !== "reader";
  const trash = useMoveToTrash(slug);
  const restore = useRestore(slug);
  const [moved, setMoved] = useState<string | null>(null);
  // The picture just moved, while the viewer may still go on from it; undo stops that.
  const leaving = useRef<string | null>(null);
  // One photo: a favourite, or in an album.
  const change = useOp(slug);
  // Faces are on the asset's detail, for a reader too; never asked for through a shared album.
  const facesOn = useFacesOn(shared ? undefined : slug);
  const asset = useAsset(assetId, { enabled: mayWrite || facesOn });
  const faces = shared || !facesOn ? [] : shownFaces(asset.data?.id === assetId ? asset.data.faces : undefined, mayWrite);
  const [boxes, setBoxes] = useState(boxesShown);
  const toggleBoxes = () => {
    boxesShown = !boxes;
    setBoxes(boxesShown);
  };
  const [asking, setAsking] = useState<AssetFace | null>(null);
  const favourite = asset.data?.favorite ?? item?.favorite ?? false;
  // The photo the album dialog was opened for.
  const [choosing, setChoosing] = useState<string | null>(null);
  const toggleFavourite = () => {
    if (change.isPending) return;
    change.mutate({ op: "favorite.set", args: { assets: [assetId], value: !favourite } });
  };
  // The trash keeps the timeline's pages, not a collection's: there the picture leaves at once, and comes back on undo.
  const collectionChanged = (gone?: string) => {
    if (source.kind !== "collection") return;
    if (gone !== undefined) {
      client.setQueriesData<InfiniteData<TimelinePage>>(
        { queryKey: ["collection", slug] },
        (data) => data && { ...data, pages: data.pages.map((page) => ({ ...page, items: page.items.filter((one) => one.id !== gone) })) },
      );
    }
    void client.invalidateQueries({ queryKey: ["collection", slug], refetchType: gone === undefined ? "active" : "none" });
  };
  const moveToTrash = () => {
    if (trash.isPending || restore.isPending) return;
    const id = assetId;
    // The next one, else the previous one, across months: a month not loaded yet is read for it.
    const known = { next, previous };
    const onward = async () =>
      known.next ?? (await fromMonth(1)) ?? known.previous ?? (await fromMonth(-1));
    restore.reset();
    trash.mutate(id, {
      onSuccess: () => {
        collectionChanged(id);
        if (!alive.current) return;
        setMoved(id);
        if (here.current !== id) return;
        leaving.current = id;
        void onward().then((to) => {
          if (!alive.current || here.current !== id || leaving.current !== id) return;
          leaving.current = null;
          if (to !== undefined) open(to);
          else close();
        });
      },
    });
  };
  const undo = () => {
    if (moved === null || trash.isPending || restore.isPending) return;
    const id = moved;
    leaving.current = null;
    trash.reset();
    restore.mutate(id, {
      onSuccess: () => {
        collectionChanged();
        if (!alive.current) return;
        setMoved(null);
        open(id);
      },
    });
  };

  const canNext = listed ? next !== undefined || (index >= 0 && hasNextPage) : next !== undefined || (index >= 0 && older !== undefined);
  const canPrevious = listed ? previous !== undefined : previous !== undefined || (index >= 0 && newer !== undefined);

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

  // The date needs the width: the actions are icons, named beside them only where the bar is wide enough for both
  // (the bar's own width, which the details panel takes from), their names always kept for a screen reader.
  const action = "inline-flex size-12 flex-none cursor-pointer items-center justify-center gap-2 rounded border-0 bg-transparent text-inherit hover:bg-icon-hover @min-[72rem]:w-auto @min-[72rem]:px-3";
  const label = "sr-only @min-[72rem]:not-sr-only";

  // On a phone the date needs the top bar's width: the actions go to the row of the arrows at the bottom.
  const rail = useRail();
  const actions = (
    <>
    {mayWrite && item !== undefined ? (
      <>
        <button
          type="button"
          aria-pressed={favourite}
          title={favourite ? t("viewer.favouriteOff") : t("viewer.favouriteOn")}
          aria-disabled={change.isPending}
          onClick={toggleFavourite}
          className={`${action} aria-pressed:bg-icon-hover aria-pressed:[&_path]:fill-current`}
        >
          <HeartIcon size={26} />
          <span className={label}>{favourite ? t("viewer.favouriteOff") : t("viewer.favouriteOn")}</span>
        </button>
        <button type="button" title={t("viewer.addToAlbum")} onClick={() => setChoosing(assetId)} className={action}>
          <AlbumIcon size={26} />
          <span className={label}>{t("viewer.addToAlbum")}</span>
        </button>
      </>
    ) : null}
    {mayWrite ? (
      <button type="button" title={t("viewer.moveToTrash")} aria-disabled={trash.isPending} onClick={moveToTrash} className={action}>
        <TrashIcon size={26} />
        <span className={label}>{t("viewer.moveToTrash")}</span>
      </button>
    ) : null}
    {item !== undefined ? <Download item={item} className={action} labelClass={label} up={!rail} /> : null}
    </>
  );

  return (
    <dialog
      ref={dialog}
      aria-label={t("viewer.photo")}
      onCancel={(event) => {
        // Escape in the album dialog closes that dialog only.
        if (event.target !== event.currentTarget) return;
        event.preventDefault();
        close();
      }}
      onKeyDown={(event) => {
        if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        if (keepsArrows(event.target)) return;
        // Nor are the arrows for the viewer while the album dialog is open over it.
        if (event.target instanceof Element && event.target.closest("dialog") !== event.currentTarget) return;
        event.preventDefault();
        void stepTo(event.key === "ArrowLeft" ? -1 : 1);
      }}
      className="m-0 h-dvh max-h-none w-screen max-w-none flex-col bg-viewer p-0 text-viewer-ink open:flex wide:flex-row"
    >
      <div className="viewer-dark relative flex min-h-0 min-w-0 flex-1 flex-col">
        <header className="@container flex min-w-0 items-center gap-2 pt-[calc(0.25rem+env(safe-area-inset-top))] pr-[calc(0.5rem+env(safe-area-inset-right))] pb-1 pl-[calc(0.5rem+env(safe-area-inset-left))]">
          <IconButton label={t("common.close")} onClick={close} className="size-12">
            <CloseIcon size={26} />
          </IconButton>
          <h1 className="m-0 flex min-w-0 flex-1 flex-col text-base font-normal rail:flex-row rail:flex-wrap rail:items-baseline rail:gap-x-3">
            <When captured={item?.captured} />
          </h1>
          {faces.length > 0 ? (
            <button type="button" aria-pressed={boxes} title={t("faces.showFaces")} onClick={toggleBoxes} className={`${action} aria-pressed:bg-icon-hover`}>
              <FaceBoxIcon size={26} />
              <span className={label}>{t("faces.showFaces")}</span>
            </button>
          ) : null}
          {shared ? null : <button type="button" aria-pressed={details} title={t("viewer.details")} onClick={toggleDetails} className={`${action} aria-pressed:bg-icon-hover`}>
            <DetailsIcon size={26} />
            <span className={label}>{t("viewer.details")}</span>
          </button>}
          {rail ? actions : null}
        </header>
        {moved !== null ? (
          <output className="flex flex-wrap items-center justify-center gap-3 px-4 py-1 text-sm">
            <span>{t("viewer.movedToTrash")}</span>
            <Button onClick={undo}>
              {t("viewer.undo")}
            </Button>
          </output>
        ) : null}
        {change.isError ? (
          <output className="block px-4">
            <ErrorText error={change.error} />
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
            <Stage
              key={item.id}
              item={item}
              {...(boxes && faces.length > 0 ? { overlay: <FaceBoxes faces={faces} writer={mayWrite} onAsk={setAsking} /> } : {})}
            />
            <Caption item={item} />
            {faces.length > 0 ? <FacesRow slug={slug} asset={assetId} faces={faces} writer={mayWrite} onAsk={setAsking} /> : null}
          </>
        )}
        <div className="flex items-center justify-between px-2 pb-[calc(0.5rem+env(safe-area-inset-bottom))] rail:pointer-events-none rail:absolute rail:inset-x-2 rail:top-1/2 rail:-translate-y-1/2 rail:pt-0 rail:pr-[env(safe-area-inset-right)] rail:pb-0 rail:pl-[env(safe-area-inset-left)]">
          <button type="button" aria-label={t("viewer.previous")} title={t("viewer.previous")} disabled={!canPrevious} onClick={() => void stepTo(-1)} className={nav}>
            <BackIcon size={24} />
          </button>
          {rail ? null : <div className="flex min-w-0 items-center gap-1">{actions}</div>}
          <button type="button" aria-label={t("viewer.next")} title={t("viewer.next")} disabled={!canNext} onClick={() => void stepTo(1)} className={nav}>
            <NextIcon size={24} />
          </button>
        </div>
      </div>
      {details && !shared ? (
        <aside className="max-h-[60%] min-w-0 flex-none overflow-auto bg-surface p-4 text-ink wide:max-h-none wide:w-[340px] wide:flex-none">
          <Details assetId={assetId} slug={slug} writer={mayWrite} />
        </aside>
      ) : null}
      {asking !== null ? <FaceQuestion slug={slug} asset={assetId} face={asking} onClose={() => setAsking(null)} /> : null}
      {choosing !== null ? (
        <AlbumDialog
          slug={slug}
          onClose={() => setChoosing(null)}
          onChosen={(album) => {
            setChoosing(null);
            change.mutate({ op: "album.add", args: { album_id: album.album_id, assets: [choosing] } });
          }}
        />
      ) : null}
    </dialog>
  );
}
