import { Link } from "@tanstack/react-router";
import { useLayoutEffect, useState } from "react";
import type { Item } from "../../api/shapes";
import { formatDuration, formatMoment, t } from "../../i18n";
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

/** Where a tile is inside its band, in px. */
export type Box = { x: number; y: number; width: number; height: number };

/**
 * One picture or clip of the timeline: a link that opens it in the viewer. With `box` it is placed
 * there; the picture covers the box and never changes its size. `tabIndex` is 0 for the one tile of the grid
 * that Tab stops at (the others are reached with the arrow keys), -1 for the rest.
 */
export function Tile({
  item,
  slug,
  undated,
  box,
  tabIndex,
}: {
  item: Item;
  slug: string;
  undated: boolean;
  box?: Box;
  tabIndex?: 0 | -1;
}) {
  // The version of the picture that failed: another version is another try.
  const [failed, setFailed] = useState<string | null>(null);
  const label = typeLabel(item);
  const type = label ?? t("timeline.video");
  const moment = item.captured === undefined ? null : formatMoment(item.captured);
  const when = moment ?? item.name ?? "";
  const name = when ? t("timeline.tile", { type, when }) : type;
  const inside = (
    <>
      {item.thumb && failed !== item.version ? (
        <img
          loading="lazy"
          decoding="async"
          alt=""
          src={`/t/${item.id}/256?v=${item.version}`}
          onError={() => setFailed(item.version)}
          className="absolute inset-0 size-full object-cover"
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
      {item.live_video ? <span className={`${badge} top-1 left-1`}>{t("timeline.live")}</span> : null}
    </>
  );
  const className = box === undefined ? tile : placed;
  const style = box === undefined ? undefined : { left: box.x, top: box.y, width: box.width, height: box.height };
  return undated ? (
    <Link
      to="/no-date/$slug/$assetId"
      params={{ slug, assetId: item.id }}
      resetScroll={false}
      state={{ fromTimeline: true }}
      data-asset={item.id}
      tabIndex={tabIndex}
      aria-label={name}
      className={className}
      style={style}
    >
      {inside}
    </Link>
  ) : (
    <Link
      to="/photos/$slug/$assetId"
      params={{ slug, assetId: item.id }}
      search={true}
      resetScroll={false}
      state={{ fromTimeline: true }}
      data-asset={item.id}
      tabIndex={tabIndex}
      aria-label={name}
      className={className}
      style={style}
    >
      {inside}
    </Link>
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
