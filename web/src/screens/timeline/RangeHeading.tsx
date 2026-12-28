import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { formatDates } from "../../i18n";
import { datesBetween, type Row } from "./place";

/** The room a phone's tabs take at the bottom of the window. */
const TABS = 80;

/**
 * The dates of the photos in view, the title of the dated timeline's toolbar: "8–30 November 2026". The newest is what
 * is at the top of the window, under the toolbar, and the oldest what is at its bottom (`datesBetween`), read once a
 * frame while the page scrolls; it is drawn again only when they change. A screen reader reads it where it is and is not
 * told when it changes: the days' own headings are the structure.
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

  const [oldest = "", newest = ""] = seen.split(" ");
  const text = seen === "" ? "" : formatDates(oldest, newest);
  return (
    <p
      aria-live="off"
      data-format
      data-range
      data-oldest={oldest || undefined}
      data-newest={newest || undefined}
      title={text || undefined}
      className="m-0 min-h-[1lh] truncate max-rail:text-md"
    >
      {text}
    </p>
  );
});
