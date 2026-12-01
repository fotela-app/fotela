import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { Item } from "../../api/shapes";
import { formatDuration, formatMoment, t } from "../../i18n";
import { typeLabel } from "./groups";

declare module "@tanstack/history" {
  interface HistoryState {
    /** Set when the address was reached from a tile, for the viewer to know. */
    fromTimeline?: boolean;
  }
}

const badge = "absolute rounded bg-badge px-1.5 text-xs text-on-badge";
// The margins keep a tile that is scrolled to clear of the bars that stay (and of a phone's tabs).
const tile = "relative block aspect-square scroll-mt-28 scroll-mb-20 overflow-hidden bg-tile";

/** One picture or clip of the timeline: a link that opens it in the viewer. */
export function Tile({ item, slug, undated }: { item: Item; slug: string; undated: boolean }) {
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
  return undated ? (
    <Link
      to="/no-date/$slug/$assetId"
      params={{ slug, assetId: item.id }}
      resetScroll={false}
      state={{ fromTimeline: true }}
      data-asset={item.id}
      aria-label={name}
      className={tile}
    >
      {inside}
    </Link>
  ) : (
    <Link
      to="/photos/$slug/$assetId"
      params={{ slug, assetId: item.id }}
      resetScroll={false}
      state={{ fromTimeline: true }}
      data-asset={item.id}
      aria-label={name}
      className={tile}
    >
      {inside}
    </Link>
  );
}
