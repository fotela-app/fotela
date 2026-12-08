import { Link } from "@tanstack/react-router";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type MouseEvent, type PointerEvent } from "react";
import type { Item } from "../../api/shapes";
import { formatDuration, formatMoment, t } from "../../i18n";
import { selection, useIsSelected } from "../../organise/selection";
import { CheckIcon, LivePhotoIcon } from "../../ui";
import { typeLabel } from "./groups";
import { layoutDays, optionsFor } from "./layout";

declare module "@tanstack/history" {
  interface HistoryState {
    /** Set when the address was reached from a tile, for the viewer to know. */
    fromTimeline?: boolean;
  }
}

const badge = "absolute rounded bg-badge px-1.5 text-xs text-on-badge";
// The margins keep a tile that is scrolled to clear of the bars that stay (and of a phone's tabs).
// The focus is a ring inside the picture, on top of it.
const ring = "focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent";
const tile = `relative block aspect-square scroll-mt-28 scroll-mb-20 overflow-hidden bg-tile ${ring}`;
const placed = `absolute block scroll-mt-28 scroll-mb-20 overflow-hidden bg-tile ${ring}`;
// A selectable tile: the wrapper is placed and holds the link, which fills it, and the check beside it.
const filling = `absolute inset-0 block scroll-mt-28 scroll-mb-20 select-none [-webkit-touch-callout:none] ${ring}`;

/** A touch held this long picks the tile; moving further than this many px first is scrolling. */
const HOLD_MS = 500;
const HOLD_MOVE = 10;

/** Is anything selected? A boolean, so that a toggle re-renders only the tile it changes, not every tile. */
const anySelected = () => selection.count() > 0;

/** An address of the router given at run time: a collection's grid, or its viewer. */
export type Address = { to: string; params: Record<string, string>; search?: Record<string, string> };

/** Where a tile is inside its band, in px. */
export type Box = { x: number; y: number; width: number; height: number };

/**
 * One picture or clip of the timeline: a link that opens it in the viewer. With `box` it is placed
 * there; the picture covers the box and never changes its size. `tabIndex` is 0 for the one tile of the grid
 * that Tab stops at (the others are reached with the arrow keys), -1 for the rest.
 *
 * With `selectable` the link and a check are siblings in a wrapper placed with the box: while anything is
 * selected, a click (without Ctrl/Cmd) picks the tile instead of opening it, and so does a long press on touch.
 * A key the grid answers by opening the tile marks the link with `data-open` before clicking it.
 */
export function Tile({
  item,
  slug,
  undated,
  box,
  tabIndex,
  selectable = false,
  onPick,
  link,
  check = "top",
  day,
}: {
  item: Item;
  slug: string;
  undated: boolean;
  box?: Box;
  tabIndex?: 0 | -1;
  /** The scope is a writer's: the tile has a check and can be picked. */
  selectable?: boolean;
  /** What a pick means is the grid's to say. */
  onPick?: (id: string, how: { shift: boolean }) => void;
  /** Where the tile opens the viewer, instead of the timeline's or the no-date address (a collection's). */
  link?: Address;
  /** Where its check goes: below the strip of a day heading drawn over its corner, or none when the day's check is the same. */
  check?: "top" | "below" | "none";
  /** The key of its day, whose heading is shown while the pointer is over the tile (`dayHover`). */
  day?: string;
}) {
  // The version of the picture that failed: another version is another try.
  const [failed, setFailed] = useState<string | null>(null);
  const selected = useIsSelected(item.id);
  const selecting = useSyncExternalStore(selection.subscribe, anySelected);
  const opener = useRef<HTMLAnchorElement>(null);
  // A touch held down: its timer and where it started.
  const hold = useRef<{ timer: ReturnType<typeof setTimeout>; x: number; y: number } | null>(null);
  // A long press picked the tile: the click that ends the touch must not open it.
  const swallow = useRef(false);
  useEffect(
    () => () => {
      if (hold.current !== null) clearTimeout(hold.current.timer);
    },
    [],
  );
  const label = typeLabel(item);
  const type = label ?? t("timeline.video");
  const moment = item.captured === undefined ? null : formatMoment(item.captured);
  const when = moment ?? item.name ?? "";
  const own = when ? t("timeline.tile", { type, when }) : type;
  const name = item.favorite ? `${own}${t("timeline.favouriteSuffix")}` : own;
  const shrink = selectable ? ` transition-transform motion-reduce:transition-none${selected ? " scale-[0.88]" : ""}` : "";
  const inside = (
    <>
      {item.thumb && failed !== item.version ? (
        <img
          loading="lazy"
          decoding="async"
          alt=""
          src={`/t/${item.id}/256?v=${item.version}`}
          onError={() => setFailed(item.version)}
          className={`absolute inset-0 size-full object-cover${shrink}`}
        />
      ) : (
        <span className="absolute inset-0 flex min-w-0 flex-col items-center justify-center gap-1 p-1 text-center text-xs text-muted">
          <b translate={label === null ? undefined : "no"} className="max-w-full break-words">
            {type}
          </b>
          <span className="max-w-full break-words">{t("timeline.noPreview")}</span>
        </span>
      )}
      {item.duration_ms ? (
        <span className={`${badge} right-1 bottom-1`}>
          <span data-format>{formatDuration(item.duration_ms)}</span>
        </span>
      ) : null}
      {item.live_video ? (
        <LivePhotoIcon
          size={20}
          label={t("timeline.live")}
          className="pointer-events-none absolute top-1 right-1 text-on-badge drop-shadow-[0_1px_1px_rgb(0_0_0/0.7)]"
        />
      ) : null}
      {item.favorite ? (
        <svg
          role="img"
          aria-label={t("timeline.favourite")}
          viewBox="0 0 18 18"
          width={18}
          height={18}
          fill="white"
          className="pointer-events-none absolute bottom-1 left-1"
        >
          <path d="M9 15.5S2.5 11.6 2.5 7.2A3.4 3.4 0 0 1 9 5.6a3.4 3.4 0 0 1 6.5 1.6c0 4.4-6.5 8.3-6.5 8.3z" />
        </svg>
      ) : null}
    </>
  );
  const className = selectable ? filling : box === undefined ? tile : placed;
  const style = box === undefined ? undefined : { left: box.x, top: box.y, width: box.width, height: box.height };

  const onClick = (event: MouseEvent<HTMLAnchorElement>) => {
    if (!selectable) return;
    // Enter, and Space with nothing selected, open the viewer whatever is selected.
    if (event.currentTarget.dataset["open"] !== undefined) {
      delete event.currentTarget.dataset["open"];
      return;
    }
    if (swallow.current) {
      swallow.current = false;
      event.preventDefault();
      return;
    }
    // Ctrl/Cmd-click still opens a new tab.
    if (selecting && !event.ctrlKey && !event.metaKey) {
      event.preventDefault();
      onPick?.(item.id, { shift: event.shiftKey });
    }
  };
  const stopHold = () => {
    if (hold.current !== null) clearTimeout(hold.current.timer);
    hold.current = null;
  };
  const onPointerDown = (event: PointerEvent<HTMLAnchorElement>) => {
    // A press that follows a long press with no click after it is a new press.
    swallow.current = false;
    if (!selectable || event.pointerType !== "touch") return;
    stopHold();
    const timer = setTimeout(() => {
      hold.current = null;
      swallow.current = true;
      onPick?.(item.id, { shift: false });
    }, HOLD_MS);
    hold.current = { timer, x: event.clientX, y: event.clientY };
  };
  const onPointerMove = (event: PointerEvent<HTMLAnchorElement>) => {
    const from = hold.current;
    if (from !== null && Math.hypot(event.clientX - from.x, event.clientY - from.y) > HOLD_MOVE) stopHold();
  };
  // Android opens the link's menu on a long press: not while a touch is held or has just picked.
  const onContextMenu = (event: MouseEvent<HTMLAnchorElement>) => {
    if (selectable && (hold.current !== null || swallow.current)) event.preventDefault();
  };
  const common = {
    ref: opener,
    resetScroll: false,
    state: { fromTimeline: true },
    "data-asset": item.id,
    "data-day": selectable ? undefined : day,
    tabIndex,
    "aria-label": name,
    className,
    style: selectable ? undefined : style,
    onClick,
    onPointerDown,
    onPointerMove,
    onPointerUp: stopHold,
    onPointerCancel: stopHold,
    onContextMenu,
  } as const;
  const linked = link ? (
    <Link to={link.to} params={link.params} {...(link.search ? { search: link.search } : {})} {...common}>
      {inside}
    </Link>
  ) : undated ? (
    <Link to="/no-date/$slug/$assetId" params={{ slug, assetId: item.id }} {...common}>
      {inside}
    </Link>
  ) : (
    <Link to="/photos/$slug/$assetId" params={{ slug, assetId: item.id }} search={true} {...common}>
      {inside}
    </Link>
  );
  if (!selectable) return linked;
  const wrapper = `group ${box === undefined ? "relative aspect-square" : "absolute"} overflow-hidden ${selected ? "bg-tint" : "bg-tile"}`;
  return (
    <div className={wrapper} style={style} data-day={day}>
      {linked}
      {check === "none" ? null : <button
        type="button"
        tabIndex={-1}
        aria-pressed={selected}
        aria-label={t("timeline.select", { name: own })}
        onClick={(event) => {
          // The keys of the grid answer the tile focused, which a click on the check would otherwise leave.
          opener.current?.focus({ preventScroll: true });
          onPick?.(item.id, { shift: event.shiftKey });
        }}
        className={`absolute ${check === "below" ? "top-11" : "top-0"} left-0 flex size-11 items-center justify-center ${selecting ? "" : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"}`}
      >
        <span
          className={`flex size-6 items-center justify-center rounded-full border-2 border-on-badge ${selected ? "bg-accent text-on-accent" : "bg-badge/40"}`}
        >
          {selected ? <CheckIcon size={14} /> : null}
        </span>
      </button>}
    </div>
  );
}

// Made-up pictures of mixed shapes for the loading state.
const ASPECTS = [1.5, 0.75, 1, 1.33, 1.5, 1, 0.75, 1.33];
const SKELETON_PIECES = Array.from({ length: 48 }, (_, index) => ({ id: `s${index}`, aspect: ASPECTS[index % ASPECTS.length]! }));
const SKELETON_BANDS = 4;

/** Grey tiles in the shape of the rows to come, announced as busy; `Loading` is for screen readers. `scrubber` leaves the column's room. */
export function Skeleton({ scrubber = false }: { scrubber?: boolean }) {
  const [element, setElement] = useState<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (element === null) return;
    const observer = new ResizeObserver((entries) => setWidth(Math.floor(entries.at(-1)?.contentRect.width ?? 0)));
    observer.observe(element);
    return () => observer.disconnect();
  }, [element]);
  const bands =
    width > 0 ? layoutDays([{ key: "skeleton", label: null, pieces: SKELETON_PIECES }], optionsFor(width)).bands.slice(0, SKELETON_BANDS) : [];
  const height = bands.reduce((sum, band) => sum + band.height, 0);
  return (
    <div aria-busy="true" className={scrubber ? "px-1 rail:pr-14" : "px-1"}>
      <span className="sr-only">{t("common.loading")}</span>
      <div ref={setElement} className="relative" style={{ height }}>
        {bands.flatMap((band) =>
          band.cells.map((cell) => (
            <div
              key={cell.id}
              className="absolute bg-tile animate-pulse motion-reduce:animate-none"
              style={{ left: cell.x, top: band.top + cell.y, width: cell.width, height: cell.height }}
            />
          )),
        )}
      </div>
    </div>
  );
}
