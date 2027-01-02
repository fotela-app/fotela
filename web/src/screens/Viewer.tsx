import { useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { useNavigate, useRouter, useRouterState } from "@tanstack/react-router";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { monthQuery, useAsset, useCollection, type CollectionFilter, useFacesOn, useLibraries, useMonth, useMonths, useMoveToTrash, useOp, useRestore, useTimeline } from "../api/queries";
import { ApiError } from "../api/client";
import type { AssetFace, Item, TimelinePage } from "../api/shapes";
import { forgetTakenOut } from "../faces/takenOut";
import { TakenOutLine } from "../faces/TakenOutLine";
import { Unsaved } from "../faces/Unsaved";
import { formatMoment, formatShortDay, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { useWide } from "../shell/useWide";
import { AlbumDialog } from "../organise/AlbumDialog";
import { AlbumIcon, BackIcon, Button, capsule, CheckIcon, circle, DetailsIcon, DotsIcon, FaceBoxIcon, HeartIcon, NextIcon, ShowSidebar, TagIcon, tool, TrashIcon, useSidebar, useToolbarHere } from "../ui";
import type { Address } from "./timeline/Tile";
import { InfoCard } from "./viewer/Details";
import { Download, DownloadEntries } from "./viewer/Download";
import { positionOf } from "./viewer/facts";
import { FaceBoxes, FaceQuestion, shownFaces } from "./viewer/Faces";
import { Filmstrip } from "./viewer/Filmstrip";
import { shrinkInto } from "./viewer/grow";
import { Menu, menuEntry } from "./viewer/Menu";
import { acrossMonths, neighbours, stripAcross } from "./viewer/neighbours";
import { isVideo, Stage } from "./viewer/Stage";

// Whether the information card is open is remembered for the session (`sessionStorage`); until it is opened or closed,
// it is open where there is room for it beside the photo and the sidebar (1060 px and wider). The faces' boxes are
// remembered while the page is open.
const INFO_KEY = "fotela.viewer.info";
const CARD_ROOM = "(min-width: 1060px)";
function infoAtFirst(): boolean {
  let kept: string | null = null;
  try {
    kept = window.sessionStorage.getItem(INFO_KEY);
  } catch {
    // No storage (a private window may refuse it): as if never chosen.
  }
  if (kept === "open" || kept === "closed") return kept === "open";
  return typeof window.matchMedia === "function" && window.matchMedia(CARD_ROOM).matches;
}
function keepInfo(open: boolean) {
  try {
    window.sessionStorage.setItem(INFO_KEY, open ? "open" : "closed");
  } catch {
    // Not kept: the next photo page opens as at first.
  }
}
let boxesShown = false;

const AHEAD = 12;

/** The nearest month in the direction (-1 newer, 1 older) that has any photo; `months` is newest first. */
function nearest(months: readonly { month: string; count: number }[], at: number, by: -1 | 1): string | undefined {
  if (at < 0) return undefined;
  const side = by < 0 ? months.slice(0, at).reverse() : months.slice(at + 1);
  return side.find((one) => one.count > 0)?.month;
}

function isField(target: EventTarget | null): target is HTMLElement {
  return target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
}

/** A field or a player takes the keys for itself: the arrows, and the letters typed. */
function keepsKeys(target: EventTarget | null): boolean {
  return target instanceof HTMLVideoElement || isField(target);
}

/** Between the parts of the date line: held to the part before it, so that a line never begins with it. */
const BETWEEN = "\u00a0· ";

/**
 * Under the title: when it was taken ("21 November 2026 at 10:35"; on a phone the day alone, "21 Nov 2026"), and in the
 * dated timeline where it is among all, on one line where it fits (on a phone it may take two).
 */
function When({ captured, position, wide }: { captured: string | undefined; position: { n: number; total: number } | null; wide: boolean }) {
  const when = captured === undefined ? null : wide ? formatMoment(captured) : formatShortDay(captured);
  return (
    <p className="m-0 text-xs leading-tight text-muted rail:truncate">
      {captured === undefined || when === null ? <span>{t("viewer.noDate")}</span> : <time dateTime={captured}>{when}</time>}
      {position !== null ? (
        <>
          {BETWEEN}
          <span>{t("viewer.position", { n: position.n, total: position.total })}</span>
        </>
      ) : null}
    </p>
  );
}

/** A swipe's step: 1 (next) for a finger moved left, -1 for right, when it went at least 48 px and mostly sideways; else 0. */
export function swipeStep(dx: number, dy: number): -1 | 0 | 1 {
  if (Math.abs(dx) < 48 || Math.abs(dx) < 1.5 * Math.abs(dy)) return 0;
  return dx < 0 ? 1 : -1;
}

/** What the viewer steps through: the dated months, the cursor list of the undated, or a collection's. */
export type Source =
  | { kind: "dated" }
  | { kind: "undated" }
  /** `back` is the grid's address; the viewer's is `back.to + "/$assetId"`, with `back`'s params and search. */
  | { kind: "collection"; filter: CollectionFilter; back: Address };

/** Previous and next: over the stage, shown while the pointer is on it or one has the focus, and always on a touch screen. */
const NAV = `${circle} pointer-events-auto opacity-0 transition-opacity group-hover/stage:opacity-100 focus-visible:opacity-100 disabled:invisible pointer-coarse:opacity-100`;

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
  const wide = useWide();
  const swipe = useRef<{ x: number; y: number } | null>(null);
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
  // The asset's detail: its title for the toolbar, its faces, and what the card shows. A photo of the loaded pages is
  // shown without waiting for it.
  const asset = useAsset(assetId);
  const item: Item | undefined = found ?? asset.data;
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
  // The filmstrip: the loaded list, or the loaded months around this one (read from the cache beyond the neighbours).
  const strip = listed
    ? items
    : month === undefined
      ? []
      : stripAcross(months, (name) => monthItems(name) ?? client.getQueryData<Item[]>(monthQuery(slug, name).queryKey), month);

  // Beside the sidebar, which can be used, the photo takes the page's place (the page behind it is inert); without room
  // for that it is a modal dialog over the window. The one turns into the other as the window is resized, and what had
  // the focus keeps it.
  const dialog = useRef<HTMLDialogElement>(null);
  const { shown: sidebar, room } = useSidebar();
  useToolbarHere();
  const focused = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (room) element.show();
    else element.showModal();
    // A dialog already open over the photo is opened again: the modal one shown last is on top, and the browser may
    // no longer give Escape to one whose parent was closed and shown under it.
    for (const over of document.querySelectorAll<HTMLDialogElement>("dialog[open]")) {
      if (over === element) continue;
      over.close();
      over.showModal();
    }
    (focused.current ?? element.querySelector<HTMLElement>("[data-back]"))?.focus({ preventScroll: true });
    return () => {
      const active = document.activeElement;
      focused.current = active instanceof HTMLElement && element.contains(active) ? active : null;
      element.close();
    };
  }, [room]);

  const [info, setInfo] = useState(infoAtFirst);
  const showInfo = (open: boolean) => {
    keepInfo(open);
    setInfo(open);
  };
  // Asked from the menu: the card opens with its tag field in the focus.
  const [tagging, setTagging] = useState(0);
  useEffect(() => {
    if (tagging === 0) return;
    const frame = requestAnimationFrame(() => dialog.current?.querySelector<HTMLElement>("[data-tag-input]")?.focus());
    return () => cancelAnimationFrame(frame);
  }, [tagging]);

  const leave = () => {
    if (fromTimeline) router.history.back();
    else if (source.kind === "collection") void navigate({ ...source.back, replace: true } as never);
    else if (undated) void navigate({ to: "/no-date/$slug", params: { slug }, replace: true });
    else void navigate({ to: "/photos/$slug", params: { slug }, replace: true });
  };

  // Once: a second Escape while the photo shrinks into its tile must not go back a page further.
  const closing = useRef(false);
  // A photo that left its list, or was just trashed, has no tile to shrink into: none is waited for.
  const shut = (gone: boolean) => {
    if (closing.current) return;
    closing.current = true;
    if (gone) leave();
    else shrinkInto(assetId, leave);
  };
  const close = () => shut(listed && index < 0);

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
  const detail = asset.data?.id === assetId ? asset.data : undefined;
  const faces = shared || !facesOn ? [] : shownFaces(detail?.faces, mayWrite);
  const [boxes, setBoxes] = useState(boxesShown);
  const toggleBoxes = () => {
    boxesShown = !boxes;
    setBoxes(boxesShown);
  };
  const [asking, setAsking] = useState<AssetFace | null>(null);
  // On a person's page what was taken out can be put back once the photo is closed; elsewhere only here.
  const ofPerson = source.kind === "collection" && "person" in source.filter;
  useEffect(() => (ofPerson ? undefined : forgetTakenOut), [ofPerson]);
  const favourite = detail?.favorite ?? item?.favorite ?? false;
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
          else shut(true);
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

  const notFound = asset.error instanceof ApiError && asset.error.status === 404;
  const body =
    item !== undefined ? null : asset.isError ? (
      notFound ? (
        <p>{t("common.notFound")}</p>
      ) : (
        <div className="flex flex-col items-start gap-4">
          <ErrorText error={asset.error} />
          <Button onClick={() => void asset.refetch()}>{t("common.tryAgain")}</Button>
        </div>
      )
    ) : (
      <p aria-busy="true">{t("common.loading")}</p>
    );

  // The photo's title when it has one, else its file's name.
  const heading = detail?.title ?? item?.name;
  const where = listed || month === undefined ? null : positionOf(months, month, position);
  const card = info && !shared && item !== undefined;
  const actions = item !== undefined || mayWrite;
  const more = { album: mayWrite && item !== undefined, tag: mayWrite && item !== undefined && !shared, faces: faces.length > 0 };

  const keys = (event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
    const element = dialog.current;
    const { target, key } = event;
    if (element === null) return;
    if (key === "Escape") {
      // In a field of the photo's, it leaves the field: what is typed stays, and the next one closes the photo.
      // Prevented here, a modal dialog gets no `cancel` for it.
      if (isField(target) && target.closest("dialog") === element) {
        event.preventDefault();
        target.blur();
        return;
      }
      // A modal dialog has the browser's `cancel` for it. Escape in a dialog over the photo closes that dialog only.
      if (!room || [...document.querySelectorAll("dialog[open]")].some((one) => one !== element)) return;
      event.preventDefault();
      close();
      return;
    }
    // The photo's own keys: with the focus in it, or nowhere (a click on the photo). Not while a dialog is open over it.
    if (!(target instanceof Element) || (target !== document.body && target.closest("dialog") !== element) || keepsKeys(target)) return;
    if ((key === "ArrowLeft" || key === "ArrowRight") && !event.shiftKey) {
      event.preventDefault();
      void stepTo(key === "ArrowLeft" ? -1 : 1);
    } else if ((key === "i" || key === "I") && !shared && item !== undefined) {
      event.preventDefault();
      showInfo(!info);
    } else if ((key === "f" || key === "F") && mayWrite && item !== undefined) {
      event.preventDefault();
      toggleFavourite();
    }
  };
  const latest = useRef(keys);
  useEffect(() => {
    latest.current = keys;
  });
  useEffect(() => {
    const listen = (event: KeyboardEvent) => latest.current(event);
    window.addEventListener("keydown", listen);
    return () => window.removeEventListener("keydown", listen);
  }, []);

  const title = heading ?? (item !== undefined && isVideo(item) ? t("viewer.video") : t("viewer.photo"));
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
      // Over the toolbar, and what else stays over the page; the uploads, later in the document, are over it.
      className={`fixed inset-0 z-30 m-0 h-auto max-h-none w-auto max-w-none flex-col overflow-hidden border-0 bg-bg p-0 text-ink backdrop:bg-transparent open:flex ${sidebar ? "side:left-59" : ""}`}
    >
      {/* Over the information card, which a menu of the toolbar reaches. */}
      <header className="relative z-20 grid min-h-13 flex-none grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 pr-[calc(0.625rem+env(safe-area-inset-right))] pl-[calc(0.625rem+env(safe-area-inset-left))] rail:grid-cols-[minmax(max-content,1fr)_minmax(0,auto)_minmax(max-content,1fr)] rail:pr-3 rail:pl-4">
        <div className="flex items-center gap-2">
          {room && !sidebar ? <ShowSidebar room /> : null}
          <button type="button" data-back aria-label={t("viewer.back")} title={t("viewer.back")} onClick={close} className={circle}>
            <BackIcon size={18} />
          </button>
        </div>
        <div className="min-w-0 rail:text-center">
          <h1 translate={heading === undefined ? undefined : "no"} title={title} className="m-0 truncate text-md leading-tight font-bold tracking-[-0.01em]">
            {title}
          </h1>
          {item !== undefined ? <When captured={item.captured} position={where} wide={wide} /> : null}
        </div>
        <div className="flex items-center justify-end">
          {actions ? (
            <div className={capsule}>
              {shared || item === undefined ? null : (
                <button type="button" aria-pressed={info} title={t("viewer.info")} onClick={() => showInfo(!info)} className={tool}>
                  <DetailsIcon size={18} />
                  <span className="sr-only">{t("viewer.info")}</span>
                </button>
              )}
              {mayWrite && item !== undefined ? (
                <button
                  type="button"
                  aria-pressed={favourite}
                  title={favourite ? t("viewer.favouriteOff") : t("viewer.favouriteOn")}
                  aria-disabled={change.isPending}
                  onClick={toggleFavourite}
                  className={`${tool} aria-pressed:[&_path]:fill-current`}
                >
                  <HeartIcon size={18} />
                  <span className="sr-only">{favourite ? t("viewer.favouriteOff") : t("viewer.favouriteOn")}</span>
                </button>
              ) : null}
              {item !== undefined && wide ? <Download item={item} className={tool} /> : null}
              {mayWrite ? (
                <button type="button" title={t("viewer.moveToTrash")} aria-disabled={trash.isPending} onClick={moveToTrash} className={tool}>
                  <TrashIcon size={18} />
                  <span className="sr-only">{t("viewer.moveToTrash")}</span>
                </button>
              ) : null}
              {/* On a phone Download is in this menu, so that the bar has four actions as the mockup's. */}
              {more.album || more.tag || more.faces || (item !== undefined && !wide) ? (
                <Menu label={t("viewer.more")} icon={<DotsIcon size={18} />} className={tool}>
                  {(done) => (
                    <>
                      {item !== undefined && !wide ? <DownloadEntries item={item} close={done} inMore /> : null}
                      {more.album ? (
                        <button
                          type="button"
                          role="menuitem"
                          onClick={() => {
                            done();
                            setChoosing(assetId);
                          }}
                          className={menuEntry}
                        >
                          <AlbumIcon size={18} />
                          {t("viewer.addToAlbum")}
                        </button>
                      ) : null}
                      {more.tag ? (
                        <button
                          type="button"
                          role="menuitem"
                          onClick={() => {
                            done();
                            showInfo(true);
                            setTagging((was) => was + 1);
                          }}
                          className={menuEntry}
                        >
                          <TagIcon size={18} />
                          {t("viewer.addTag")}
                        </button>
                      ) : null}
                      {more.faces ? (
                        <button
                          type="button"
                          role="menuitemcheckbox"
                          aria-checked={boxes}
                          onClick={() => {
                            done();
                            toggleBoxes();
                          }}
                          className={menuEntry}
                        >
                          <FaceBoxIcon size={18} />
                          <span className="flex-1">{t("faces.showFaces")}</span>
                          <span className={boxes ? "text-accent group-hover/item:text-on-accent group-focus-visible/item:text-on-accent" : "invisible"}>
                            <CheckIcon size={16} />
                          </span>
                        </button>
                      ) : null}
                    </>
                  )}
                </Menu>
              ) : null}
            </div>
          ) : null}
        </div>
      </header>
      <div className="flex flex-none flex-col items-center gap-1 px-4 empty:hidden">
        {moved !== null ? (
          <output className="flex flex-wrap items-center justify-center gap-3 text-sm">
            <span>{t("viewer.movedToTrash")}</span>
            <Button onClick={undo}>{t("viewer.undo")}</Button>
          </output>
        ) : null}
        {change.isError ? (
          <output className="block">
            <ErrorText error={change.error} />
          </output>
        ) : null}
        {trash.isError || restore.isError ? <ErrorText error={trash.error ?? restore.error} /> : null}
        {facesOn && mayWrite ? <TakenOutLine slug={slug} className="flex flex-wrap items-center justify-center gap-3 text-sm" /> : null}
        {facesOn && !shared ? <Unsaved /> : null}
      </div>
      <div
        data-card={card || undefined}
        // A finger swiped sideways across the photo steps to the next or the previous one (the phone has no arrows).
        onPointerDown={(event) => {
          swipe.current = event.pointerType === "touch" ? { x: event.clientX, y: event.clientY } : null;
        }}
        onPointerCancel={() => {
          swipe.current = null;
        }}
        onPointerUp={(event) => {
          const from = swipe.current;
          swipe.current = null;
          if (from === null || event.pointerType !== "touch") return;
          const step = swipeStep(event.clientX - from.x, event.clientY - from.y);
          if (step === 1 && canNext) void stepTo(1);
          if (step === -1 && canPrevious) void stepTo(-1);
        }}
        className="group/stage relative min-h-0 flex-1 touch-pan-y touch-pinch-zoom"
      >
        {item === undefined ? (
          <div className="p-4">{body}</div>
        ) : (
          <div
            data-stage
            // Beside the card from 900 px. Below, the card covers the photo's right side; on a phone the photo is
            // seen whole above it.
            className={`absolute inset-0 flex items-center justify-center py-1 transition-[padding] duration-200 rail:px-3 ${card ? "side:pr-80 max-rail:bottom-[62%]" : ""}`}
          >
            <Stage
              key={item.id}
              item={item}
              {...(detail?.width !== undefined && detail.height !== undefined ? { edge: Math.max(detail.width, detail.height) } : {})}
              {...(boxes && faces.length > 0 ? { overlay: <FaceBoxes faces={faces} writer={mayWrite} onAsk={setAsking} /> } : {})}
            />
          </div>
        )}
        {/* On a phone's touch screen the arrows give way to a swipe, as in the mockup. */}
        <div className={`pointer-events-none absolute inset-y-0 left-0 flex items-center justify-between px-3.5 pointer-coarse:max-rail:hidden ${card ? "right-77 max-rail:hidden" : "right-0"}`}>
          <button type="button" aria-label={t("viewer.previous")} title={t("viewer.previous")} disabled={!canPrevious} onClick={() => void stepTo(-1)} className={NAV}>
            <BackIcon size={18} />
          </button>
          <button type="button" aria-label={t("viewer.next")} title={t("viewer.next")} disabled={!canNext} onClick={() => void stepTo(1)} className={NAV}>
            <NextIcon size={18} />
          </button>
        </div>
        {card ? <InfoCard assetId={assetId} slug={slug} writer={mayWrite} faces={faces} onClose={() => showInfo(false)} /> : null}
      </div>
      <Filmstrip items={strip} current={assetId} onOpen={open} />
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
