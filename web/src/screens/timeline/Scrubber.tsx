import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { formatMonth, t } from "../../i18n";
import type { Slot } from "./place";
import { BAR } from "./place";

const KEY_DELAY = 300;
const TAB_HOLD = 1500;
const LABEL_GAP = 16;
/** The tab's height on a phone: a 44 px target, the badge drawn 32 px high inside it. */
const TAB_HEIGHT = 44;
const WIDE = "(min-width: 600px)";

const nameOf = (month: string): string => formatMonth(`${month}-01T00:00:00`) ?? t("timeline.unknownMonth");

/** Whether the window is `rail` wide or more; without `matchMedia` it is taken to be. */
function useWide(): boolean {
  const query = () => (typeof window.matchMedia === "function" ? window.matchMedia(WIDE) : null);
  const [wide, setWide] = useState(() => query()?.matches ?? true);
  useEffect(() => {
    const media = query();
    if (media === null) return;
    const change = () => setWide(media.matches);
    change();
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  return wide;
}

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
 * A way to reach any month: on wide screens a column of years with a marker for the place in view, on a phone a tab
 * naming the month, shown while scrolling, that can be dragged. Letting go (or the last key, a moment later) asks
 * `onGo` for that month; nothing scrolls while dragging.
 */
export function Scrubber({
  slots,
  total,
  listTop,
  onGo,
}: {
  slots: readonly Slot[];
  total: number;
  listTop: number;
  onGo: (month: string) => void;
}) {
  const wide = useWide();
  const track = useRef<HTMLDivElement | null>(null);
  const [height, setHeight] = useState(0);
  const [inView, setInView] = useState(0);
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

  // The place in view, read once a frame from the latest slots; the listener and its timer outlive a month arriving.
  const latest = useRef({ slots, span, listTop });
  const read = useRef(() => {});
  useLayoutEffect(() => {
    latest.current = { slots, span, listTop };
    read.current = () => {
      const { slots, span, listTop } = latest.current;
      const y = Math.min(span, Math.max(0, window.scrollY + BAR - listTop));
      setFraction(y / span);
      setInView(indexAt(slots, y));
    };
    read.current();
  }, [slots, span, listTop]);
  useEffect(() => {
    let frame: number | null = null;
    let hold: number | null = null;
    const onScroll = () => {
      setScrolling(true);
      if (hold !== null) window.clearTimeout(hold);
      hold = window.setTimeout(() => {
        hold = null;
        setScrolling(false);
      }, TAB_HOLD);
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

  // The track's height, for placing years and the marker.
  useLayoutEffect(() => {
    const measure = () => setHeight(track.current?.getBoundingClientRect().height ?? 0);
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [wide]);
  const room = height > 0 ? height : Math.max(1, window.innerHeight - BAR);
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
      // A label drawn below its place stays inside the column.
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
  const badgeIndex = chosen ?? pointing?.index ?? inView;
  const badgeMonth = slots[badgeIndex]?.month ?? shown;
  const showBadge = scrolling || hover !== null || drag !== null || chosen !== null || focused;
  const visible = scrolling || drag !== null || chosen !== null || focused;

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
  // Inset: the column and the tab meet the window's edge, where an outer ring would not be seen.
  const focus = "focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent";

  if (wide) {
    return (
      <div
        ref={track}
        {...common}
        onPointerLeave={() => setHover(null)}
        className={`fixed top-16 right-0 bottom-0 z-10 w-12 touch-none select-none ${focus}`}
      >
        {years.map(({ year, y }) => (
          <span key={year} className="pointer-events-none absolute right-1 text-xs text-muted" style={{ top: y }}>
            {year}
          </span>
        ))}
        <div className="pointer-events-none absolute inset-x-0 h-0.5 bg-accent" style={{ top: markerY }} />
        {showBadge ? (
          <span
            className="pointer-events-none absolute right-full mr-1 -translate-y-1/2 rounded bg-badge px-2 py-0.5 text-xs whitespace-nowrap text-on-badge"
            style={{ top: pointing !== null && chosen === null ? pointing.y : markerY }}
          >
            {nameOf(badgeMonth)}
          </span>
        ) : null}
      </div>
    );
  }

  const tabY = Math.max(0, Math.min(room - TAB_HEIGHT, markerY - TAB_HEIGHT / 2));
  // Hidden, the tab lets touches through to the tiles under it, and its text is not drawn (it stays focusable).
  return (
    <div
      ref={track}
      className="pointer-events-none fixed top-16 right-0 bottom-[calc(3.5rem+env(safe-area-inset-bottom))] z-10 w-24"
    >
      <div
        {...common}
        className={`absolute right-0 flex h-11 min-w-11 touch-none items-center justify-end select-none transition-opacity motion-reduce:transition-none ${visible ? "pointer-events-auto opacity-100" : "opacity-0"} ${focus}`}
        style={{ top: tabY }}
      >
        <span
          className={`flex h-8 items-center rounded-l-lg bg-badge px-2 text-xs whitespace-nowrap text-on-badge transition-[visibility] duration-150 motion-reduce:transition-none ${visible ? "visible" : "invisible"}`}
        >
          {nameOf(badgeMonth)}
        </span>
      </div>
    </div>
  );
}
