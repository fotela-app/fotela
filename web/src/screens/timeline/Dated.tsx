import { useQueries, useQueryClient, type InfiniteData, type QueryClient } from "@tanstack/react-query";
import { Outlet, useNavigate, useRouter, useRouterState } from "@tanstack/react-router";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { monthQuery, useMonths } from "../../api/queries";
import type { Item, TimelinePage } from "../../api/shapes";
import { t } from "../../i18n";
import { selection, useScope } from "../../organise/selection";
import { ErrorText, errorMessage } from "../../shell/ErrorText";
import { Button, CheckIcon } from "../../ui";
import { groupByDay } from "./groups";
import { move, page, selectionKey } from "./keys";
import { estimateHeight, layoutDays, optionsFor, type Band, type Layout } from "./layout";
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
  pinnedAt,
  placeAt,
  rowsOf,
  slotsOf,
  tileBox,
  wantedMonths,
  whollyAbove,
  type Idle,
  type Place,
  type Row,
  type Slot,
} from "./place";
import { idsAcross, monthsBetween } from "./monthRange";
import { Scrubber } from "./Scrubber";
import { checkPlace, DayHeading, dayHover, dayKeyOf, HEADING_STRIP, HEADING_STRIP_LOOK, keepHeadings, measureLabel } from "./heading";
import { Skeleton, Tile } from "./Tile";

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

/** A month laid out, kept for as long as its items, the width and its heading's year are the same. */
type Laid = {
  items: Item[];
  width: number;
  withYear: boolean;
  writer: boolean;
  layout: Layout;
  byId: ReadonlyMap<string, Item>;
  /** The ids of each day, by the key of its heading. */
  days: ReadonlyMap<string, readonly string[]>;
};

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

/** Whether every month whose height changed was wholly above the bar: then the held formula is exact. */
function onlyAbove(before: readonly Slot[], after: readonly Slot[], scrollY: number): boolean {
  if (before.length !== after.length) return false;
  return before.every((slot, index) => {
    const now = after[index]!;
    return now.month === slot.month && (now.height === slot.height || whollyAbove(slot, scrollY));
  });
}

/** The check of a day, in its heading: pressed when every photo of the day is selected; pressing selects them all, or clears them. */
function DayCheck({ ids, items, label }: { ids: readonly string[]; items: ReadonlyMap<string, Item>; label: string }) {
  const all = useSyncExternalStore(selection.subscribe, () => ids.length > 0 && ids.every((id) => selection.has(id)));
  return (
    <button
      type="button"
      tabIndex={-1}
      aria-pressed={all}
      aria-label={t(all ? "timeline.unselectDay" : "timeline.selectDay", { day: label })}
      onClick={() => {
        // The keys of the grid answer the tile focused, which a click here would otherwise leave: the day's first that
        // is in the document (the heading kept at the top may be far below the day's first band).
        const day = new Set(ids);
        const first = Array.from(document.querySelectorAll<HTMLElement>("[data-asset]")).find((one) => day.has(one.dataset["asset"] ?? ""));
        first?.focus({ preventScroll: true });
        if (all) selection.unselect(ids);
        else selection.select(ids, ids.flatMap((id) => items.get(id) ?? []));
      }}
      // The heading lets pointers through to the photos; its check takes them.
      className="pointer-events-auto flex size-11 shrink-0 items-center justify-center"
    >
      <span
        className={`flex size-6 items-center justify-center rounded-full border-2 border-on-badge ${all ? "bg-accent text-on-accent" : "bg-badge/40"}`}
      >
        {all ? <CheckIcon size={14} /> : null}
      </span>
    </button>
  );
}

/** One band: its day headings and its tiles, placed from the layout. It changes only when its month is laid out again. */
const BandView = memo(function BandView({
  band,
  items,
  days,
  slug,
  tabStop,
  selectable,
  onPick,
}: {
  band: Band;
  items: ReadonlyMap<string, Item>;
  /** The ids of each day of the month, by the key of its heading. */
  days: ReadonlyMap<string, readonly string[]>;
  slug: string;
  /** The tile of this band that Tab stops at, if it is in this band. */
  tabStop: string | undefined;
  /** The scope is a writer's: each tile and each day has a check. */
  selectable: boolean;
  /** Stable across renders, so that the band stays memoised. */
  onPick: (id: string, how: { shift: boolean }) => void;
}) {
  return (
    <>
      {band.headings.map((heading) => (
        <DayHeading
          key={heading.key}
          heading={heading}
          check={selectable ? <DayCheck ids={days.get(heading.key) ?? []} items={items} label={heading.label} /> : undefined}
        >
          <time dateTime={heading.key.slice(0, 10)}>{heading.label}</time>
        </DayHeading>
      ))}
      {band.cells.map((cell) => {
        const item = items.get(cell.id);
        return item === undefined ? null : (
          <Tile
            key={cell.id}
            item={item}
            slug={slug}
            undated={false}
            box={cell}
            tabIndex={cell.id === tabStop ? 0 : -1}
            selectable={selectable}
            check={selectable ? checkPlace(band, cell, days) : "top"}
            day={dayKeyOf(band, cell)}
            onPick={onPick}
          />
        );
      })}
    </>
  );
});

/**
 * The heading of the day at the top of the window, kept there under the top bar while its photos pass, and pushed up
 * by the next day's heading as that one comes (`pinnedAt`). It is drawn as the day's own heading is, with its check
 * for a writer, so that when the day's heading reaches the bar it carries on in the same place; on a screen that can
 * hover it stays shown when the others do not. Where it is comes from the layout, read once a frame while the page
 * scrolls: only a new day draws it again; the push moves it without React. Screen readers have the day's own heading.
 */
const Pinned = memo(function Pinned({
  rows,
  margin,
  laid,
  writer,
}: {
  rows: readonly Row[];
  margin: number;
  laid: ReadonlyMap<string, Laid>;
  writer: boolean;
}) {
  // The key of the band whose headings are kept.
  const [key, setKey] = useState<string | null>(null);
  const strip = useRef<HTMLDivElement | null>(null);
  const latest = useRef({ rows, margin });
  const read = useCallback(() => {
    const { rows, margin } = latest.current;
    const line = window.scrollY - margin + BAR;
    const pinned = window.scrollY <= 0 ? null : pinnedAt(rows, line);
    const now = pinned === null ? null : rows[pinned.index]!.key;
    setKey(now);
    // Only the headings drawn now are pushed: a new day's push is written once it is drawn, not onto the day before.
    if (pinned !== null && strip.current !== null && strip.current.dataset["pinned"] === now) {
      const push = `translateY(${Math.min(0, pinned.next - line - HEADING_STRIP)}px)`;
      if (strip.current.style.transform !== push) strip.current.style.transform = push;
    }
  }, []);
  useLayoutEffect(() => {
    latest.current = { rows, margin };
    read();
  }, [rows, margin, read]);

  const row = key === null ? undefined : rows.find((one) => one.key === key);
  const month = row === undefined ? undefined : laid.get(row.month);
  const headings = month === undefined ? [] : (row?.band?.headings ?? []);
  // The days kept here, whose own headings are not drawn meanwhile.
  const days = headings.map((heading) => heading.key).join(" ");
  // Once a new day is drawn: its push, in the same frame, and its own heading gone.
  useLayoutEffect(read, [key, read]);
  useLayoutEffect(() => keepHeadings(days === "" ? [] : days.split(" ")), [days]);
  useLayoutEffect(() => () => keepHeadings([]), []);
  useEffect(() => {
    let frame: number | null = null;
    const onScroll = () => {
      frame ??= requestAnimationFrame(() => {
        frame = null;
        read();
      });
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll);
      if (frame !== null) cancelAnimationFrame(frame);
    };
  }, [read]);

  return (
    <div aria-hidden="true" className="pointer-events-none sticky top-16 z-10 h-0">
      {month === undefined || headings.length === 0 ? null : (
        <div ref={strip} data-pinned={key} className="relative">
          {headings.map((heading) => (
            <div key={heading.key} className={HEADING_STRIP_LOOK} style={{ left: heading.x, top: 0, width: heading.width, height: HEADING_STRIP }}>
              {writer ? <DayCheck ids={month.days.get(heading.key) ?? []} items={month.byId} label={heading.label} /> : <span className="w-2 shrink-0" />}
              {heading.label}
            </div>
          ))}
        </div>
      )}
    </div>
  );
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
  // document stays: moving it at each band would draw two bands again every time one passes the bar.
  const virtuals = virtualizer.getVirtualItems();
  const rendered = new Set(virtuals.flatMap((virtual) => rows[virtual.index]?.band?.cells.map((cell) => cell.id) ?? []));
  const line = (virtualizer.scrollOffset ?? 0) + BAR;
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

  return (
    <div ref={setElement} className="relative" style={{ height: virtualizer.getTotalSize() }} {...dayHover}>
      <Pinned rows={rows} margin={margin} laid={laid} writer={writer} />
      {virtuals.map((virtual) => {
        const row = rows[virtual.index];
        if (row === undefined) return null;
        const style = { height: virtual.size, transform: `translateY(${virtual.start - margin}px)` };
        if (row.band !== null) {
          return (
            <div key={virtual.key} className="absolute inset-x-0 top-0" style={style}>
              <BandView
                band={row.band}
                items={laid.get(row.month)?.byId ?? new Map()}
                days={laid.get(row.month)?.days ?? new Map()}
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
 * The dated timeline: every month of the library in one scroll, newest first, in justified rows under a heading per
 * day. Months are read when they come near the window; one not read yet holds its estimated height. Nothing on
 * screen moves when a month arrives: a month wholly above the window waits for scrolling to stop, and then its
 * height and the scroll position change in the same frame. The place is kept in the address.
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
  const { slots, rows } = useMemo(() => {
    const options = optionsFor(width);
    const entries: { month: string; height: number; applied: boolean }[] = [];
    if (width > 0 && list !== undefined) {
      list.forEach(({ month, count }, index) => {
        const items = applied.get(month);
        if (items === undefined) {
          entries.push({ month, height: estimateHeight(count, options), applied: false });
          return;
        }
        const withYear = index === 0 || list[index - 1]!.month.slice(0, 4) !== month.slice(0, 4);
        let one = laid.get(month);
        if (one === undefined || one.items !== items || one.width !== width || one.withYear !== withYear || one.writer !== writer) {
          // A writer's heading has its check before the text.
          const days = groupByDay(items, withYear).map((day) => ({
            ...day,
            labelWidth: day.label === null ? 0 : measureLabel(day.label, writer),
          }));
          const layout = layoutDays(days, options);
          one = {
            items,
            width,
            withYear,
            writer,
            layout,
            byId: new Map(items.map((item) => [item.id, item])),
            days: new Map(days.map((day) => [day.key, day.pieces.map((piece) => piece.id)])),
          };
          laid.set(month, one);
        }
        entries.push({ month, height: one.layout.height, applied: true });
      });
    }
    const slots = slotsOf(entries);
    return { slots, rows: rowsOf(slots, (month) => laid.get(month)?.layout.bands) };
  }, [width, list, applied, writer, laid]);

  // What handlers outside React's renders read: the latest of these.
  const now = useRef({ slots, rows, margin, list, applied, open, element, writer });
  useLayoutEffect(() => {
    now.current = { slots, rows, margin, list, applied, open, element, writer };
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

  const [wanted, setWanted] = useState<readonly string[]>([]);
  const want = useCallback(() => {
    if (!positioned.current) return;
    const { slots, margin } = now.current;
    const near = wantedMonths(slots, window.scrollY - margin, window.innerHeight);
    const goal = target.current?.month;
    const next = goal !== undefined && !near.includes(goal) ? [...near, goal] : near;
    setWanted((was) => (was.join() === next.join() ? was : next));
  }, []);

  /** Puts the jump's month just below the bar: where it is estimated, then exactly once it is laid out. */
  const place = useCallback(() => {
    const goal = target.current;
    if (goal === null) return;
    const { slots, rows, margin } = now.current;
    const slot = slots.find((one) => one.month === goal.month);
    if (slot === undefined) return;
    if (slot.applied) {
      target.current = null;
      window.scrollTo(0, Math.max(0, margin + (bandTop(rows, goal.month, goal.asset) ?? slot.top) - BAR));
    } else {
      window.scrollTo(0, Math.max(0, margin + slot.top - BAR));
    }
    lastY.current = window.scrollY;
    want();
  }, [want]);

  /** Shows `month` with the band holding `asset` (or its first band) just below the top bar, at once. */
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
        !still && target.current?.month !== month && slot !== undefined && scrollY() > 0 && whollyAbove(slot, scrollY() - margin);
      if (hold) {
        waiting.current.set(month, data);
        return;
      }
      waiting.current.delete(month);
      (next ??= new Map(applied)).set(month, data);
    });
    // In this frame, before it is painted: a month that arrived takes its real height in the same frame as the
    // scroll that keeps what is on screen still.
    // oxlint-disable-next-line react/set-state-in-effect
    if (next !== null) setApplied(next);
  }, [wanted, results, applied, slots, margin]);

  // Every change of the rows keeps the row at the top of the window where it was, before it is painted.
  const before = useRef<{ rows: Row[]; slots: Slot[] }>({ rows: [], slots: [] });
  useLayoutEffect(() => {
    const was = before.current;
    before.current = { rows, slots };
    const wasHeld = held.current;
    held.current = false;
    if (was.rows === rows) return;
    if (target.current !== null) {
      place();
      return;
    }
    const scrollY = window.scrollY;
    // At the very top new photos appear; with nothing shown before there is nothing to keep.
    if (was.rows.length === 0 || scrollY <= 0) return;
    const y = scrollY - margin;
    if (wasHeld && onlyAbove(was.slots, slots, y)) {
      const delta = heldDelta(was.slots, slots, y);
      if (delta !== 0) {
        window.scrollTo(0, scrollY + delta);
        lastY.current = window.scrollY;
      }
      return;
    }
    const delta = correction(anchorOf(was.rows, y, BAR), rows, y, up.current);
    if (delta !== 0) {
      window.scrollBy(0, delta);
      lastY.current = window.scrollY;
    }
  }, [rows, slots, margin, place]);

  // Scrolling: which months to read (once a frame), its direction, when it stops, and the address.
  useEffect(() => {
    lastY.current = window.scrollY;
    let frame: number | null = null;
    const applyWaiting = () => {
      if (waiting.current.size === 0) return;
      const ready = new Map(waiting.current);
      waiting.current.clear();
      held.current = true;
      setApplied((was) => {
        const next = new Map(was);
        for (const [month, items] of ready) next.set(month, items);
        return next;
      });
    };
    // A month held above that the window has come into waits no longer: it is applied, keeping the anchor.
    const applyReached = () => {
      if (waiting.current.size === 0) return;
      const { slots, margin } = now.current;
      const y = window.scrollY - margin;
      const reached = [...waiting.current].filter(([month]) => {
        const slot = slots.find((one) => one.month === month);
        return slot === undefined || !whollyAbove(slot, y);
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
      const { rows, margin } = now.current;
      return window.scrollY <= 0 ? {} : placeAt(rows, window.scrollY - margin, BAR);
    };
    let writer: { poke(): void; stop(): void } | null = null;
    const tracker = idleTracker(() => {
      applyWaiting();
      writer?.poke();
    });
    writer = addressWriter(placeNow, () => tracker.isIdle(), write);
    idle.current = tracker;
    const onScroll = () => {
      const y = window.scrollY;
      if (y !== lastY.current) up.current = y < lastY.current;
      lastY.current = y;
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
  }, [navigate, router, slug, want]);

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
    const { rows, margin, applied } = now.current;
    const box = tileBox(rows, id);
    const y = window.scrollY - margin;
    if (box !== null && box.top >= y + BAR && box.bottom <= y + window.innerHeight) return;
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

  /** Brings the band of a tile into view between the top bar and the phone's tabs, and focuses the tile when it is there. */
  const goTo = useCallback(
    (id: string) => {
      const { rows, margin } = now.current;
      const row = rows.find((one) => one.band?.cells.some((cell) => cell.id === id));
      if (row === undefined) return;
      const inset = window.innerWidth < 600 ? TABS : 0;
      const y = window.scrollY - margin;
      if (row.start < y + BAR) window.scrollTo(0, Math.max(0, margin + row.start - BAR));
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
      const { rows, margin } = now.current;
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
          const to = step.edge === "up" ? next.start + next.size - window.innerHeight / 2 : next.start - BAR;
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

  return (
    <main>
      <h1 className="sr-only">{t("shell.photos")}</h1>
      <div inert={open !== undefined}>
        {list === undefined ? (
          months.isError ? (
            <div className="flex flex-col items-start gap-4 p-4">
              <ErrorText error={months.error} />
              <Button onClick={() => void months.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <Skeleton scrubber />
          )
        ) : list.length === 0 ? null : (
          <div className="px-1 rail:pr-14">
            <Rows
              rows={rows}
              margin={margin}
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
                onGo={(month) => goToMonth(month)}
              />
            ) : null}
          </div>
        )}
        <output
          className={
            list !== undefined && list.length === 0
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
            : list !== undefined && list.length === 0
              ? t("timeline.empty")
              : ""}
        </output>
      </div>
      <Outlet />
    </main>
  );
}
