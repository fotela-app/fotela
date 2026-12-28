import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { formatDayHeading, formatMonth, t } from "../../i18n";
import { useWide } from "../../shell/useWide";
import type { Row, Slot } from "./place";
import { dateAt } from "./place";

const KEY_DELAY = 300;
/** How long the label stays after the page stops moving, before it fades. */
const LABEL_HOLD = 1000;
const LABEL_GAP = 16;
/** The tab's height on a phone: a 44 px target, the badge drawn 32 px high inside it. */
const TAB_HEIGHT = 44;
/** Half the height of the label beside the marker. */
const LABEL_HALF = 14;

const nameOf = (month: string): string => formatMonth(`${month}-01T00:00:00`) ?? t("timeline.unknownMonth");
/** A day (`YYYY-MM-DD`) with its year, else a month (`YYYY-MM`). */
const dateOf = (date: string): string => (date.length === 10 ? (formatDayHeading(`${date}T00:00:00`, true) ?? nameOf(date.slice(0, 7))) : nameOf(date));

/** The index of the slot holding `y` from the top of the list, clamped to the months there are (slots are in order). */
function indexAt(slots: readonly Slot[], y: number): number {
  let low = 0;
  let high = slots.length - 1;
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    if (slots[middle]!.top <= y) low = middle;
    else high = middle - 1;
  }
  return Math.max(0, low);
}

/**
 * A way to reach any month: on wide screens glass labels of years over the photos' right edge with a marker for the
 * place in view, on a phone a tab that can be dragged. Letting go (or the last key, a moment later) asks `onGo` for
 * that month; nothing scrolls while dragging. Its label says where the page is: while the page moves, and for a second
 * after, it names the day of the photos at the top of the window (the month, where the month is not read yet), from
 * `rows`; while dragged or chosen by key, the month it would go to. On a phone the tab is the label, and is shown only
 * then.
 */
export function Scrubber({
  slots,
  rows,
  total,
  listTop,
  top,
  onGo,
}: {
  slots: readonly Slot[];
  rows: readonly Row[];
  total: number;
  listTop: number;
  /** Where the photos start being seen, from the top of the window: under the toolbar. */
  top: number;
  onGo: (month: string) => void;
}) {
  const wide = useWide();
  const track = useRef<HTMLDivElement | null>(null);
  const [height, setHeight] = useState(0);
  const [inView, setInView] = useState(0);
  // What is at the top of the window: a day, or a month not read yet (`dateAt`).
  const [atTop, setAtTop] = useState<string | null>(null);
  const [fraction, setFraction] = useState(0);
  const [scrolling, setScrolling] = useState(false);
  const [hover, setHover] = useState<{ index: number; y: number } | null>(null);
  const [drag, setDrag] = useState<{ index: number; y: number } | null>(null);
  const [chosen, setChosen] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);
  const keyTimer = useRef<number | null>(null);
  const chosenRef = useRef<number | null>(null);
  // Where on the tab it was taken hold of, so that it does not jump to centre on the finger.
  const grab = useRef(0);
  // Focus that came with a press is not focus from the keyboard: it does not keep the tab or the badge shown.
  const pressed = useRef(false);

  const months = slots.length;
  const span = total > 0 ? total : 1;

  // The place in view, read once a frame from the latest slots and rows; the listener and its timer outlive a month arriving.
  const latest = useRef({ slots, rows, span, listTop, top });
  const read = useRef(() => {});
  useLayoutEffect(() => {
    latest.current = { slots, rows, span, listTop, top };
    read.current = () => {
      const { slots, rows, span, listTop, top } = latest.current;
      const y = Math.min(span, Math.max(0, window.scrollY + top - listTop));
      setFraction(y / span);
      setInView(indexAt(slots, y));
      setAtTop(dateAt(rows, y));
    };
    read.current();
  }, [slots, rows, span, listTop, top]);
  useEffect(() => {
    let frame: number | null = null;
    let hold: number | null = null;
    const onScroll = () => {
      setScrolling(true);
      if (hold !== null) window.clearTimeout(hold);
      hold = window.setTimeout(() => {
        hold = null;
        setScrolling(false);
      }, LABEL_HOLD);
      if (frame === null) {
        frame = requestAnimationFrame(() => {
          frame = null;
          read.current();
        });
      }
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll);
      if (frame !== null) cancelAnimationFrame(frame);
      if (hold !== null) window.clearTimeout(hold);
    };
  }, []);

  // The track's height, for placing years and the marker: it starts under the toolbar.
  useLayoutEffect(() => {
    const measure = () => setHeight(track.current?.getBoundingClientRect().height ?? 0);
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [wide, top]);
  const room = height > 0 ? height : Math.max(1, window.innerHeight - top);
  // The month the slider is on (chosen by key, dragged to, or in view), and where its marker is on the track.
  const shownIndex = chosen ?? drag?.index ?? inView;
  const markerY = drag !== null ? drag.y : chosen !== null ? ((slots[chosen]?.top ?? 0) / span) * room : fraction * room;

  // A key pressed anywhere (Tab among them) means the next focus is the keyboard's, whatever was pressed before.
  useEffect(() => {
    const onKey = () => {
      pressed.current = false;
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      if (keyTimer.current !== null) window.clearTimeout(keyTimer.current);
    };
  }, []);

  /** Where the pointer is on the track (less where the tab was taken hold of): the month there, and its distance from the top. */
  const under = (event: PointerEvent, offset = 0): { index: number; y: number } => {
    const box = track.current?.getBoundingClientRect();
    const h = box !== undefined && box.height > 0 ? box.height : room;
    const y = Math.min(h, Math.max(0, event.clientY - (box?.top ?? 0) - offset));
    return { index: indexAt(slots, (y / h) * span), y };
  };

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button > 0) return;
    pressed.current = true;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    if (wide) {
      grab.current = 0;
      setDrag(under(event));
    } else {
      // The tab stays where it is under the finger: only moving it chooses another month.
      const box = track.current?.getBoundingClientRect();
      grab.current = event.clientY - (box?.top ?? 0) - markerY;
      setDrag({ index: shownIndex, y: markerY });
    }
  };
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (drag !== null) setDrag(under(event, grab.current));
    else if (event.pointerType === "mouse") setHover(under(event));
  };
  const onPointerUp = () => {
    if (drag === null) return;
    setDrag(null);
    const slot = slots[drag.index];
    if (slot !== undefined) onGo(slot.month);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const from = chosenRef.current ?? inView;
    const to =
      event.key === "ArrowDown" ? from + 1
      : event.key === "ArrowUp" ? from - 1
      : event.key === "PageDown" ? from + 12
      : event.key === "PageUp" ? from - 12
      : event.key === "Home" ? 0
      : event.key === "End" ? months - 1
      : null;
    if (to === null) return;
    event.preventDefault();
    const index = Math.min(months - 1, Math.max(0, to));
    chosenRef.current = index;
    setChosen(index);
    if (keyTimer.current !== null) window.clearTimeout(keyTimer.current);
    keyTimer.current = window.setTimeout(() => {
      keyTimer.current = null;
      chosenRef.current = null;
      setChosen(null);
      const slot = slots[index];
      if (slot !== undefined) onGo(slot.month);
    }, KEY_DELAY);
  };

  // Years once each, at their newest month; one too near the label above is left out.
  const years = useMemo(() => {
    const seen = new Set<string>();
    const found: { year: string; y: number }[] = [];
    let last = -Infinity;
    for (const slot of slots) {
      const year = slot.month.slice(0, 4);
      if (seen.has(year)) continue;
      seen.add(year);
      // A label drawn below its place stays inside the track.
      const y = Math.min((slot.top / span) * room, room - LABEL_GAP);
      if (y - last < LABEL_GAP) continue;
      last = y;
      found.push({ year, y });
    }
    return found;
  }, [slots, span, room]);

  if (months < 2) return null;

  const shown = slots[shownIndex]?.month ?? slots[0]!.month;
  const pointing = drag ?? hover;
  // The month a pointer or a key is on, else what is at the top of the window.
  const label =
    chosen !== null || pointing !== null
      ? nameOf(slots[chosen ?? pointing!.index]?.month ?? shown)
      : dateOf(atTop ?? slots[inView]?.month ?? shown);
  const showBadge = scrolling || hover !== null || drag !== null || chosen !== null || focused;
  const visible = scrolling || drag !== null || chosen !== null || focused;
  // The label fades as it goes, unless motion is reduced; gone, its text is not drawn (visibility changes at the
  // end of the fade), so it is not read as text on the page.
  const fade = `transition-[opacity,visibility] duration-300 motion-reduce:transition-none ${showBadge ? "visible opacity-100" : "invisible opacity-0"}`;

  const common = {
    role: "slider",
    tabIndex: 0,
    "aria-label": t("timeline.scrubber"),
    "aria-orientation": "vertical" as const,
    "aria-valuemin": 0,
    "aria-valuemax": months - 1,
    "aria-valuenow": shownIndex,
    "aria-valuetext": nameOf(shown),
    onKeyDown,
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel: () => setDrag(null),
    onFocus: () => setFocused(!pressed.current),
    onBlur: () => {
      pressed.current = false;
      setFocused(false);
    },
  };
  // Inset: the track and the tab meet the window's edge, where an outer ring would not be seen.
  const focus = "focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent";

  if (wide) {
    // The years and the marker show with the label: while the pointer is near, dragged, scrolled or focused.
    const shownLook = showBadge ? "opacity-100" : "opacity-0";
    // Photos lie under it. Unseen, it takes the pointer at the window's very edge only, so that a press on them is theirs;
    // where nothing hovers it takes a finger only while it is seen, after a scroll.
    const near = hover !== null || drag !== null || chosen !== null || focused;
    const reach = `${near ? "w-12" : "w-4"} [@media(hover:none)]:w-12 ${showBadge ? "" : "[@media(hover:none)]:pointer-events-none"}`;
    return (
      <div
        ref={track}
        {...common}
        onPointerLeave={() => setHover(null)}
        className={`fixed right-0 bottom-0 z-10 touch-none select-none ${reach} ${focus}`}
        style={{ top }}
      >
        <div className="pointer-events-none absolute inset-y-0 right-0 w-12">
          {years.map(({ year, y }) => (
            // No higher than `LABEL_GAP`, so that two years are never over each other, nor one over the window's edge.
            <span
              key={year}
              className={`pointer-events-none glass absolute right-1 h-4 rounded-full px-2.25 py-0.5 leading-[0.6875rem] text-xs font-semibold whitespace-nowrap text-ink transition-opacity duration-200 motion-reduce:transition-none ${shownLook}`}
              style={{ top: y }}
            >
              {year}
            </span>
          ))}
          <div
            className={`pointer-events-none absolute inset-x-0 h-0.5 bg-accent transition-opacity duration-200 motion-reduce:transition-none ${shownLook}`}
            style={{ top: markerY }}
          />
          <span
            className={`pointer-events-none glass absolute right-full mr-1 -translate-y-1/2 rounded px-2 py-1 text-base font-medium whitespace-nowrap text-ink ${fade}`}
            // Its middle on the marker, kept whole inside the track: at the very top, half of it would be under the bar.
            style={{ top: Math.min(room - LABEL_HALF, Math.max(LABEL_HALF, pointing !== null && chosen === null ? pointing.y : markerY)) }}
          >
            {label}
          </span>
        </div>
      </div>
    );
  }

  const tabY = Math.max(0, Math.min(room - TAB_HEIGHT, markerY - TAB_HEIGHT / 2));
  // Hidden, the tab lets touches through to the tiles under it, and its text is not drawn (it stays focusable).
  return (
    <div
      ref={track}
      className="pointer-events-none fixed right-0 bottom-[calc(3.5rem+env(safe-area-inset-bottom))] z-10 w-24"
      style={{ top }}
    >
      <div
        {...common}
        className={`absolute right-0 flex h-11 min-w-11 touch-none items-center justify-end select-none transition-opacity duration-300 motion-reduce:transition-none ${visible ? "pointer-events-auto opacity-100" : "opacity-0"} ${focus}`}
        style={{ top: tabY }}
      >
        <span
          className={`glass flex h-8 items-center rounded-l-lg px-2 text-sm font-medium whitespace-nowrap text-ink transition-[visibility] duration-300 motion-reduce:transition-none ${visible ? "visible" : "invisible"}`}
        >
          {label}
        </span>
      </div>
    </div>
  );
}
