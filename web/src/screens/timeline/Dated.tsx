import { useQueries, useQueryClient, type InfiniteData, type QueryClient } from "@tanstack/react-query";
import { Link, Outlet, useNavigate, useRouter, useRouterState } from "@tanstack/react-router";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { monthQuery, useLibraries, useMonths } from "../../api/queries";
import type { Item, TimelinePage } from "../../api/shapes";
import { t } from "../../i18n";
import { selection, useScope } from "../../organise/selection";
import { ErrorText, errorMessage } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Button, goLink, PhotosIcon } from "../../ui";
import { groupByDay } from "./groups";
import { move, page, selectionKey } from "./keys";
import { estimateHeight, GUTTER, layoutFlowing, optionsFor, type Band, type Day, type Layout, type Piece } from "./layout";
import {
  addressWriter,
  anchorOf,
  BAR,
  bandTop,
  correction,
  heldDelta,
  idleTracker,
  monthToShow,
  parsePlace,
  photoToKeep,
  placeAt,
  rowsOf,
  scrollBefore,
  scrollToKeep,
  slotsOf,
  tileBox,
  wantedMonths,
  whollyAbove,
  type Idle,
  type Kept,
  type Place,
  type Row,
  type Slot,
} from "./place";
import { idsAcross, monthsBetween } from "./monthRange";
import { RangeHeading } from "./RangeHeading";
import { Scrubber } from "./Scrubber";
import { useSize } from "./size";
import { seenFrom, Skeleton, Tile } from "./Tile";
import { LibraryLine, Toolbar } from "./Toolbar";
import { usePlace } from "../../upload/place";
import { UploadHere } from "../../upload/UploadButton";

/** The room a phone's tabs take at the bottom of the window. */
const TABS = 80;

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

/**
 * A month laid out, kept for as long as its items, the width, the row height, whether its first day's name has the
 * year, the pieces the month before gave it and whether the month after is laid out are the same. Its photos are one
 * run, its days sharing rows, flowing on from the month before and into the next (`layoutFlowing`): `carried` are the
 * pieces of its short last row given to the next month. `byId` and `starts` (each day by the id of its first photo)
 * hold the pieces it was given too, so that the bands it draws find them.
 */
type Laid = {
  items: Item[];
  width: number;
  rowHeight: number;
  withYear: boolean;
  given: string;
  last: boolean;
  layout: Layout;
  carried: Piece[];
  byId: ReadonlyMap<string, Item>;
  starts: ReadonlyMap<string, Day>;
};

/** The pieces given to a month, as a key: the same ids and shapes lay it out the same. */
const givenKey = (pieces: readonly Piece[]): string => pieces.map((piece) => `${piece.id}:${piece.aspect ?? ""}`).join(",");

/** Whether the photos given to `one` are still what they were when it was laid out: a favourite set on one of them, or a
 *  new version of its picture, is drawn by the month whose row it is in. */
const givenSame = (one: Laid, before: Laid | undefined, given: readonly Piece[]): boolean =>
  given.every(({ id }) => {
    const [day, was] = [before?.starts.get(id), one.starts.get(id)];
    return one.byId.get(id) === before?.byId.get(id) && day?.key === was?.key && day?.label === was?.label;
  });

const isPaged = (data: unknown): data is InfiniteData<TimelinePage> =>
  typeof data === "object" && data !== null && Array.isArray((data as { pages?: unknown }).pages);

/** The month an asset was taken in, from what has been read: the months, the paged timeline, or its own detail. */
function monthOfAsset(client: QueryClient, slug: string, id: string, applied: ReadonlyMap<string, Item[]>): string | undefined {
  const monthOf = (item: { captured?: string } | undefined) => item?.captured?.slice(0, 7);
  for (const items of applied.values()) {
    const found = items.find((item) => item.id === id);
    if (found !== undefined) return monthOf(found);
  }
  for (const [, data] of client.getQueriesData<unknown>({ queryKey: ["timeline", slug] })) {
    const items = Array.isArray(data) ? (data as Item[]) : isPaged(data) ? data.pages.flatMap((page) => page.items) : [];
    const found = items.find((item) => item.id === id);
    if (found !== undefined) return monthOf(found);
  }
  return monthOf(client.getQueryData<{ captured?: string }>(["asset", id]));
}

/** Whether every month whose height changed was wholly above the line at `top`: then the held formula is exact. */
function onlyAbove(before: readonly Slot[], after: readonly Slot[], scrollY: number, top: number): boolean {
  if (before.length !== after.length) return false;
  return before.every((slot, index) => {
    const now = after[index]!;
    return now.month === slot.month && (now.height === slot.height || whollyAbove(slot, scrollY, top));
  });
}

const NONE: ReadonlyMap<string, never> = new Map<string, never>();

/**
 * One band: its tiles, placed from the layout, each day's heading just before the day's first photo. The headings are
 * for screen readers, drawn nowhere (the dates in view are above the photos): in the document they are the timeline's
 * structure, a day at a time. It changes only when its month is laid out again.
 */
const BandView = memo(function BandView({
  band,
  items,
  starts,
  slug,
  tabStop,
  selectable,
  onPick,
}: {
  band: Band;
  items: ReadonlyMap<string, Item>;
  starts: ReadonlyMap<string, Day>;
  slug: string;
  /** The tile of this band that Tab stops at, if it is in this band. */
  tabStop: string | undefined;
  /** The scope is a writer's: each tile has a check. */
  selectable: boolean;
  /** Stable across renders, so that the band stays memoised. */
  onPick: (id: string, how: { shift: boolean }) => void;
}) {
  return band.cells.map((cell) => {
    const item = items.get(cell.id);
    if (item === undefined) return null;
    const day = starts.get(cell.id);
    return (
      <Fragment key={cell.id}>
        {day?.label == null ? null : (
          // Where its photo is, for a screen reader that shows or scrolls to what it reads.
          <h2 className="sr-only scroll-mt-(--seen) scroll-mb-20" style={{ left: cell.x, top: cell.y }}>
            <time dateTime={day.key.slice(0, 10)}>{day.label}</time>
          </h2>
        )}
        <Tile
          item={item}
          slug={slug}
          undated={false}
          box={cell}
          tabIndex={cell.id === tabStop ? 0 : -1}
          selectable={selectable}
          onPick={onPick}
        />
      </Fragment>
    );
  });
});

/** A month that could not be read: why, and reading it again. */
type Failed = { error: unknown; refetch: () => unknown };

/**
 * The rows near the window, placed by the virtualiser. It is its own component so that a band passing the window's
 * edge draws only these rows again, not the timeline with its reads and its place: while the page scrolls, that is
 * every few frames.
 */
function Rows({
  rows,
  margin,
  top,
  laid,
  slug,
  writer,
  roving,
  failed,
  onPick,
  setElement,
  onDrawn,
}: {
  rows: readonly Row[];
  margin: number;
  /** Where the photos start being seen, from the top of the window: under the toolbar. */
  top: number;
  laid: ReadonlyMap<string, Laid>;
  slug: string;
  writer: boolean;
  /** The tile last focused. */
  roving: string | null;
  failed: ReadonlyMap<string, Failed>;
  onPick: (id: string, how: { shift: boolean }) => void;
  setElement: (element: HTMLDivElement | null) => void;
  /** After each drawing of the rows: a tile waited for may be in the document now. */
  onDrawn: () => void;
}) {
  const getItemKey = useCallback((index: number) => rows[index]?.key ?? index, [rows]);
  const estimateSize = useCallback((index: number) => rows[index]?.size ?? 0, [rows]);
  // The rule is for the React Compiler, which this page does not use: the virtualiser's answers are read afresh every render.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useWindowVirtualizer({ count: rows.length, getItemKey, estimateSize, overscan: 4, scrollMargin: margin });

  // Tab stops at the tile last focused, else the first one in view. While the page scrolls, a stop still in the
  // document stays: moving it at each band would draw two bands again every time one passes the toolbar.
  const virtuals = virtualizer.getVirtualItems();
  const rendered = new Set(virtuals.flatMap((virtual) => rows[virtual.index]?.band?.cells.map((cell) => cell.id) ?? []));
  const line = (virtualizer.scrollOffset ?? 0) + top;
  const inView = virtuals.find((virtual) => rows[virtual.index]?.band != null && virtual.start + virtual.size > line);
  const first = inView ?? virtuals.find((virtual) => rows[virtual.index]?.band != null);
  const stop = useRef<string | undefined>(undefined);
  const tabStop =
    roving !== null && rendered.has(roving)
      ? roving
      : virtualizer.isScrolling && stop.current !== undefined && rendered.has(stop.current)
        ? stop.current
        : rows[first?.index ?? -1]?.band?.cells[0]?.id;
  stop.current = tabStop;

  // Every drawing: these rows are drawn again without the timeline, so it would not see the tile arrive.
  useEffect(onDrawn);

  // Isolated: nothing drawn in the rows, whatever its layer, comes over the toolbar they pass under.
  return (
    <div ref={setElement} className="relative isolate" style={{ height: virtualizer.getTotalSize() }}>
      {virtuals.map((virtual) => {
        const row = rows[virtual.index];
        if (row === undefined) return null;
        const style = { height: virtual.size, transform: `translateY(${virtual.start - margin}px)` };
        if (row.band !== null) {
          return (
            <div key={virtual.key} className="absolute inset-x-0 top-0" style={style}>
              <BandView
                band={row.band}
                items={laid.get(row.month)?.byId ?? NONE}
                starts={laid.get(row.month)?.starts ?? NONE}
                slug={slug}
                tabStop={row.band.cells.some((cell) => cell.id === tabStop) ? tabStop : undefined}
                selectable={writer}
                onPick={onPick}
              />
            </div>
          );
        }
        const error = failed.get(row.month);
        return error === undefined ? (
          <div
            key={virtual.key}
            aria-busy="true"
            className="absolute inset-x-0 top-0 animate-pulse bg-tile motion-reduce:animate-none"
            style={style}
          />
        ) : (
          <div key={virtual.key} className="absolute inset-x-0 top-0 overflow-hidden" style={style}>
            <div className="flex flex-col items-start gap-4 p-4">
              <ErrorText error={error.error} />
              <Button onClick={() => void error.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          </div>
        );
      })}
    </div>
  );
}

/**
 * The dated timeline: every month of the library in one scroll, newest first, each month's photos in justified rows
 * that its days share, with no date drawn between them: the dates in view are named above the photos. Months are read
 * when they come near the window; one not read yet holds its estimated height. Nothing on screen moves when a month
 * arrives: a month wholly above the window waits for scrolling to stop, and then its height and the scroll position
 * change in the same frame. The place is kept in the address.
 */
export function Dated({ slug }: { slug: string }) {
  const months = useMonths(slug);
  const list = months.data;
  const client = useQueryClient();
  const router = useRouter();
  const navigate = useNavigate();
  const open = useOpenAsset();
  // The screen declares the scope; only a writer's is ever set.
  const writer = useScope()?.writer === true;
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
      // Rounded: a fraction of a pixel more or less, read during a fling, is not a new margin to lay out again for.
      setMargin(Math.round(element.getBoundingClientRect().top + window.scrollY));
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [element]);

  // The items of each month as laid out; a month keeps them when it leaves the months that are read.
  const [applied, setApplied] = useState<ReadonlyMap<string, Item[]>>(() => new Map());
  // A cache, written as months are laid out: the same object for as long as the timeline is shown.
  const [laid] = useState(() => new Map<string, Laid>());
  const { slots, rows, rowHeight } = useMemo(() => {
    const options = optionsFor(width, size);
    const entries: { month: string; height: number; applied: boolean }[] = [];
    if (width > 0 && list !== undefined) {
      // The month laid out just before, whose short last row this one is given; none after a month not laid out.
      let before: Laid | undefined;
      list.forEach(({ month, count }, index) => {
        const items = applied.get(month);
        if (items === undefined) {
          entries.push({ month, height: estimateHeight(count, options), applied: false });
          before = undefined;
          return;
        }
        const withYear = index === 0 || list[index - 1]!.month.slice(0, 4) !== month.slice(0, 4);
        const carried = before?.carried ?? [];
        const given = givenKey(carried);
        const next = list[index + 1];
        const last = next === undefined || !applied.has(next.month);
        let one = laid.get(month);
        if (
          one === undefined ||
          one.items !== items ||
          one.width !== width ||
          one.rowHeight !== options.rowHeight ||
          one.withYear !== withYear ||
          one.given !== given ||
          !givenSame(one, before, carried) ||
          one.last !== last
        ) {
          const days = groupByDay(items, withYear);
          const flowing = layoutFlowing(month, days.flatMap((day) => day.pieces), carried, last, options);
          const byId = new Map(items.map((item) => [item.id, item]));
          const starts = new Map(days.map((day) => [day.pieces[0]!.id, day]));
          for (const piece of carried) {
            const item = before?.byId.get(piece.id);
            if (item !== undefined) byId.set(piece.id, item);
            const day = before?.starts.get(piece.id);
            if (day !== undefined) starts.set(piece.id, day);
          }
          one = { items, width, rowHeight: options.rowHeight, withYear, given, last, layout: flowing.layout, carried: flowing.carried, byId, starts };
          laid.set(month, one);
        }
        entries.push({ month, height: one.layout.height, applied: true });
        before = one;
      });
    }
    const slots = slotsOf(entries);
    return { slots, rows: rowsOf(slots, (month) => laid.get(month)?.layout.bands), rowHeight: options.rowHeight };
  }, [width, size, list, applied, laid]);

  // What handlers outside React's renders read: the latest of these.
  const now = useRef({ slots, rows, margin, top, list, applied, open, element, writer });
  useLayoutEffect(() => {
    now.current = { slots, rows, margin, top, list, applied, open, element, writer };
  });

  // Where a jump is going (goToMonth), until its month is laid out and in place.
  const target = useRef<{ month: string; asset?: string } | null>(null);
  // Until the first place is taken (the top, or the address's month), no month is wanted.
  const positioned = useRef(false);
  // The tile to focus once it is in the document, coming back from the viewer.
  const focusing = useRef<string | null>(null);
  // A key that ran past the loaded bands, to be tried again when the rows change until `month`, the one it waits
  // for, is laid out; given up when that month cannot be read or the page is taken elsewhere.
  const retry = useRef<{ from: string; key: string; month: string; extend: boolean } | null>(null);
  // The tile last focused: the one Tab stops at.
  const [roving, setRoving] = useState<string | null>(null);
  // Where the page was at the last scroll event, for the direction of the next one. A position this page sets
  // itself is not a direction the person took: after each, this is the new position.
  const lastY = useRef(0);
  const up = useRef(false);
  /** Takes note of where the page is, and which way it went. Also before months are applied: the browser tells of a move
   * a moment later, and may by then have brought the page up to a shorter timeline's end (`scrollBefore`). */
  const noteScroll = useCallback(() => {
    const y = window.scrollY;
    if (y !== lastY.current) up.current = y < lastY.current;
    lastY.current = y;
  }, []);

  const [wanted, setWanted] = useState<readonly string[]>([]);
  const want = useCallback(() => {
    if (!positioned.current) return;
    const { slots, margin } = now.current;
    const near = wantedMonths(slots, window.scrollY - margin, window.innerHeight);
    const goal = target.current?.month;
    const next = goal !== undefined && !near.includes(goal) ? [...near, goal] : near;
    setWanted((was) => (was.join() === next.join() ? was : next));
  }, []);

  /** Puts the jump's month just below the toolbar: where it is estimated, then exactly once it is laid out. */
  const place = useCallback(() => {
    const goal = target.current;
    if (goal === null) return;
    const { slots, rows, margin, top } = now.current;
    const slot = slots.find((one) => one.month === goal.month);
    if (slot === undefined) return;
    if (slot.applied) {
      target.current = null;
      window.scrollTo(0, Math.max(0, margin + (bandTop(rows, goal.month, goal.asset) ?? slot.top) - top));
    } else {
      window.scrollTo(0, Math.max(0, margin + slot.top - top));
    }
    lastY.current = window.scrollY;
    want();
  }, [want]);

  /** Shows `month` with the band holding `asset` (or its first band) just below the toolbar, at once. */
  const goToMonth = useCallback(
    (month: string, asset?: string) => {
      const shown = monthToShow((now.current.list ?? []).map((one) => one.month), month);
      if (shown === undefined) return;
      target.current = asset === undefined || shown !== month ? { month: shown } : { month: shown, asset };
      retry.current = null;
      positioned.current = true;
      place();
    },
    [place],
  );

  // The first place: the address's month, else the top.
  const asked = useRef<Place>(parsePlace(router.state.location.search as Record<string, unknown>));
  useLayoutEffect(() => {
    if (positioned.current || list === undefined || (list.length > 0 && slots.length === 0)) return;
    const { month, asset } = asked.current;
    if (month === undefined || list.length === 0) {
      positioned.current = true;
      window.scrollTo(0, 0);
      lastY.current = window.scrollY;
      want();
      return;
    }
    goToMonth(month, asset);
  }, [list, slots, goToMonth, want]);

  useEffect(() => {
    want();
  }, [slots, margin, want]);

  const results = useQueries({ queries: wanted.map((month) => monthQuery(slug, month)) });

  // Months read but not applied, because they arrived wholly above the window while it scrolled.
  const waiting = useRef(new Map<string, Item[]>());
  const idle = useRef<Idle | null>(null);
  const held = useRef(false);
  // The rows as they were last drawn, for keeping what is on screen where it is.
  const before = useRef<{ rows: Row[]; slots: Slot[]; rowHeight: number; width: number }>({ rows: [], slots: [], rowHeight: 0, width: 0 });

  // A month that arrives (or changes) is applied at once, unless it is wholly above the window while it scrolls.
  // This runs after every render (the results are new each time): the scroll position, which makes the browser lay
  // out what was just committed, is read only for a month that has arrived.
  useLayoutEffect(() => {
    let read: number | undefined;
    const scrollY = () => (read ??= window.scrollY);
    const still = idle.current?.isIdle() ?? true;
    let next: Map<string, Item[]> | null = null;
    wanted.forEach((month, index) => {
      const result = results[index];
      const data = result?.data;
      // A jump to a month that cannot be read ends where its slot is: it must not pull the page back there
      // every time another month arrives.
      if (data === undefined && result?.isError === true && target.current?.month === month) target.current = null;
      // Nor may a key waiting for that month move the focus there once it is read after all.
      if (data === undefined && result?.isError === true && retry.current?.month === month) retry.current = null;
      if (data === undefined) return;
      if (applied.get(month) === data) {
        waiting.current.delete(month);
        return;
      }
      const slot = slots.find((one) => one.month === month);
      const hold =
        !still && target.current?.month !== month && slot !== undefined && scrollY() > 0 && whollyAbove(slot, scrollY() - margin, top);
      if (hold) {
        waiting.current.set(month, data);
        return;
      }
      waiting.current.delete(month);
      (next ??= new Map(applied)).set(month, data);
    });
    // In this frame, before it is painted: a month that arrived takes its real height in the same frame as the
    // scroll that keeps what is on screen still.
    if (next === null) return;
    // Rows that changed in this very drawing are still to be kept in place, from the position noted before them.
    if (before.current.rows === rows) noteScroll();
    // oxlint-disable-next-line react/set-state-in-effect
    setApplied(next);
  }, [wanted, results, applied, rows, slots, margin, top, noteScroll]);

  // Every change of the rows keeps the row at the top of the window where it was, before it is painted.
  const kept = useRef<Kept | null>(null);
  useLayoutEffect(() => {
    const was = before.current;
    before.current = { rows, slots, rowHeight, width };
    const wasHeld = held.current;
    held.current = false;
    if (was.rows === rows) return;
    if (target.current !== null) {
      place();
      return;
    }
    const scrollY = scrollBefore(window.scrollY, lastY.current, document.documentElement.scrollHeight - window.innerHeight);
    if (was.rows.length === 0) return;
    // The photo kept through changes of size stays kept while only this page moves the page (a month's arrival too).
    const keeping = kept.current !== null && kept.current.scrollY === scrollY;
    const keep = (delta: number) => {
      if (scrollY + delta !== window.scrollY) {
        window.scrollTo(0, scrollY + delta);
        lastY.current = window.scrollY;
      }
      if (keeping) kept.current = { ...kept.current!, scrollY: window.scrollY };
    };
    // A new size of the photos, or a new width (the sidebar hidden or shown, the window's own): the photo seen at the
    // top keeps its place, the same one through a drag of the slider, or a sidebar hidden and shown again; at the very
    // top too, where a smaller size has brought the page keeping it.
    if ((rowHeight !== was.rowHeight || width !== was.width) && (scrollY > 0 || keeping)) {
      const photo = photoToKeep(was.rows, scrollY, margin, top, kept.current);
      const to = photo === null ? null : scrollToKeep(rows, photo, top);
      if (photo !== null && to !== null) {
        keep(margin + to - scrollY);
        kept.current = { ...photo, scrollY: window.scrollY };
        return;
      }
    }
    // At the very top new photos appear; with nothing shown before there is nothing to keep.
    if (scrollY <= 0) return;
    const y = scrollY - margin;
    if (wasHeld && onlyAbove(was.slots, slots, y, top)) {
      keep(heldDelta(was.slots, slots, y, top));
      return;
    }
    keep(correction(anchorOf(was.rows, y, top), rows, y, up.current));
  }, [rows, slots, rowHeight, width, margin, top, place]);

  // Scrolling: which months to read (once a frame), its direction, when it stops, and the address.
  useEffect(() => {
    lastY.current = window.scrollY;
    let frame: number | null = null;
    const applyWaiting = () => {
      if (waiting.current.size === 0) return;
      const ready = new Map(waiting.current);
      waiting.current.clear();
      held.current = true;
      noteScroll();
      setApplied((was) => {
        const next = new Map(was);
        for (const [month, items] of ready) next.set(month, items);
        return next;
      });
    };
    // A month held above that the window has come into waits no longer: it is applied, keeping the anchor.
    const applyReached = () => {
      if (waiting.current.size === 0) return;
      const { slots, margin, top } = now.current;
      const y = window.scrollY - margin;
      const reached = [...waiting.current].filter(([month]) => {
        const slot = slots.find((one) => one.month === month);
        return slot === undefined || !whollyAbove(slot, y, top);
      });
      if (reached.length === 0) return;
      for (const [month] of reached) waiting.current.delete(month);
      setApplied((was) => {
        const next = new Map(was);
        for (const [month, items] of reached) next.set(month, items);
        return next;
      });
    };
    const write = (place: Place): boolean => {
      if (now.current.open !== undefined || router.state.matches.at(-1)?.routeId !== "/photos/$slug") return false;
      const there = parsePlace(router.state.location.search as Record<string, unknown>);
      if (there.month === place.month && there.asset === place.asset) return false;
      void navigate({ to: "/photos/$slug", params: { slug }, search: place, replace: true, resetScroll: false });
      return true;
    };
    const placeNow = (): Place | null => {
      if (!positioned.current || target.current !== null) return null;
      const { rows, margin, top } = now.current;
      return window.scrollY <= 0 ? {} : placeAt(rows, window.scrollY - margin, top);
    };
    let writer: { poke(): void; stop(): void } | null = null;
    const tracker = idleTracker(() => {
      applyWaiting();
      writer?.poke();
    });
    writer = addressWriter(placeNow, () => tracker.isIdle(), write);
    idle.current = tracker;
    const onScroll = () => {
      noteScroll();
      tracker.scrolled();
      if (frame === null) {
        frame = requestAnimationFrame(() => {
          frame = null;
          applyReached();
          want();
        });
      }
    };
    // A person moving the page takes over from a jump that has not landed, and from a focus still to come.
    const taken = () => {
      target.current = null;
      focusing.current = null;
      retry.current = null;
    };
    // A key the grid has answered (on a tile, it stopped the browser's own answer) is not a person taking the page over.
    const keyTaken = (event: KeyboardEvent) => {
      const grid = now.current.element;
      if (!event.defaultPrevented || grid === null || !(event.target instanceof Node) || !grid.contains(event.target)) taken();
    };
    const onTouchStart = () => {
      taken();
      tracker.touchStart();
    };
    const onTouchEnd = () => tracker.touchEnd();
    const passive = { passive: true } as const;
    window.addEventListener("scroll", onScroll, passive);
    window.addEventListener("touchstart", onTouchStart, passive);
    window.addEventListener("touchend", onTouchEnd, passive);
    window.addEventListener("touchcancel", onTouchEnd, passive);
    window.addEventListener("wheel", taken, passive);
    window.addEventListener("keydown", keyTaken);
    return () => {
      window.removeEventListener("scroll", onScroll);
      window.removeEventListener("touchstart", onTouchStart);
      window.removeEventListener("touchend", onTouchEnd);
      window.removeEventListener("touchcancel", onTouchEnd);
      window.removeEventListener("wheel", taken);
      window.removeEventListener("keydown", keyTaken);
      if (frame !== null) cancelAnimationFrame(frame);
      tracker.stop();
      writer.stop();
      idle.current = null;
    };
  }, [navigate, router, slug, want, noteScroll]);

  // The browser's own anchoring would correct a second time.
  useEffect(() => {
    const root = document.documentElement;
    const was = root.style.overflowAnchor;
    root.style.overflowAnchor = "none";
    return () => {
      root.style.overflowAnchor = was;
    };
  }, []);

  // Coming back from the viewer, which may have stepped elsewhere: the tile of the photo last shown, in view and focused.
  const last = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (open !== undefined) {
      last.current = open;
      return;
    }
    const id = last.current;
    last.current = undefined;
    if (id === undefined) return;
    focusing.current = id;
    const { rows, margin, top, applied } = now.current;
    const box = tileBox(rows, id);
    const y = window.scrollY - margin;
    if (box !== null && box.top >= y + top && box.bottom <= y + window.innerHeight) return;
    const month = monthOfAsset(client, slug, id, applied);
    if (month !== undefined) goToMonth(month, id);
  }, [open, client, slug, goToMonth]);

  // The focus goes to that tile once it is in the document and the jump has landed: looked for after every drawing
  // of the timeline and of its rows, which are drawn again on their own while the page scrolls.
  const focusWaiting = useCallback(() => {
    const id = focusing.current;
    const { element } = now.current;
    if (id === null || target.current !== null || element === null) return;
    const tile = Array.from(element.querySelectorAll<HTMLElement>("[data-asset]")).find((one) => one.dataset["asset"] === id);
    if (tile === undefined) return;
    focusing.current = null;
    tile.focus({ preventScroll: true });
  }, []);
  useEffect(focusWaiting);

  // What a range across months is doing: reading the months it needs, or why it could not.
  const [ranging, setRanging] = useState<{ error?: unknown } | null>(null);
  // The latest range asked for: an earlier one that is still reading gives up.
  const rangeAsked = useRef(0);
  /** The loaded item of an asset, if its month is laid out. */
  const itemOf = useCallback((id: string): Item | undefined => {
    for (const one of laid.values()) {
      const found = one.byId.get(id);
      if (found !== undefined) return found;
    }
    return undefined;
  }, [laid]);
  /** Selects the photos from the anchor to `id`, reading the months between that are not read yet; the anchor stays. */
  const selectTo = useCallback(
    (id: string): void => {
      const anchor = selection.anchor();
      const { applied, list } = now.current;
      const monthOf = (one: string) =>
        (itemOf(one) ?? selection.item(one))?.captured?.slice(0, 7) ?? monthOfAsset(client, slug, one, applied);
      const to = monthOf(id);
      const from = anchor === null ? undefined : monthOf(anchor);
      if (anchor === null || from === undefined || to === undefined || list === undefined) {
        selection.select([id], itemOf(id) === undefined ? [] : [itemOf(id)!]);
        return;
      }
      const between = monthsBetween(list.map((one) => one.month), from, to);
      const cached = (month: string) => applied.get(month) ?? client.getQueryData<Item[]>(monthQuery(slug, month).queryKey);
      const found = new Map<string, readonly Item[]>();
      const finish = () => {
        const range = idsAcross(found, between, anchor, id);
        const wanted = new Set(range);
        selection.select(range, between.flatMap((month) => (found.get(month) ?? []).filter((item) => wanted.has(item.id))));
      };
      for (const month of between) {
        const items = cached(month);
        if (items !== undefined) found.set(month, items);
      }
      if (found.size === between.length) {
        rangeAsked.current++;
        setRanging(null);
        finish();
        return;
      }
      const mine = ++rangeAsked.current;
      const key = selection.scope()?.key;
      setRanging({});
      void (async () => {
        try {
          for (const month of between) {
            if (!found.has(month)) found.set(month, await client.fetchQuery(monthQuery(slug, month)));
            if (rangeAsked.current !== mine) return;
          }
        } catch (error) {
          if (rangeAsked.current === mine) setRanging({ error });
          return;
        }
        setRanging(null);
        // Another view, or a selection cleared while the months were read (which drops the anchor): the range is stale.
        if (selection.scope()?.key === key && selection.anchor() === anchor) finish();
      })();
    },
    [client, slug, itemOf],
  );
  /** What a pick means here: with Shift and an anchor, the range to it; otherwise the one photo toggled. */
  const onPick = useCallback(
    (id: string, how: { shift: boolean }) => {
      if (how.shift && selection.anchor() !== null) selectTo(id);
      else {
        rangeAsked.current++;
        setRanging(null);
        selection.toggle(id, itemOf(id));
      }
    },
    [selectTo, itemOf],
  );

  /** Brings the band of a tile into view between the toolbar and the phone's tabs, and focuses the tile when it is there. */
  const goTo = useCallback(
    (id: string) => {
      const { rows, margin, top } = now.current;
      const row = rows.find((one) => one.band?.cells.some((cell) => cell.id === id));
      if (row === undefined) return;
      const inset = window.innerWidth < 600 ? TABS : 0;
      const y = window.scrollY - margin;
      if (row.start < y + top) window.scrollTo(0, Math.max(0, margin + row.start - top));
      else if (row.start + row.size > y + window.innerHeight - inset) {
        window.scrollTo(0, Math.max(0, margin + row.start + row.size - window.innerHeight + inset));
      }
      lastY.current = window.scrollY;
      focusing.current = id;
      // A tile already in the document is focused now; one the virtualiser has yet to render, after the next render.
      const tile = Array.from(now.current.element?.querySelectorAll<HTMLElement>("[data-asset]") ?? []).find((one) => one.dataset["asset"] === id);
      if (tile !== undefined) {
        focusing.current = null;
        tile.focus({ preventScroll: true });
      }
      want();
    },
    [want],
  );

  /** What a key does from the tile `from`; false for a key that is not the grid's. */
  const keyMove = useCallback(
    (from: string, key: string, again: boolean, extend = false): boolean => {
      const { rows, margin, top } = now.current;
      const list = rows.map((row) => ({ cells: row.band?.cells ?? [], height: row.size }));
      const step = page(list, from, key, window.innerHeight) ?? move(list, from, key);
      if (step === null) return false;
      // A key the grid answers takes over from what was still to come: a jump, a focus, an earlier key to try again.
      if (!again) {
        target.current = null;
        focusing.current = null;
        retry.current = null;
      }
      if ("id" in step) {
        // With Shift, the photos from the anchor to where the focus lands are selected (here, so that a key that waited
        // for a month to be laid out selects when it is tried again).
        if (extend) selectTo(step.id);
        goTo(step.id);
        return true;
      }
      // Past the loaded bands: the next one, a month not read yet, is scrolled to, and the key is tried again when
      // the rows change, for as long as that month is still not laid out (another month may arrive before it).
      const index = rows.findIndex((row) => row.band?.cells.some((cell) => cell.id === from));
      const next = rows[index + (step.edge === "up" ? -1 : 1)];
      if (next !== undefined && next.band === null) {
        // A month that cannot be read is not waited for: reading it later, by Try again, must not move the page.
        const state = client.getQueryState(monthQuery(slug, next.month).queryKey);
        retry.current = state?.status === "error" && state.fetchStatus !== "fetching" ? null : { from, key, month: next.month, extend };
        if (!again) {
          const to = step.edge === "up" ? next.start + next.size - window.innerHeight / 2 : next.start - top;
          window.scrollTo(0, Math.max(0, margin + to));
          lastY.current = window.scrollY;
          want();
        }
      }
      return true;
    },
    [client, slug, goTo, want, selectTo],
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
    const idOf = (event: Event) => (event.target as HTMLElement | null)?.closest<HTMLElement>("[data-asset]") ?? null;
    const onKey = (event: KeyboardEvent) => {
      const tile = idOf(event);
      const from = tile?.dataset["asset"];
      if (tile === null || from === undefined) return;
      // A writer's keys of the selection come first: x and Space (while selecting) toggle, Shift with a moving key
      // extends. Ctrl/Cmd+A is no key here: there is no select all on the dated timeline.
      const chosen = now.current.writer ? selectionKey(event, selection.count() > 0) : null;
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
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      // Enter as the link's own (which shift turns into a new window), Space as a button's: both open the viewer.
      // `data-open` tells a selectable tile that this click opens it even while something is selected.
      if (event.key === " " || (event.key === "Enter" && !event.shiftKey)) {
        event.preventDefault();
        tile.dataset["open"] = "";
        try {
          tile.click();
        } finally {
          delete tile.dataset["open"];
        }
      } else if (keyMove(from, event.key, false)) event.preventDefault();
    };
    const onFocus = (event: FocusEvent) => {
      const id = idOf(event)?.dataset["asset"];
      if (id !== undefined) setRoving(id);
    };
    element.addEventListener("keydown", onKey);
    element.addEventListener("focusin", onFocus);
    return () => {
      element.removeEventListener("keydown", onKey);
      element.removeEventListener("focusin", onFocus);
    };
  }, [element, keyMove, onPick]);

  const failed = new Map<string, Failed>();
  wanted.forEach((month, index) => {
    const result = results[index];
    if (result !== undefined && result.isError && result.data === undefined) failed.set(month, result);
  });

  const uploadTo = usePlace();
  // A library with nothing in it, not even a photo without a date or in the trash, shows whoever may set the server up
  // how to bring photos in. Not an external one, which shows a folder and takes nothing in.
  const library = useLibraries().data?.find((one) => one.slug === slug);
  const bare = library !== undefined && library.uploads && library.dated + library.undated + library.trashed === 0;
  const invite = useAdministrator() && bare && list?.length === 0 && ranging === null;
  return (
    <main>
      <div inert={open !== undefined}>
        <h1 className="sr-only">{t("shell.photos")}</h1>
        <Toolbar
          slug={slug}
          sized={list !== undefined && list.length > 0}
          onTop={setTop}
          heading={{
            plain: true,
            title: list?.length === 0 ? <p className="m-0">{t("shell.photos")}</p> : <RangeHeading rows={rows} margin={margin} top={top} />,
            subtitle: <LibraryLine slug={slug} of="dated" />,
          }}
        />
        {list === undefined ? (
          months.isError ? (
            <div className="flex flex-col items-start gap-4 p-4">
              <ErrorText error={months.error} />
              <Button onClick={() => void months.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <Skeleton />
          )
        ) : list.length === 0 ? null : (
          <div className={GUTTER} style={seenFrom(top)}>
            <Rows
              rows={rows}
              margin={margin}
              top={top}
              laid={laid}
              slug={slug}
              writer={writer}
              roving={roving}
              failed={failed}
              onPick={onPick}
              setElement={setElement}
              onDrawn={focusWaiting}
            />
            {slots.length >= 2 ? (
              <Scrubber
                slots={slots}
                rows={rows}
                total={slots.at(-1)!.top + slots.at(-1)!.height}
                listTop={margin}
                top={top}
                onGo={(month) => goToMonth(month)}
              />
            ) : null}
          </div>
        )}
        {invite ? (
          <div className="flex flex-col items-center gap-4 px-4 py-16 text-center">
            <span className="text-muted">
              <PhotosIcon size={44} />
            </span>
            <h2 className="m-0 text-2xl font-bold">{t("timeline.noPhotosTitle")}</h2>
            <p className="m-0 text-muted">{t("timeline.noPhotos")}</p>
          </div>
        ) : null}
        <output
          className={
            invite
              ? "sr-only"
              : list !== undefined && list.length === 0
              ? "block px-4 py-16 text-center text-muted"
              : ranging?.error !== undefined
                ? "block p-4 text-danger"
                : "block p-4 text-muted"
          }
        >
          {ranging !== null
            ? ranging.error === undefined
              ? t("timeline.selectingRange")
              : errorMessage(ranging.error)
            : invite
              ? t("timeline.noPhotosTitle")
              : list !== undefined && list.length === 0
              ? t(uploadTo === null ? "timeline.empty" : "timeline.emptyUpload")
              : ""}
        </output>
        {invite ? (
          <UploadHere
            main={
              <Link to="/welcome" search={{ step: "photos", library: slug }} className={goLink}>
                {t("timeline.bringIn")}
              </Link>
            }
          />
        ) : list?.length === 0 ? (
          <UploadHere />
        ) : null}
      </div>
      <Outlet />
    </main>
  );
}
