import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { formatDates } from "../../i18n";
import { useWide } from "../../shell/useWide";
import { measurer } from "./heading";
import { datesBetween, type Row } from "./place";

/** The room a phone's tabs take at the bottom of the window. */
const TABS = 80;
/** The heading's font at its largest, in which its text is measured: 28 px, and on a phone at most 21. */
const TEXT = "text-3xl font-bold";
const LARGEST = 28;
const LARGEST_ON_A_PHONE = 21;
let measureText: ((text: string) => number) | undefined;
/** The width of `text` in the heading's font at its largest; the measurer is made the first time. */
function measure(text: string): number {
  measureText ??= measurer(TEXT);
  return measureText(text);
}

/**
 * The dates of the photos in view, large, under the toolbar of the dated timeline: "8–30 November 2026". The newest
 * is what is at the top of the window, under the toolbar, and the oldest what is at its bottom (`datesBetween`), read
 * once a frame while the page scrolls; it is drawn again only when they change. Its text is made smaller where it would
 * not fit on one line, so that the toolbar keeps its height and nothing under it moves. A screen reader reads it where
 * it is and is not told when it changes: the days' own headings are the structure.
 */
export const RangeHeading = memo(function RangeHeading({ rows, margin, top }: { rows: readonly Row[]; margin: number; top: number }) {
  // The oldest and the newest date seen, as `datesBetween` gives them; formatted only when they change.
  const [seen, setSeen] = useState("");
  const latest = useRef({ rows, margin, top });
  const read = useCallback(() => {
    const { rows, margin, top } = latest.current;
    const y = window.scrollY - margin;
    const inset = window.innerWidth < 600 ? TABS : 0;
    const dates = datesBetween(rows, y + top, y + window.innerHeight - inset);
    setSeen(dates === null ? "" : `${dates.oldest} ${dates.newest}`);
  }, []);
  useLayoutEffect(() => {
    latest.current = { rows, margin, top };
    read();
  }, [rows, margin, top, read]);
  useEffect(() => {
    let frame: number | null = null;
    const onScroll = () => {
      frame ??= requestAnimationFrame(() => {
        frame = null;
        read();
      });
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", onScroll);
      if (frame !== null) cancelAnimationFrame(frame);
    };
  }, [read]);

  // The width it has, for the size of its text.
  const box = useRef<HTMLParagraphElement>(null);
  const [room, setRoom] = useState(0);
  useLayoutEffect(() => {
    const element = box.current;
    if (element === null) return;
    const observer = new ResizeObserver(() => setRoom(element.clientWidth));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const wide = useWide();
  const [oldest = "", newest = ""] = seen.split(" ");
  const text = seen === "" ? "" : formatDates(oldest, newest);
  const largest = wide ? LARGEST : LARGEST_ON_A_PHONE;
  let size = largest;
  if (text !== "" && room > 0) {
    const needed = measure(text);
    // A little to spare: the page draws it with its letters a little closer than the measure does.
    if (needed > 0) size = Math.min(largest, Math.floor(((LARGEST * room * 0.98) / needed) * 10) / 10);
  }
  return (
    <p
      ref={box}
      aria-live="off"
      data-format
      data-range
      data-oldest={oldest || undefined}
      data-newest={newest || undefined}
      className="m-0 h-12 pb-3 leading-9 font-bold tracking-[-0.02em] whitespace-nowrap max-rail:h-10 max-rail:leading-7"
      style={{ fontSize: size }}
    >
      {text}
    </p>
  );
});
