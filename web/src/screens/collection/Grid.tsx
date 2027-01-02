import { Outlet, useRouter, useRouterState } from "@tanstack/react-router";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useCollection, type CollectionFilter } from "../../api/queries";
import type { Item } from "../../api/shapes";
import { t } from "../../i18n";
import { selectAll, selection, useSelectionScope, type Scope } from "../../organise/selection";
import { ErrorText } from "../../shell/ErrorText";
import { Button, type Heading } from "../../ui";
import { groupByDay } from "../timeline/groups";
import { move, page, selectionKey } from "../timeline/keys";
import { GUTTER, layoutDays, optionsFor, type Band } from "../timeline/layout";
import { BAR, photoToKeep, scrollBefore, scrollToKeep, tileBox, type Kept, type Row } from "../timeline/place";
import { rangeBetween } from "../timeline/range";
import { checkPlace, DayHeading, dayHover, dayKeyOf, measureLabel } from "../timeline/heading";
import { useSize } from "../timeline/size";
import { seenFrom, Skeleton, Tile, type Address } from "../timeline/Tile";
import { Toolbar } from "../timeline/Toolbar";
import { UploadHere } from "../../upload/UploadButton";

/** The room a phone's tabs take at the bottom of the window. */
const TABS = 80;
const UNDATED = "undated";
/** The one group of a collection that is not in the order of its dates. */
const ALL = "all";

/** The id of the asset the viewer is open on, if it is open. */
function useOpenAsset(): string | undefined {
  return useRouterState({
    select: (state) => {
      const params = state.matches.at(-1)?.params as Record<string, unknown> | undefined;
      const id = params?.["assetId"];
      return typeof id === "string" ? id : undefined;
    },
  });
}

/** The tile of `id` in the list, if it is in the document. */
function tileIn(element: HTMLElement | null, id: string): HTMLElement | undefined {
  return Array.from(element?.querySelectorAll<HTMLElement>("[data-asset]") ?? []).find((one) => one.dataset["asset"] === id);
}

/** One band: its tiles, placed from the layout. */
const BandView = memo(function BandView({
  band,
  items,
  slug,
  tabStop,
  selectable,
  link,
  onPick,
}: {
  band: Band;
  items: ReadonlyMap<string, Item>;
  slug: string;
  /** The tile of this band that Tab stops at, if it is in this band. */
  tabStop: string | undefined;
  /** The scope is a writer's: each tile has a check. */
  selectable: boolean;
  link: (id: string) => Address;
  /** Stable across renders, so that the band stays memoised. */
  onPick: (id: string, how: { shift: boolean }) => void;
}) {
  return (
    <>
      {band.heading === null ? null : (
        <DayHeading heading={band.heading}>
          {band.heading.key === UNDATED ? band.heading.label : <time dateTime={band.heading.key.slice(0, 10)}>{band.heading.label}</time>}
        </DayHeading>
      )}
      {band.cells.map((cell) => {
        const item = items.get(cell.id);
        return item === undefined ? null : (
          <Tile
            key={cell.id}
            item={item}
            slug={slug}
            undated={false}
            link={link(cell.id)}
            box={cell}
            tabIndex={cell.id === tabStop ? 0 : -1}
            selectable={selectable}
            check={checkPlace(band, cell)}
            day={dayKeyOf(band)}
            onPick={onPick}
          />
        );
      })}
    </>
  );
});

/**
 * A collection (the favourites, a tag, an album): under the toolbar with the collection's heading in it, as the dated
 * timeline has its dates, the tiles of the timeline in justified rows under a heading per day,
 * the dated first and then the undated under one "No date" heading, read 240 at a time in the server's order.
 * The next page is asked for when the end is within two windows. A person's photos with the least sure first are in
 * no order of dates, and have no headings.
 */
export function Grid({
  slug,
  filter,
  scope,
  heading,
  title,
  empty,
  link,
}: {
  slug: string;
  filter: CollectionFilter;
  /** The selection scope: key, writer, all = filter, and album/tag/favorites as the screen says. */
  scope: Scope;
  /** What the toolbar says at its left. */
  heading: Heading;
  /** What there is no room for in the toolbar, between it and the photos (at its own edges); it scrolls away. */
  title?: ReactNode;
  /** What an empty collection says. */
  empty: string;
  /** Where a tile opens the viewer. Stable across renders (`useCallback`), so that the bands stay memoised. */
  link: (id: string) => Address;
}) {
  useSelectionScope(scope);
  const query = useCollection(slug, filter);
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = query;
  const items = useMemo(() => data?.pages.flatMap((page) => page.items) ?? [], [data]);
  const loaded = items.length;
  const router = useRouter();
  const open = useOpenAsset();
  const writer = scope.writer;
  const size = useSize();
  // Where the photos start being seen, from the top of the window: the bottom of the toolbar, measured.
  const [top, setTop] = useState(BAR);

  // The list's width, and where it starts in the document.
  const [element, setElement] = useState<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);
  const [margin, setMargin] = useState(0);
  useLayoutEffect(() => {
    if (element === null) return;
    const observer = new ResizeObserver((entries) => {
      const found = entries.at(-1)?.contentRect.width ?? 0;
      setWidth(Math.floor(found));
      setMargin(Math.round(element.getBoundingClientRect().top + window.scrollY));
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [element]);

  const byDate = !("person" in filter && filter.order === "unsure");
  // The dated days, then one group of the undated: the bands keep their keys when a page is appended.
  const { layout, rows, byId } = useMemo(() => {
    const options = optionsFor(width, size);
    const pieceOf = (item: Item) => (item.aspect === undefined ? { id: item.id } : { id: item.id, aspect: item.aspect });
    const days: Parameters<typeof layoutDays>[0] = !byDate
      ? [{ key: ALL, label: null, labelWidth: 0, pieces: items.map(pieceOf) }]
      : groupByDay(items.filter((item) => item.captured !== undefined), true).map((day) => ({ ...day, labelWidth: day.label === null ? 0 : measureLabel(day.label) }));
    const rest = byDate ? items.filter((item) => item.captured === undefined) : [];
    if (rest.length > 0) {
      const label = t("collections.noDate");
      days.push({ key: UNDATED, label, labelWidth: measureLabel(label), pieces: rest.map(pieceOf) });
    }
    const layout = width > 0 ? layoutDays(days, options) : { height: 0, bands: [] };
    const rows: Row[] = layout.bands.map((band) => ({ key: band.key, month: UNDATED, start: band.top, size: band.height, band }));
    return { layout, rows, byId: new Map(items.map((item) => [item.id, item])) as ReadonlyMap<string, Item> };
  }, [items, byDate, width, size]);

  const more = data !== undefined && hasNextPage && !isFetchNextPageError;
  // A key that ran past the last band, to be tried once more when the next page is in.
  const retry = useRef<{ from: string; key: string; extend: boolean } | null>(null);
  // The tile last focused: the one Tab stops at.
  const [roving, setRoving] = useState<string | null>(null);
  const now = useRef({ rows, margin, top, more, isFetching, open, height: layout.height, element });
  useLayoutEffect(() => {
    now.current = { rows, margin, top, more, isFetching, open, height: layout.height, element };
  });

  // What is loaded and who is looking, read through a ref so that the callbacks below stay the same and the bands memoised.
  const picking = useRef({ items, byId, writer });
  useLayoutEffect(() => {
    picking.current = { items, byId, writer };
  });
  /** Selects the loaded tiles from the anchor to `id`; the anchor stays. */
  const selectTo = useCallback((id: string) => {
    const { items, byId } = picking.current;
    const range = rangeBetween(items.map((one) => one.id), selection.anchor(), id);
    selection.select(range, range.flatMap((one) => byId.get(one) ?? []));
  }, []);
  /** What a pick means here: with Shift and an anchor, the range to it; otherwise the one tile toggled. */
  const onPick = useCallback(
    (id: string, how: { shift: boolean }) => {
      if (how.shift && selection.anchor() !== null) selectTo(id);
      else selection.toggle(id, picking.current.byId.get(id));
    },
    [selectTo],
  );

  // The next page, when the last band is within two windows of the bottom of the window.
  const reach = useCallback(() => {
    const here = now.current;
    if (!here.more || here.isFetching || here.rows.length === 0) return;
    const end = here.margin + here.height;
    if (end - (window.scrollY + window.innerHeight) >= 2 * window.innerHeight) return;
    // Until the next render says so, a scroll event that follows must not ask again: that would cancel this one.
    here.isFetching = true;
    void fetchNextPage();
  }, [fetchNextPage]);
  useEffect(() => {
    reach();
  }, [reach, layout, margin, more, isFetching]);
  useEffect(() => {
    window.addEventListener("scroll", reach, { passive: true });
    return () => window.removeEventListener("scroll", reach);
  }, [reach]);

  // Where the page was at the last scroll: rows made lower can end above where it is, and the browser moves it at once.
  const lastY = useRef(0);
  useEffect(() => {
    const read = () => {
      lastY.current = window.scrollY;
    };
    read();
    window.addEventListener("scroll", read, { passive: true });
    return () => window.removeEventListener("scroll", read);
  }, []);

  // A reread that changes what is above, or the size of the rows, keeps the photo seen at the top where it was, before
  // it is painted: the same one through a drag of the slider.
  const before = useRef<Row[]>([]);
  const kept = useRef<Kept | null>(null);
  useLayoutEffect(() => {
    const was = before.current;
    before.current = rows;
    if (was === rows || was.length === 0) return;
    const scrollY = scrollBefore(window.scrollY, lastY.current, document.documentElement.scrollHeight - window.innerHeight);
    // At the very top new photos appear, unless a smaller size has brought the page there keeping a photo.
    if (scrollY <= 0 && kept.current?.scrollY !== scrollY) return;
    const photo = photoToKeep(was, scrollY, margin, top, kept.current);
    const to = photo === null ? null : scrollToKeep(rows, photo, top);
    if (photo === null || to === null) return;
    if (margin + to !== window.scrollY) {
      window.scrollTo(0, margin + to);
      lastY.current = window.scrollY;
    }
    kept.current = { ...photo, scrollY: window.scrollY };
  }, [rows, margin, top]);

  // The browser's own anchoring would correct a second time.
  useEffect(() => {
    const root = document.documentElement;
    const was = root.style.overflowAnchor;
    root.style.overflowAnchor = "none";
    return () => {
      root.style.overflowAnchor = was;
    };
  }, []);

  // Changing library starts at the top.
  const shown = useRef(slug);
  useEffect(() => {
    if (shown.current === slug) return;
    shown.current = slug;
    window.scrollTo(0, 0);
  }, [slug]);

  // Coming back from the viewer: the tile of the photo last shown, in view and focused.
  const focusing = useRef<string | null>(null);
  // The second bring, after the router's own restore, until it has come.
  const pending = useRef<(() => void) | null>(null);
  const last = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (open !== undefined) {
      last.current = open;
      return;
    }
    const id = last.current;
    last.current = undefined;
    if (id === undefined) return;
    const bring = () => {
      const { rows, margin, top, element } = now.current;
      const box = tileBox(rows, id);
      if (box === null) return;
      const y = window.scrollY - margin;
      if (box.top < y + top || box.bottom > y + window.innerHeight) window.scrollTo(0, Math.max(0, margin + box.top - top));
      // A tile not in the document yet is focused once the virtualiser has put it there.
      const tile = tileIn(element, id);
      if (tile === undefined) {
        focusing.current = id;
        return;
      }
      focusing.current = null;
      tile.focus({ preventScroll: true });
    };
    bring();
    // Going back, the router then puts the page where it was when the viewer was opened; the photo
    // last shown may be far from there.
    const here = router.state.location.pathname;
    const unsubscribe = router.subscribe("onRendered", (event) => {
      off();
      if (event.toLocation.pathname === here) bring();
    });
    const off = () => {
      unsubscribe();
      if (pending.current === off) pending.current = null;
    };
    pending.current = off;
    return off;
  }, [open, router]);

  // A person moving the page or the focus takes over from a focus and a bring still to come.
  useEffect(() => {
    const taken = () => {
      focusing.current = null;
      retry.current = null;
      pending.current?.();
    };
    // A key the grid has answered (on a tile, it stopped the browser's own answer) is not a person taking the page over.
    const keyTaken = (event: KeyboardEvent) => {
      const grid = now.current.element;
      if (!event.defaultPrevented || grid === null || !(event.target instanceof Node) || !grid.contains(event.target)) taken();
    };
    const passive = { passive: true } as const;
    window.addEventListener("wheel", taken, passive);
    window.addEventListener("touchstart", taken, passive);
    window.addEventListener("keydown", keyTaken);
    return () => {
      window.removeEventListener("wheel", taken);
      window.removeEventListener("touchstart", taken);
      window.removeEventListener("keydown", keyTaken);
    };
  }, []);

  // The focus goes to that tile once it is in the document.
  useEffect(() => {
    const id = focusing.current;
    if (id === null) return;
    const tile = tileIn(element, id);
    if (tile === undefined) return;
    focusing.current = null;
    tile.focus({ preventScroll: true });
  });

  /** Brings the band of a tile into view between the toolbar and the phone's tabs, and focuses the tile when it is there. */
  const goTo = useCallback((id: string) => {
    const { rows, margin, top, element } = now.current;
    const row = rows.find((one) => one.band?.cells.some((cell) => cell.id === id));
    if (row === undefined) return;
    const inset = window.innerWidth < 600 ? TABS : 0;
    const y = window.scrollY - margin;
    if (row.start < y + top) window.scrollTo(0, Math.max(0, margin + row.start - top));
    else if (row.start + row.size > y + window.innerHeight - inset) {
      window.scrollTo(0, Math.max(0, margin + row.start + row.size - window.innerHeight + inset));
    }
    // A tile already in the document is focused now; one the virtualiser has yet to render, after the next render.
    const tile = tileIn(element, id);
    if (tile === undefined) {
      focusing.current = id;
      return;
    }
    focusing.current = null;
    tile.focus({ preventScroll: true });
  }, []);

  /** What a key does from the tile `from`; false for a key that is not the grid's. */
  const keyMove = useCallback(
    (from: string, key: string, again: boolean, extend = false): boolean => {
      const { rows, more, isFetching } = now.current;
      const list = rows.map((row) => ({ cells: row.band?.cells ?? [], height: row.size }));
      const step = page(list, from, key, window.innerHeight) ?? move(list, from, key);
      if (step === null) return false;
      // A key the grid answers takes over from what was still to come: a focus, a bring, an earlier key to try again.
      if (!again) {
        focusing.current = null;
        retry.current = null;
        pending.current?.();
      }
      if ("id" in step) {
        // With Shift, the tiles from the anchor to where the focus lands are selected (here, so that a key that waited
        // for the next page selects when it is tried again).
        if (extend) selectTo(step.id);
        goTo(step.id);
        return true;
      }
      // Past the last band, the next page is asked for as scrolling does (unless it already is: reading starts two
      // windows ahead), and the key is tried again when it is in.
      if (step.edge === "down" && more) {
        retry.current = { from, key, extend };
        if (!isFetching) {
          now.current.isFetching = true;
          void fetchNextPage();
        }
      }
      return true;
    },
    [goTo, fetchNextPage, selectTo],
  );
  useEffect(() => {
    const again = retry.current;
    if (again === null) return;
    retry.current = null;
    keyMove(again.from, again.key, true, again.extend);
  }, [rows, keyMove]);

  // The keys of the grid, and which tile Tab stops at.
  useEffect(() => {
    if (element === null) return;
    const tileOf = (event: Event) => (event.target as HTMLElement | null)?.closest<HTMLElement>("[data-asset]") ?? null;
    const onKey = (event: KeyboardEvent) => {
      const tile = tileOf(event);
      const from = tile?.dataset["asset"];
      if (tile === null || from === undefined) return;
      // A writer's keys of the selection come first: x and Space toggle, Shift with a moving key extends, Ctrl/Cmd+A
      // selects every photo of the collection.
      const chosen = picking.current.writer ? selectionKey(event) : null;
      if (chosen === "toggle") {
        event.preventDefault();
        onPick(from, { shift: false });
        return;
      }
      if (chosen === "extend") {
        event.preventDefault();
        if (selection.anchor() === null) selection.setAnchor(from);
        keyMove(from, event.key, false, true);
        return;
      }
      if (chosen === "all") {
        event.preventDefault();
        void selectAll();
        return;
      }
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      // Enter as the link's own (which shift turns into a new window), and a reader's Space as a button's: both open
      // the viewer. A click no pointer made opens a writer's tile too, whatever is selected.
      if (event.key === " " || (event.key === "Enter" && !event.shiftKey)) {
        event.preventDefault();
        tile.click();
      } else if (keyMove(from, event.key, false)) event.preventDefault();
    };
    const onFocus = (event: FocusEvent) => {
      const id = tileOf(event)?.dataset["asset"];
      if (id !== undefined) setRoving(id);
    };
    element.addEventListener("keydown", onKey);
    element.addEventListener("focusin", onFocus);
    return () => {
      element.removeEventListener("keydown", onKey);
      element.removeEventListener("focusin", onFocus);
    };
  }, [element, keyMove, onPick]);

  const getItemKey = useCallback((index: number) => rows[index]?.key ?? index, [rows]);
  const estimateSize = useCallback((index: number) => rows[index]?.size ?? 0, [rows]);
  // The rule is for the React Compiler, which this page does not use: the virtualiser's answers are read afresh every render.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useWindowVirtualizer({ count: rows.length, getItemKey, estimateSize, overscan: 2, scrollMargin: margin });

  // Tab stops at the tile last focused, else the first one in view. While the page scrolls, a stop still in the
  // document stays: moving it at each band would draw two bands again every time one passes the toolbar.
  const virtuals = virtualizer.getVirtualItems();
  const rendered = new Set(virtuals.flatMap((virtual) => rows[virtual.index]?.band?.cells.map((cell) => cell.id) ?? []));
  const inView = virtuals.find((virtual) => virtual.start + virtual.size > window.scrollY + top) ?? virtuals[0];
  const stop = useRef<string | undefined>(undefined);
  const tabStop =
    roving !== null && rendered.has(roving)
      ? roving
      : virtualizer.isScrolling && stop.current !== undefined && rendered.has(stop.current)
        ? stop.current
        : rows[inView?.index ?? -1]?.band?.cells[0]?.id;
  stop.current = tabStop;

  const status =
    data === undefined
      ? ""
      : loaded === 0
        ? empty
        : hasNextPage
          ? ""
          : t("timeline.shown", { count: loaded });

  return (
    <main>
      <Toolbar slug={slug} sized={loaded > 0} onTop={setTop} heading={heading} />
      {title}
      <div inert={open !== undefined}>
        {data === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-start gap-4 p-4">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <Skeleton />
          )
        ) : loaded === 0 ? null : (
          <div className={GUTTER} style={seenFrom(top)}>
            <div ref={setElement} className="relative isolate" style={{ height: virtualizer.getTotalSize() }} {...dayHover}>
              {virtuals.map((virtual) => {
                const row = rows[virtual.index];
                if (row?.band == null) return null;
                const style = { height: virtual.size, transform: `translateY(${virtual.start - margin}px)` };
                return (
                  <div key={virtual.key} className="absolute inset-x-0 top-0" style={style}>
                    <BandView
                      band={row.band}
                      items={byId}
                      slug={slug}
                      tabStop={row.band.cells.some((cell) => cell.id === tabStop) ? tabStop : undefined}
                      selectable={writer}
                      link={link}
                      onPick={onPick}
                    />
                  </div>
                );
              })}
            </div>
          </div>
        )}
        {isFetchNextPageError ? (
          <div className="flex flex-col items-start gap-4 p-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void fetchNextPage()}>{t("common.tryAgain")}</Button>
          </div>
        ) : null}
        <output className={loaded === 0 && data !== undefined ? "block px-4 py-16 text-center text-muted" : "block p-4 text-muted"}>{status}</output>
        {loaded === 0 && data !== undefined && scope.album !== undefined ? <UploadHere /> : null}
      </div>
      <Outlet />
    </main>
  );
}
