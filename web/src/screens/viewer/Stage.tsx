import { type CSSProperties, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { isStorageAway } from "../../api/client";
import type { Item } from "../../api/shapes";
import { t } from "../../i18n";
import { Button, LivePhotoIcon } from "../../ui";
import { typeLabel } from "../timeline/groups";
import { listen, letGo } from "./video";

export const isVideo = (item: Item): boolean => item.mime.startsWith("video/");
const still = (item: Item) => `/t/${item.id}/1440?v=${item.version}`;

/** The original's bytes, as stored, as a download. */
export function OriginalLink({
  item,
  title,
  className,
  role,
  onClick,
  children,
}: {
  item: Item;
  title?: string;
  className?: string;
  role?: string;
  onClick?: () => void;
  children: ReactNode;
}) {
  return (
    <a href={`/o/${item.id}`} download={item.name ?? ""} title={title} className={className} role={role} onClick={onClick}>
      {children}
    </a>
  );
}

/**
 * What became of a file that failed: "away" when only the storage of the originals cannot be used, which the session then
 * says on every page; "asking" until that is known. Another address is another try.
 */
function useFailure(url: string) {
  const client = useQueryClient();
  const [last, setLast] = useState<{ url: string; failure: "asking" | "away" | "broken" } | null>(null);
  const fail = async () => {
    setLast({ url, failure: "asking" });
    const away = await isStorageAway(url);
    setLast({ url, failure: away ? "away" : "broken" });
    if (away) void client.refetchQueries({ queryKey: ["session"] });
  };
  return { failure: last?.url === url ? last.failure : null, onFail: () => void fail(), again: () => setLast(null) };
}

/** What stands where a picture cannot be shown. */
function Blank({ item, failure = null }: { item: Item; failure?: "asking" | "away" | "broken" | null }) {
  const label = typeLabel(item);
  return (
    <div className="flex max-h-full max-w-full min-w-0 flex-none flex-col items-center gap-2 overflow-y-auto p-4 text-center wrap-anywhere">
      <b translate={label === null ? undefined : "no"}>{label ?? t("viewer.video")}</b>
      {failure === "asking" ? null : <span>{t(failure === "away" ? "viewer.photoNotNow" : "viewer.cannotShow")}</span>}
    </div>
  );
}

type Frame = { left: number; top: number; width: number; height: number };

/** Until the 1440 thumbnail is read: the place it takes, with the small one the grid and the filmstrip show in it. */
function waiting(item: Item, edge: number): CSSProperties | undefined {
  const { aspect } = item;
  if (aspect === undefined || aspect <= 0) return undefined;
  return {
    aspectRatio: aspect,
    width: `min(100cqw, ${100 * aspect}cqh)`,
    maxWidth: Math.round(Math.min(1440, edge) * Math.min(1, aspect)),
    background: `url("/t/${item.id}/256?v=${item.version}") center / cover no-repeat`,
  };
}

/**
 * The 1440 thumbnail, or the placeholder when there is none or it fails. Never the original, a GIF apart. `overlay`
 * is drawn over the picture itself (not the stage around it), in a box that follows its size.
 */
function Picture({ item, overlay, edge = 1440 }: { item: Item; overlay?: ReactNode; edge?: number }) {
  const { failure, onFail } = useFailure(still(item));
  const image = useRef<HTMLImageElement>(null);
  const [frame, setFrame] = useState<Frame | null>(null);
  const [loaded, setLoaded] = useState(false);
  const over = overlay !== undefined;
  useLayoutEffect(() => {
    const img = image.current;
    if (!over || img === null) return;
    // Kept within its box with its proportions, the picture is exactly the element's box.
    const measure = () => setFrame({ left: img.offsetLeft, top: img.offsetTop, width: img.offsetWidth, height: img.offsetHeight });
    measure();
    // The stage too: when it widens around a picture held by its height, the picture moves without changing size.
    const observer = new ResizeObserver(measure);
    observer.observe(img);
    if (img.parentElement !== null) observer.observe(img.parentElement);
    img.addEventListener("load", measure);
    return () => {
      observer.disconnect();
      img.removeEventListener("load", measure);
    };
  }, [over, failure]);
  if (!item.thumb || failure !== null) return <Blank item={item} failure={failure} />;
  return (
    <>
      <img
        ref={image}
        alt={item.name ?? ""}
        translate={item.name === undefined ? undefined : "no"}
        src={still(item)}
        fetchPriority="high"
        onError={onFail}
        onLoad={() => setLoaded(true)}
        style={loaded ? undefined : waiting(item, edge)}
        className="max-h-full max-w-full min-h-0 min-w-0 object-contain"
      />
      {over && frame !== null ? (
        <div className="absolute" style={frame}>
          {overlay}
        </div>
      ) : null}
    </>
  );
}

/** A video that stops, and stops downloading, when it goes. The source is set here, never by React. */
function Clip({ id, name, fallback, src, onFail, ...props }: {
  id: string;
  /** The file's name; without one the video is called what it is. */
  name: string | undefined;
  fallback: string;
  src: string;
  onFail: () => void;
  controls: boolean;
  preload: "metadata" | "auto";
  poster?: string;
  play?: boolean;
  onEnded?: () => void;
}) {
  const ref = useRef<HTMLVideoElement>(null);
  const { controls, preload, poster, play, onEnded } = props;
  // The handlers only set state: the newest are called, and the listeners stay as they were.
  const wantsEnd = onEnded !== undefined;
  const latest = useRef({ onFail, onEnded });
  useEffect(() => {
    latest.current = { onFail, onEnded };
  });
  useEffect(() => {
    const video = ref.current;
    if (!video) return;
    listen(video, "error", () => latest.current.onFail());
    if (wantsEnd) listen(video, "ended", () => latest.current.onEnded?.());
    video.src = src;
    if (play) {
      try {
        void Promise.resolve(video.play()).catch(() => {});
      } catch {
        // A refused play is ignored.
      }
    }
    return () => letGo(video);
  }, [id, src, play, wantsEnd]);
  return (
    <video
      ref={ref}
      controls={controls}
      preload={preload}
      playsInline
      poster={poster}
      aria-label={name ?? fallback}
      translate={name === undefined ? undefined : "no"}
      className="max-h-full max-w-full min-h-0 min-w-0"
    />
  );
}

function VideoStage({ item }: { item: Item }) {
  const { failure, onFail, again } = useFailure(`/o/${item.id}`);
  if (failure === "asking") return item.thumb ? <Picture item={item} /> : <Blank item={item} />;
  if (failure === "away") {
    return (
      <div className="flex max-h-full max-w-full min-w-0 flex-col items-center gap-3 overflow-y-auto p-4 text-center wrap-anywhere">
        {item.thumb ? <Picture item={item} /> : null}
        <output>{t("viewer.notNow")}</output>
        <Button onClick={again}>{t("viewer.tryAgain")}</Button>
      </div>
    );
  }
  if (failure === "broken") {
    return (
      <div className="flex max-h-full max-w-full min-w-0 flex-col items-center gap-3 overflow-y-auto p-4 text-center wrap-anywhere">
        {item.thumb ? <Picture item={item} /> : <Blank item={item} />}
        <p>{t("viewer.cannotPlay")}</p>
        <OriginalLink item={item} className="inline-flex min-h-11 items-center text-accent underline">
          {t("viewer.downloadOriginal")}
        </OriginalLink>
      </div>
    );
  }
  return (
    <Clip
      id={item.id}
      name={item.name}
      fallback={t("viewer.video")}
      src={`/o/${item.id}`}
      controls
      preload="metadata"
      {...(item.thumb ? { poster: still(item) } : {})}
      onFail={onFail}
    />
  );
}

/** A GIF: the original, which moves. Its thumbnail is one still frame, and stands in when the original fails or the person wants less motion. */
function Gif({ item }: { item: Item }) {
  const { failure, onFail } = useFailure(`/o/${item.id}`);
  if (failure !== null || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return <Picture item={item} />;
  return (
    <img
      alt={item.name ?? ""}
      translate={item.name === undefined ? undefined : "no"}
      src={`/o/${item.id}`}
      onError={onFail}
      className="max-h-full max-w-full min-h-0 min-w-0 object-contain"
    />
  );
}

function PictureStage({ item, overlay, edge }: { item: Item; overlay?: ReactNode; edge?: number }) {
  // "idle": the picture and the button; "playing": the clip; "gone": the clip failed, no button.
  const [live, setLive] = useState<"idle" | "playing" | "gone">("idle");
  const { onFail } = useFailure(`/o/${item.id}?role=live_video`);
  const hasLive = item.live_video === true && item.thumb;
  return (
    <>
      {live === "playing" ? (
        <Clip
          id={item.id}
          name={item.name}
          fallback={t("viewer.livePhoto")}
          src={`/o/${item.id}?role=live_video`}
          controls={false}
          preload="auto"
          play
          onFail={() => {
            setLive("gone");
            onFail();
          }}
          onEnded={() => setLive("idle")}
        />
      ) : item.mime === "image/gif" ? (
        <Gif item={item} />
      ) : (
        <Picture item={item} {...(overlay === undefined ? {} : { overlay })} {...(edge === undefined ? {} : { edge })} />
      )}
      {hasLive && live === "idle" ? (
        <button
          type="button"
          onClick={() => setLive("playing")}
          // At the stage's left while the information card covers its right side, so that it is not under the card.
          className="absolute bottom-2 left-1/2 inline-flex min-h-11 -translate-x-1/2 cursor-pointer items-center gap-2 rounded-full border border-edge bg-badge px-4 text-base text-on-badge max-side:group-data-card/stage:left-2 max-side:group-data-card/stage:translate-x-0"
        >
          <LivePhotoIcon size={20} />
          {t("viewer.playLive")}
        </button>
      ) : null}
    </>
  );
}

/**
 * What the window shows of one asset, with `overlay` over a still picture. `edge` is the longer side of the original,
 * when known: the 1440 thumbnail of a smaller one is no larger than it. Keyed by the asset's id by its owner.
 */
export function Stage({ item, overlay, edge }: { item: Item; overlay?: ReactNode; edge?: number }) {
  return (
    <div className="relative flex size-full min-h-0 min-w-0 items-center justify-center [container-type:size]">
      {isVideo(item) ? <VideoStage item={item} /> : <PictureStage item={item} {...(overlay === undefined ? {} : { overlay })} {...(edge === undefined ? {} : { edge })} />}
    </div>
  );
}
