// A day's heading, drawn over the top of its first row (the dated timeline and the collection grids share it).
import { useSyncExternalStore, type FocusEvent, type PointerEvent, type ReactNode } from "react";
import type { Band, Cell, Heading } from "./layout";

/** The heading's text style; `measureLabel` measures in it. */
export const HEADING_TEXT = "text-sm font-semibold";
/** What a heading adds to its text: its padding and a few px to spare. */
const HEADING_SPARE = 16;
/** The height of the strip a heading is drawn in, over the photos: a day's check is 44 px. */
export const HEADING_STRIP = 44;
/** The width of a day's check, in its heading. */
export const DAY_CHECK = 44;

/**
 * The width of a text in the heading's own font. The font is read from the page's styles once, on the first
 * measure: a month laid out during a fling must not make the browser compute styles again for each of its days.
 * The fonts are the system's (`theme.css`), so there is no font arriving later to measure again for.
 */
function measurer(): (label: string) => number {
  const context = document.createElement("canvas").getContext("2d");
  if (context === null) return (label) => label.length * 9;
  const probe = document.createElement("span");
  probe.className = HEADING_TEXT;
  probe.ariaHidden = "true";
  document.body.append(probe);
  const style = getComputedStyle(probe);
  // From the longhands: not every browser gives the `font` shorthand of a computed style.
  context.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
  probe.remove();
  return (label) => context.measureText(label).width;
}
let measure: ((label: string) => number) | undefined;
const labelWidths = new Map<string, number>();
/** The width a heading needs for `label`, measured once per label; a writer's heading also holds the day's check. */
export function measureLabel(label: string, check = false): number {
  let known = labelWidths.get(label);
  if (known === undefined) {
    measure ??= measurer();
    known = Math.ceil(measure(label)) + HEADING_SPARE;
    labelWidths.set(label, known);
  }
  return known + (check ? DAY_CHECK : 0);
}

/**
 * Where a tile's own check goes: at its top left, or, where the heading's text or check is drawn over that corner,
 * below the heading's strip. A day of one photo whose heading has a check needs no second one (`none`).
 */
export function checkPlace(band: Band, cell: Cell, days?: ReadonlyMap<string, readonly string[]>): "top" | "below" | "none" {
  for (const heading of band.headings) {
    if (cell.y !== heading.y || cell.x < heading.x || cell.x >= heading.x + heading.labelWidth) continue;
    if (days !== undefined && cell.x === heading.x && days.get(heading.key)?.length === 1) return "none";
    return "below";
  }
  return "top";
}

// The day the pointer is over, and the day of the element focused: their headings are shown. One for the page.
let pointed: string | null = null;
let focused: string | null = null;
// The days whose headings are kept at the top of the window (`Pinned`): their own headings are not drawn meanwhile.
let kept: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();
function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
function set(which: "pointed" | "focused", key: string | null) {
  if ((which === "pointed" ? pointed : focused) === key) return;
  if (which === "pointed") pointed = key;
  else focused = key;
  for (const listener of listeners) listener();
}
/** Drawn nowhere, and still in the accessibility tree: a clip is not transitioned, so it goes and comes back at once. */
export const CLIPPED = "[clip-path:inset(0_0_100%_0)]";
/** The days whose headings are drawn at the top of the window instead of over their first row; none, to stop. */
export function keepHeadings(keys: readonly string[]): void {
  if (keys.length === kept.size && keys.every((key) => kept.has(key))) return;
  kept = new Set(keys);
  for (const listener of listeners) listener();
}
const dayOf = (target: EventTarget | null): string | null =>
  target instanceof Element ? (target.closest("[data-day]")?.getAttribute("data-day") ?? null) : null;

/**
 * For the element holding a grid: which day the pointer is over and which day holds the focus, read from the
 * `data-day` of the tile or heading under them, so that only that day's heading is shown.
 */
export const dayHover = {
  onPointerOver: (event: PointerEvent) => set("pointed", dayOf(event.target)),
  onPointerLeave: () => set("pointed", null),
  onFocus: (event: FocusEvent) => set("focused", dayOf(event.target)),
  onBlur: (event: FocusEvent) => set("focused", dayOf(event.relatedTarget)),
};

/** The key of the day a cell belongs to: the heading over it, else the day whose later row the band is (`<day>/<row>`). */
export function dayKeyOf(band: Band, cell: Cell): string {
  for (const heading of band.headings) {
    if (cell.y === heading.y && cell.x >= heading.x && cell.x < heading.x + heading.width) return heading.key;
  }
  return band.key.slice(0, band.key.lastIndexOf("/"));
}

/** How a heading is drawn: a dark strip fading into the photos, its text white. The heading kept at the top is drawn alike. */
export const HEADING_STRIP_LOOK = `pointer-events-none absolute flex items-center overflow-hidden whitespace-nowrap bg-linear-to-b from-badge/75 to-transparent pr-2 ${HEADING_TEXT} text-on-badge [text-shadow:0_1px_2px_rgb(0_0_0/0.7)]`;

/**
 * The heading over the first row of its day: a dark strip fading into the photos, the check (if any), the text.
 * Where there is a pointer that can hover, it is shown only while the pointer is over the day (or the day holds the
 * focus); on touch there is none, and it is always shown. While it is kept at the top of the window (`keepHeadings`),
 * it is not drawn here, at once both ways: the two would be seen one over the other as it goes under the bar. It is
 * clipped away rather than made invisible, so that it stays the heading a screen reader finds (the copy is hidden from
 * them), and a clipped heading takes no clicks from the copy's check.
 */
export function DayHeading({ heading, check, children }: { heading: Heading; check?: ReactNode; children: ReactNode }) {
  const shown = useSyncExternalStore(subscribe, () => pointed === heading.key || focused === heading.key);
  const elsewhere = useSyncExternalStore(subscribe, () => kept.has(heading.key));
  return (
    <h2
      data-day={heading.key}
      className={`${HEADING_STRIP_LOOK} z-10 transition-opacity motion-reduce:transition-none ${shown ? "" : "[@media(hover:hover)]:opacity-0"}${elsewhere ? ` ${CLIPPED}` : ""}`}
      style={{ left: heading.x, top: heading.y, width: heading.width, height: HEADING_STRIP }}
    >
      {check ?? <span className="w-2 shrink-0" />}
      {children}
    </h2>
  );
}
