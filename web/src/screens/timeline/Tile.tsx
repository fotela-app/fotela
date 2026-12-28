import { Link } from "@tanstack/react-router";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type MouseEvent, type PointerEvent } from "react";
import type { Item } from "../../api/shapes";
import { formatDuration, formatMoment, t } from "../../i18n";
import { selection, useIsSelected } from "../../organise/selection";
import { CheckIcon, HeartIcon, LivePhotoIcon } from "../../ui";
import { typeLabel } from "./groups";
import { GUTTER, layoutDays, optionsFor } from "./layout";
import { growFrom } from "../viewer/grow";
import { TileTools, TOOL, toolsDrawn, toolsFor } from "./TileTools";

declare module "@tanstack/history" {
  interface HistoryState {
    /** Set when the address was reached from a tile, for the viewer to know. */
    fromTimeline?: boolean;
  }
}

// The margins keep a tile that the browser scrolls to (the focus moving to it) clear of the bars that stay: of the
// toolbar, from where the grid says the photos start being seen (`seenFrom`), and of a phone's tabs.
// The focus is a ring inside the picture, on top of it.
const ring = "focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent";
// A reader's tile is its link alone, which is the group its picture brightens in under the pointer.
const tile = `group relative block aspect-square scroll-mt-(--seen) scroll-mb-20 overflow-hidden rounded-[2px] bg-tile ${ring}`;
const placed = `group absolute block scroll-mt-(--seen) scroll-mb-20 overflow-hidden rounded-[2px] bg-tile ${ring}`;
// A selectable tile: the wrapper is placed and holds the link, which fills it, and the check beside it.
const filling = `absolute inset-0 block scroll-mt-(--seen) scroll-mb-20 rounded-[2px] select-none [-webkit-touch-callout:none] ${ring}`;

/** Where the tools of a writer's tile are, from its top: in the corner, or below the 44 px strip of a day's heading. */
const TOOLS_TOP = 6;
const TOOLS_BELOW = 52;

/**
 * For the element holding a grid's tiles: where the photos start being seen, from the top of the window (the bottom of
 * the toolbar, measured), which a tile's scroll margin keeps to.
 */
export const seenFrom = (top: number): CSSProperties => ({ "--seen": `${top}px` }) as CSSProperties;

/**
 * For a tile's check: the clicks it acts on are those whose press began on it, and those no pointer made (a screen
 * reader). On touch the check takes taps only once anything is selected, which a long press on the photo under it does
 * while the finger is still down: the click that may end that touch is not the check's.
 */
function useOwnPress() {
  const pressed = useRef(false);
  return {
    onPointerDown: () => {
      pressed.current = true;
    },
    onPointerCancel: () => {
      pressed.current = false;
    },
    owns: (event: MouseEvent) => {
      const own = event.detail === 0 || pressed.current;
      pressed.current = false;
      return own;
    },
  };
}

/** A touch held this long picks the tile; moving further than this many px first is scrolling. */
const HOLD_MS = 500;
const HOLD_MOVE = 10;
/** A mouse held still over a tile this long brings its tools: the tile where a scroll came to rest under it. */
const REST_MS = 200;

/** Is anything selected? A boolean, so that a toggle re-renders only the tile it changes, not every tile. */
const anySelected = () => selection.count() > 0;

/** An address of the router given at run time: a collection's grid, or its viewer. */
export type Address = { to: string; params: Record<string, string>; search?: Record<string, string> };

/** Where a tile is inside its band, in px. */
export type Box = { x: number; y: number; width: number; height: number };

/** A mouse's first click on a tile, for the second click of a double-click to take back: a range has no way back. */
type FirstClick = { had: boolean; anchor: string | null } | "range";

/**
 * One picture or clip of the timeline: a link that opens it in the viewer. With `box` it is placed
 * there; the picture covers the box and never changes its size. `tabIndex` is 0 for the one tile of the grid
 * that Tab stops at (the others are reached with the arrow keys), -1 for the rest.
 *
 * With `selectable` the link and a check are siblings in a wrapper placed with the box, and a click means what
 * the pointer was: with a mouse a click picks the tile (Shift: the range from the anchor) and a double-click opens
 * it, the selection as it was before; on touch a tap opens it, a long press picks it, and while anything is selected
 * a tap picks. A click that no pointer made (Enter, which the grid answers by clicking the link; a screen reader)
 * opens it, and Ctrl/Cmd-click is the browser's. Without `selectable` (a reader) a click opens it.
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
  /** Where its check goes: below the strip of a day heading whose text is drawn over its corner. */
  check?: "top" | "below";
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
  // The kind of pointer pressed on the tile ("mouse", "touch", "pen") for the click to come, which says what it means.
  const pointer = useRef<string | null>(null);
  const first = useRef<FirstClick | null>(null);
  const press = useOwnPress();
  // A writer's tools (the heart and the menu) are in the document only while they can be used, so that the tiles that
  // scroll past are no heavier: the mouse over the tile, the focus in it, or the tools holding on (`TileTools`).
  const [over, setOver] = useState(false);
  const [focused, setFocused] = useState(false);
  const [held, setHeld] = useState(false);
  const rest = useRef<ReturnType<typeof setTimeout> | null>(null);
  const stopRest = () => {
    if (rest.current !== null) clearTimeout(rest.current);
    rest.current = null;
  };
  useEffect(
    () => () => {
      if (hold.current !== null) clearTimeout(hold.current.timer);
      if (rest.current !== null) clearTimeout(rest.current);
    },
    [],
  );
  const label = typeLabel(item);
  const type = label ?? t("timeline.video");
  const moment = item.captured === undefined ? null : formatMoment(item.captured);
  const when = moment ?? item.name ?? "";
  const own = when ? t("timeline.tile", { type, when }) : type;
  const name = item.favorite ? `${own}${t("timeline.favouriteSuffix")}` : own;
  const toolsTop = check === "top" ? TOOLS_TOP : TOOLS_BELOW;
  const fits = box === undefined ? "both" : box.height < toolsTop + TOOL + TOOLS_TOP ? null : toolsFor(box.width);
  const tools = selectable && (over || focused || held);
  // A favourite's still heart stands where the tools' heart is, and is not drawn while that one is. Beside the `···`
  // alone it has no room: hidden while the `···` shows. On touch the check takes its corner while anything is selected.
  const stillHidden = [
    // Held (the menu open), the `···` shows with no hover.
    !(tools && fits === "menu")
      ? ""
      : held
        ? "rail:[@media(hover:hover)]:hidden"
        : "rail:[@media(hover:hover)]:group-hover:hidden rail:[@media(hover:hover)]:group-has-[:focus-visible]:hidden",
    selectable && selecting ? "[@media(hover:none)]:hidden" : "",
  ].join(" ");
  const pictured = item.thumb && failed !== item.version;
  const inside = (
    <>
      {pictured ? (
        <img
          loading="lazy"
          decoding="async"
          alt=""
          src={`/t/${item.id}/256?v=${item.version}`}
          onError={() => setFailed(item.version)}
          className="absolute inset-0 size-full object-cover transition-[filter] duration-200 group-hover:brightness-[1.06]"
        />
      ) : (
        <span className="absolute inset-0 flex min-w-0 flex-col items-center justify-center gap-1 p-1 text-center text-xs text-muted">
          <b translate={label === null ? undefined : "no"} className="max-w-full break-words">
            {type}
          </b>
          <span className="max-w-full break-words">{t("timeline.noPreview")}</span>
        </span>
      )}
      {item.duration_ms || item.live_video ? (
        // White over a picture; a length on a strip that darkens its foot, so that it is read on snow too. On the bare tile,
        // which is light in the light theme, as the words on it.
        <span
          className={`pointer-events-none absolute inset-x-0 bottom-0 flex items-center justify-end gap-1 px-[7px] pt-4 pb-[5px] text-[11px] font-semibold ${
            pictured ? "text-on-badge [text-shadow:0_0_4px_rgb(0_0_0/0.6)]" : "text-muted"
          } ${pictured && item.duration_ms ? "bg-[linear-gradient(transparent,rgb(0_0_0/0.5))]" : ""}`}
        >
          {item.live_video ? (
            <span className={`flex ${pictured ? "[filter:drop-shadow(0_0_3px_rgb(0_0_0/0.65))]" : ""}`}>
              <LivePhotoIcon size={14} label={t("timeline.live")} />
            </span>
          ) : null}
          {item.duration_ms ? <span data-format>{formatDuration(item.duration_ms)}</span> : null}
        </span>
      ) : null}
      {item.favorite && !(tools && fits === "both" && toolsDrawn()) ? (
        // The tools' box and icon: a 14 px heart in the middle of 26. Over a day's strip, which would dim it.
        <svg
          role="img"
          aria-label={t("timeline.favourite")}
          viewBox="-6 -6 26 26"
          width={26}
          height={26}
          className={`pointer-events-none absolute left-1.5 z-11 text-on-badge [filter:drop-shadow(0_0_3px_rgb(0_0_0/0.65))] ${stillHidden}`}
          style={{ top: toolsTop }}
        >
          <HeartIcon size={14} filled />
        </svg>
      ) : null}
    </>
  );
  const className = selectable ? filling : box === undefined ? tile : placed;
  const style = box === undefined ? undefined : { left: box.x, top: box.y, width: box.width, height: box.height };

  // Returning without preventing the default lets the link open the viewer.
  const onClick = (event: MouseEvent<HTMLAnchorElement>) => {
    const pressed = pointer.current;
    pointer.current = null;
    if (!selectable || event.detail === 0 || event.ctrlKey || event.metaKey) return;
    // A pointer's click whose press began elsewhere, the page having moved under a finger as a long press selected:
    // it is not this tile's.
    if (pressed === null) {
      event.preventDefault();
      return;
    }
    if (pressed !== "mouse") {
      if (swallow.current) {
        swallow.current = false;
        event.preventDefault();
      } else if (selection.count() > 0) {
        event.preventDefault();
        onPick?.(item.id, { shift: event.shiftKey });
      }
      return;
    }
    const before = first.current;
    first.current = null;
    // The second click of a double-click: what the first one picked is taken back, and the link opens.
    if (event.detail === 2 && before !== null && before !== "range" && !event.shiftKey && !event.altKey) {
      if (selection.has(item.id) !== before.had) onPick?.(item.id, { shift: false });
      selection.setAnchor(before.anchor);
      return;
    }
    event.preventDefault();
    // The rest of a range's pair, of a pair with Shift or Alt (the link would not open, but the browser would open a
    // window or download), or of a triple click: nothing more.
    if (event.detail >= 3 || (event.detail === 2 && before !== null)) return;
    // A first click; or a second one whose first was on another tile, quickly, across the gap.
    first.current = event.shiftKey ? "range" : { had: selection.has(item.id), anchor: selection.anchor() };
    onPick?.(item.id, { shift: event.shiftKey });
  };
  // What opens the photo, it growing out of its tile: the link is clicked again once the page's picture is taken.
  const growing = useRef(false);
  const onOpen = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick(event);
    if (event.defaultPrevented || growing.current || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const open = () => {
      growing.current = true;
      opener.current?.click();
      growing.current = false;
    };
    if (growFrom(event.currentTarget.querySelector("img"), open)) event.preventDefault();
  };
  const stopHold = () => {
    if (hold.current !== null) clearTimeout(hold.current.timer);
    hold.current = null;
  };
  const onPointerDown = (event: PointerEvent<HTMLAnchorElement>) => {
    pointer.current = event.pointerType;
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
    // The menu of a writer's tile (`TileTools`).
    "aria-keyshortcuts": selectable ? "Shift+F10" : undefined,
    className,
    style: selectable ? undefined : style,
    onClick: onOpen,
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
  const wrapper = `group ${box === undefined ? "relative aspect-square" : "absolute"} overflow-hidden rounded-[2px] bg-tile`;
  // With a mouse a click on the photo picks it, so a hovering pointer is shown no circle: the check is there for a
  // screen reader alone. On touch, where nothing hovers, it is shown while anything is selected, and only then does it
  // take a tap: before, a tap anywhere on the tile opens it.
  // Under a day's heading an empty circle would read as the day's own check, which the user had removed
  // (2026-12-10): there the check is drawn only once the photo is selected.
  const circle = selected ? "border-accent bg-accent text-on-accent" : "border-on-badge/85 bg-badge/30";
  const drawn = selecting && (selected || check === "top") ? " [@media(hover:none)]:opacity-100" : "";
  return (
    <div
      className={wrapper}
      style={style}
      data-day={day}
      // A move of the mouse brings the tools at once. Photos scrolling under a pointer held still are entered without a
      // move (Chrome sends no pointermove then): each gets them only if it stays under it a moment, as where the scroll
      // comes to rest, since mounting the tools of every photo that passes would cost the scroll its frames.
      onPointerEnter={(event) => {
        if (event.pointerType !== "mouse" || over) return;
        stopRest();
        rest.current = setTimeout(() => {
          rest.current = null;
          setOver(true);
        }, REST_MS);
      }}
      onPointerMove={(event) => {
        if (event.pointerType !== "mouse" || over) return;
        stopRest();
        setOver(true);
      }}
      onPointerLeave={() => {
        stopRest();
        setOver(false);
      }}
      onFocus={() => setFocused(true)}
      onBlur={(event) => {
        if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) setFocused(false);
      }}
    >
      {linked}
      {selected ? (
        // Selected: a ring inside the tile, over the picture, taking no click; with the focus, a second line inside it.
        <span className="pointer-events-none absolute inset-0 rounded-[2px] border-4 border-accent inset-ring-2 inset-ring-bg group-has-[a:focus-visible]:shadow-[inset_0_0_0_4px_var(--accent)]" />
      ) : null}
      <button
        type="button"
        tabIndex={-1}
        aria-pressed={selected}
        aria-label={t("timeline.select", { name: own })}
        onPointerDown={press.onPointerDown}
        onPointerCancel={press.onPointerCancel}
        onClick={(event) => {
          if (!press.owns(event)) return;
          // The keys of the grid answer the tile focused, which a click on the check would otherwise leave.
          opener.current?.focus({ preventScroll: true });
          onPick?.(item.id, { shift: event.shiftKey });
        }}
        className={`absolute ${check === "below" ? "top-11" : "top-0"} left-0 flex size-11 items-start justify-start p-2 ${selecting ? "[@media(hover:hover)]:pointer-events-none" : "pointer-events-none"}`}
      >
        <span
          className={`flex size-[22px] items-center justify-center rounded-full border-[1.5px] opacity-0 transition-opacity duration-150 ${circle}${drawn}`}
        >
          {selected ? <CheckIcon size={13} /> : null}
        </span>
      </button>
      {tools ? (
        <TileTools item={item} name={own} slug={slug} opener={opener} top={toolsTop} fits={fits} onHold={setHeld} />
      ) : null}
    </div>
  );
}

// Made-up pictures of mixed shapes for the loading state.
const ASPECTS = [1.5, 0.75, 1, 1.33, 1.5, 1, 0.75, 1.33];
const SKELETON_PIECES = Array.from({ length: 48 }, (_, index) => ({ id: `s${index}`, aspect: ASPECTS[index % ASPECTS.length]! }));
const SKELETON_BANDS = 4;

/** Grey tiles in the shape of the rows to come, announced as busy; `Loading` is for screen readers. */
export function Skeleton() {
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
    <div aria-busy="true" className={GUTTER}>
      <span className="sr-only">{t("common.loading")}</span>
      <div ref={setElement} className="relative" style={{ height }}>
        {bands.flatMap((band) =>
          band.cells.map((cell) => (
            <div
              key={cell.id}
              className="absolute rounded-[2px] bg-tile animate-pulse motion-reduce:animate-none"
              style={{ left: cell.x, top: band.top + cell.y, width: cell.width, height: cell.height }}
            />
          )),
        )}
      </div>
    </div>
  );
}
