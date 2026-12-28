import { useLayoutEffect, useRef, useState } from "react";
import type { Item } from "../../api/shapes";
import { t } from "../../i18n";
import { isVideo } from "./Stage";

/** A film is 32 px wide, and 2 px apart from the next: a slot is 34 px. */
const FILM = 32;
const SLOT = 34;
/** The current film is wider, with room at each side. */
const CURRENT = 60;
const SIDE = 5;
/** The current film and its room: half the strip less half of this stands empty before the first film and after the last,
 * so that every film, the first and the last too, comes to the middle. */
const MIDDLE = CURRENT + 2 * SIDE;
/** What follows the current film stands this much further along. */
const EXTRA = MIDDLE - FILM;
/** Films drawn beyond each edge of the strip. */
const OVER = 8;
/** The width assumed before the strip has been measured (and where nothing is laid out, as in a test). */
const UNMEASURED = 1200;

const reduced = () => typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/**
 * A strip of thumbnails along the bottom, centred on the current one, which is wider and is the strip's one Tab
 * stop. Only the films near what is in view are in the document. Choosing one calls `onOpen`; the arrows step as they
 * do anywhere in the viewer, and the focus follows the current film when it was in the strip.
 */
export function Filmstrip({ items, current, onOpen }: { items: readonly Item[]; current: string; onOpen(id: string): void }) {
  const strip = useRef<HTMLDivElement>(null);
  // The scrolled offset, kept to whole slots so that a scroll redraws only when another film comes into view.
  const [view, setView] = useState({ left: 0, width: 0 });
  const focused = useRef(false);
  // The photo and the index the strip was last centred on.
  const placedOn = useRef<string | null>(null);
  const placedAt = useRef(-1);
  // Thumbnails that failed to load (by id and version): their film stays blank, as a tile does.
  const [failed, setFailed] = useState<ReadonlySet<string>>(() => new Set());
  const at = items.findIndex((one) => one.id === current);

  const measure = (element: HTMLElement, left = element.scrollLeft) =>
    setView((was) => {
      const now = { left: Math.floor(left / SLOT) * SLOT, width: element.clientWidth };
      return now.left === was.left && now.width === was.width ? was : now;
    });

  const place = (element: HTMLElement, index: number, smooth: boolean) => {
    const target = index * SLOT;
    if (typeof element.scrollTo === "function") element.scrollTo({ left: target, behavior: smooth ? "smooth" : "instant" });
    measure(element, target);
  };

  useLayoutEffect(() => {
    const element = strip.current;
    if (element === null || typeof ResizeObserver === "undefined") return;
    let width = element.clientWidth;
    const observer = new ResizeObserver(() => {
      // Placed while its dialog was not yet open, where a scroll does nothing; or the window was resized. The current
      // film goes to the middle.
      const changed = element.clientWidth !== width;
      width = element.clientWidth;
      if (changed && width > 0 && placedAt.current >= 0) place(element, placedAt.current, false);
      else measure(element);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => {
    const element = strip.current;
    if (element === null || at < 0) return;
    if (placedOn.current === current && placedAt.current === at) return;
    // Smoothly only to another photo: when months come in around the same one, it stays where it was drawn.
    const smooth = placedOn.current !== null && placedOn.current !== current && !reduced();
    placedOn.current = current;
    placedAt.current = at;
    place(element, at, smooth);
    if (!focused.current) return;
    const frame = requestAnimationFrame(() => element.querySelector<HTMLElement>('[aria-current="true"]')?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(frame);
  }, [at, current]);

  const width = view.width || UNMEASURED;
  const pad = (width - MIDDLE) / 2;
  const first = Math.max(0, Math.floor((view.left - pad) / SLOT) - OVER);
  const last = Math.min(items.length - 1, Math.ceil((view.left + width - pad) / SLOT) + OVER);
  const shown = items.slice(first, last + 1);

  return (
    <nav aria-label={t("viewer.filmstrip")} className="flex-none pb-[env(safe-area-inset-bottom)]">
      <div
        ref={strip}
        onScroll={(event) => measure(event.currentTarget)}
        onWheel={(event) => {
          // A mouse's wheel turns the strip.
          if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) event.currentTarget.scrollLeft += event.deltaY;
        }}
        onFocus={() => {
          focused.current = true;
        }}
        onBlur={(event) => {
          // A film that leaves the document takes the focus with it, without anything else having it: that is not leaving.
          if (event.relatedTarget !== null && !event.currentTarget.contains(event.relatedTarget)) focused.current = false;
        }}
        className="h-15.5 overflow-x-auto overflow-y-hidden py-2.25 [overflow-anchor:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
      >
        {/* A row, so that the films move along as one widens; what is before the first drawn is left empty. */}
        <div
          className="flex h-11 gap-0.5"
          style={{
            // Of the strip's own width, so that a resize keeps the film in the middle.
            width: items.length === 0 ? 0 : `calc(100% + ${items.length * SLOT - (SLOT - FILM) + (at < 0 ? 0 : EXTRA) - MIDDLE}px)`,
            paddingLeft: `calc((100% - ${MIDDLE}px) / 2 + ${first * SLOT + (at >= 0 && at < first ? EXTRA : 0)}px)`,
          }}
        >
          {shown.map((item) => {
            const here = item.id === current;
            const thumb = `${item.id}/${item.version}`;
            return (
              <button
                key={item.id}
                type="button"
                data-film={item.id}
                tabIndex={here ? 0 : -1}
                aria-current={here ? "true" : undefined}
                aria-label={item.name ?? (isVideo(item) ? t("viewer.video") : t("viewer.photo"))}
                translate={item.name === undefined ? undefined : "no"}
                onClick={() => {
                  if (!here) onOpen(item.id);
                }}
                className={`h-11 flex-none cursor-pointer overflow-hidden rounded-[3px] border-0 bg-tile p-0 transition-[width,margin] duration-200 ${here ? "mx-1.25 w-15" : "w-8"}`}
              >
                {item.thumb && !failed.has(thumb) ? (
                  <img
                    src={`/t/${item.id}/256?v=${item.version}`}
                    alt=""
                    decoding="async"
                    fetchPriority="low"
                    onError={() => setFailed((was) => new Set(was).add(thumb))}
                    className="block size-full object-cover"
                  />
                ) : null}
              </button>
            );
          })}
        </div>
      </div>
    </nav>
  );
}
