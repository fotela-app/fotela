import { type KeyboardEvent, type PointerEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { useAlbums, useAsset } from "../api/queries";
import type { Asset, SimilarGroup, SimilarPhoto } from "../api/shapes";
import { placeLines } from "../screens/viewer/place";
import { formatBytes, formatCoordinate, formatMeasure, formatMoment, language, t } from "../i18n";
import { Button, CheckIcon, circle, CloseIcon, Segmented, word } from "../ui";
import type { Pick } from "./choice";

export type Size = { w: number; h: number };
/** Zoom and place, one for both pictures: how many times the fitted size, and the middle in parts of the picture. */
export type View = { scale: number; x: number; y: number };
export const FITTED: View = { scale: 1, x: 0.5, y: 0.5 };

/** The frame assumed before one has been measured (and where nothing is laid out, as in a test). */
const UNMEASURED: Size = { w: 600, h: 450 };
/** How far real pixels are from fitted for a photo whose size is not known. */
const UNKNOWN_FULL = 4;
/** The part of the frame an arrow key moves by. */
const STEP = 0.1;

const within = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

/** The size of a picture of this shape, whole inside the frame. */
export function fitted(frame: Size, shape: Size): Size {
  const by = Math.min(frame.w / shape.w, frame.h / shape.h);
  return { w: shape.w * by, h: shape.h * by };
}

/**
 * The scale at which `pixels`, a picture's longer side, has one image pixel for each screen pixel. The longer side is the
 * same however the camera was held.
 */
export function fullScale(frame: Size, shape: Size, pixels: number, ratio: number): number {
  const box = fitted(frame, shape);
  return Math.max(1, pixels / (Math.max(box.w, box.h) * ratio));
}

/** No empty ground beside a picture that is wider than the frame, and a narrower one stays in the middle. */
function clamped(view: View, frame: Size, box: Size): View {
  const axis = (at: number, room: number, size: number) => {
    const half = room / (2 * size * view.scale);
    return half >= 0.5 ? 0.5 : within(at, half, 1 - half);
  };
  return { scale: view.scale, x: axis(view.x, frame.w, box.w), y: axis(view.y, frame.h, box.h) };
}

/** Another scale, with what is under `point` (in the frame) staying there. */
export function zoomAt(view: View, scale: number, point: { x: number; y: number }, frame: Size, box: Size, most: number): View {
  const next = within(scale, 1, most);
  const by = 1 / view.scale - 1 / next;
  return clamped({ scale: next, x: view.x + ((point.x - frame.w / 2) / box.w) * by, y: view.y + ((point.y - frame.h / 2) / box.h) * by }, frame, box);
}

/** The picture dragged by so many pixels of the screen. */
export function moveBy(view: View, dx: number, dy: number, frame: Size, box: Size): View {
  return clamped({ scale: view.scale, x: view.x - dx / (box.w * view.scale), y: view.y - dy / (box.h * view.scale) }, frame, box);
}

/** Where the picture stands in its frame. */
export function placed(view: View, frame: Size, box: Size): { left: number; top: number; width: number; height: number } {
  const width = box.w * view.scale;
  const height = box.h * view.scale;
  return { left: frame.w / 2 - view.x * width, top: frame.h / 2 - view.y * height, width, height };
}

// What a browser shows as it is stored; every other type goes through the server's JPEG copy.
const AS_STORED = new Set(["image/jpeg", "image/png", "image/webp", "image/gif", "image/avif"]);

/** The address of the photo with all its pixels. */
export function fullAddress(photo: { asset_id: string; mime: string }): string {
  return AS_STORED.has(photo.mime) ? `/o/${photo.asset_id}` : `/api/v1/assets/${photo.asset_id}/jpeg`;
}

const zoomed = (view: View) => view.scale > 1.001;

function megapixels(photo: SimilarPhoto): string | null {
  if (photo.width === undefined || photo.height === undefined) return null;
  const mp = (photo.width * photo.height) / 1e6;
  // As the information card counts them.
  return mp < 0.05 ? null : t("similar.megapixels", { n: formatMeasure(mp >= 10 ? Math.round(mp) : Math.round(mp * 10) / 10) });
}

const nameOf = (photo: SimilarPhoto) => photo.name ?? t("similar.noName");

type PaneProps = {
  photo: SimilarPhoto;
  view: View;
  frame: Size;
  shape: Size;
  most: number;
  onView: (change: (view: View) => View) => void;
  onFrame: (frame: Size) => void;
  onShape: (shape: Size) => void;
};

/** One picture: the preview, and over it, once it is zoomed, the real file. Keyed by the photo's id by its owner. */
function Picture({ photo, view, frame, shape, most, onView, onFrame, onShape }: PaneProps) {
  const element = useRef<HTMLDivElement>(null);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const [blank, setBlank] = useState(false);
  // Asked for at the first zoom, and kept from then on.
  const [wanted, setWanted] = useState(false);
  const [full, setFull] = useState<"loading" | "there" | "failed">("loading");
  if (!wanted && zoomed(view)) setWanted(true);
  const box = fitted(frame, shape);

  const pointOf = (event: { clientX: number; clientY: number }, at: Element) => {
    const rect = at.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  };

  // The newest of what the listener reads, so that it stays as it was added.
  const latest = useRef({ frame, box, most, onView, onFrame });
  useEffect(() => {
    latest.current = { frame, box, most, onView, onFrame };
  });
  useEffect(() => {
    const node = element.current;
    if (node === null) return;
    // Not React's onWheel, which is passive: the browser would zoom the whole page.
    const wheel = (event: WheelEvent) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      const { frame, box, most, onView } = latest.current;
      const point = pointOf(event, node);
      const factor = Math.exp(-within(event.deltaY, -50, 50) / 100);
      onView((was) => zoomAt(was, was.scale * factor, point, frame, box, most));
    };
    node.addEventListener("wheel", wheel, { passive: false });
    // A hidden pane measures nothing, and says nothing.
    const measure = () => {
      if (node.clientWidth > 0 && node.clientHeight > 0) latest.current.onFrame({ w: node.clientWidth, h: node.clientHeight });
    };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(node);
    return () => {
      node.removeEventListener("wheel", wheel);
      observer?.disconnect();
    };
  }, []);

  const move = (event: PointerEvent<HTMLDivElement>) => {
    const before = pointers.current.get(event.pointerId);
    if (before === undefined) return;
    const now = pointOf(event, event.currentTarget);
    const other = [...pointers.current].find(([id]) => id !== event.pointerId)?.[1];
    pointers.current.set(event.pointerId, now);
    if (other === undefined) {
      onView((was) => moveBy(was, now.x - before.x, now.y - before.y, frame, box));
      return;
    }
    // Two fingers: their distance zooms at their middle, and their middle drags.
    const ratio = Math.hypot(now.x - other.x, now.y - other.y) / (Math.hypot(before.x - other.x, before.y - other.y) || 1);
    const middle = { x: (now.x + other.x) / 2, y: (now.y + other.y) / 2 };
    onView((was) => moveBy(zoomAt(was, was.scale * ratio, middle, frame, box, most), (now.x - before.x) / 2, (now.y - before.y) / 2, frame, box));
  };
  const up = (event: PointerEvent) => pointers.current.delete(event.pointerId);

  return (
    <div
      ref={element}
      data-frame
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.currentTarget.setPointerCapture?.(event.pointerId);
        pointers.current.set(event.pointerId, pointOf(event, event.currentTarget));
      }}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
      onDoubleClick={(event) => {
        const point = pointOf(event, event.currentTarget);
        onView((was) => (zoomed(was) ? FITTED : zoomAt(was, most, point, frame, box, most)));
      }}
      className={`relative min-h-52 min-w-0 touch-none overflow-hidden rounded-lg select-none ${zoomed(view) ? "cursor-grab active:cursor-grabbing" : ""}`}
    >
      {blank ? (
        <p className="absolute inset-0 m-0 flex items-center justify-center p-4 text-center text-muted">{t("viewer.cannotShow")}</p>
      ) : (
        <div className="absolute" style={placed(view, frame, box)}>
          <img
            src={`/t/${photo.asset_id}/1440?v=${photo.v}`}
            alt={nameOf(photo)}
            translate={photo.name === undefined ? undefined : "no"}
            draggable={false}
            onLoad={(event) => {
              const { naturalWidth: w, naturalHeight: h } = event.currentTarget;
              if (w > 0 && h > 0) onShape({ w, h });
            }}
            onError={() => setBlank(true)}
            className="block size-full max-w-none"
          />
          {wanted && full !== "failed" ? (
            <img
              data-full
              src={fullAddress(photo)}
              alt=""
              draggable={false}
              onLoad={() => setFull("there")}
              onError={() => setFull("failed")}
              className={`absolute inset-0 block size-full max-w-none ${full === "there" ? "" : "opacity-0"}`}
            />
          ) : null}
        </div>
      )}
      {wanted && full !== "there" ? (
        <output className="pointer-events-none absolute bottom-2 left-1/2 w-max max-w-[calc(100%-1rem)] -translate-x-1/2 rounded-full bg-badge px-3 py-1 text-center text-sm text-on-badge">
          {t(full === "failed" ? "similar.noFull" : "similar.loadingFull")}
        </output>
      ) : null}
    </div>
  );
}

/** A cell of the table: what is read, and the text two photos are compared by; null while it is not known. */
type Cell = { same: string | null; node: ReactNode };

const said = (text: string): Cell => ({ same: text, node: text });
const number = (text: string): Cell => ({ same: text, node: <span data-format>{text}</span> });
const named = (text: string): Cell => ({ same: text, node: <span translate="no">{text}</span> });
const UNREAD: Cell = { same: null, node: null };

function resolution(photo: SimilarPhoto): Cell {
  if (photo.width === undefined || photo.height === undefined) return said("");
  const pixels = t("similar.pixels", { width: formatMeasure(photo.width), height: formatMeasure(photo.height) });
  const mp = megapixels(photo);
  return {
    same: pixels,
    node: (
      <>
        <span data-format>{pixels}</span>
        {mp === null ? null : <>, {mp}</>}
      </>
    ),
  };
}

function placeOf(asset: Asset | undefined): Cell {
  if (asset === undefined) return UNREAD;
  const lines = asset.place === undefined ? undefined : placeLines(asset.place, language);
  if (lines !== undefined) return named([lines.first, lines.second].filter((line) => line !== "").join(t("viewer.placeJoin")));
  // A position the server has no name for is still a place.
  if (asset.gps !== undefined) return number(t("viewer.placeValue", { lat: formatCoordinate(asset.gps.lat), lon: formatCoordinate(asset.gps.lon) }));
  return said(t("similar.noPlace"));
}

function albumsOf(asset: Asset | undefined, known: readonly { album_id: string; title: string }[] | undefined): Cell {
  if (asset === undefined) return UNREAD;
  if (asset.albums.length === 0) return said(t("similar.noAlbums"));
  if (known === undefined) return UNREAD;
  const titles = known.filter((album) => asset.albums.includes(album.album_id)).map((album) => album.title);
  return titles.length === 0 ? said(t("similar.noAlbums")) : named(titles.join(t("viewer.placeJoin")));
}

function Facts({ slug, left, right }: { slug: string; left: SimilarPhoto; right: SimilarPhoto }) {
  const first = useAsset(left.asset_id).data;
  const second = useAsset(right.asset_id).data;
  const albums = useAlbums(slug, { enabled: (first?.albums.length ?? 0) + (second?.albums.length ?? 0) > 0 }).data;
  const taken = (photo: SimilarPhoto): Cell => {
    const moment = photo.captured === undefined ? null : formatMoment(photo.captured);
    return moment === null ? said(t("similar.noDate")) : number(moment);
  };
  const camera = (photo: SimilarPhoto) => (photo.camera === undefined ? said(t("similar.noCamera")) : named(photo.camera));
  const rows: [string, Cell, Cell][] = [
    [t("similar.resolution"), resolution(left), resolution(right)],
    [t("similar.size"), number(formatBytes(left.bytes)), number(formatBytes(right.bytes))],
    [t("similar.taken"), taken(left), taken(right)],
    [t("similar.camera"), camera(left), camera(right)],
    [t("similar.place"), placeOf(first), placeOf(second)],
    [t("similar.albums"), albumsOf(first, albums), albumsOf(second, albums)],
  ];
  const cell = "border-t border-line px-2 py-1.25 align-top wrap-anywhere";
  return (
    <table className="w-full flex-none table-fixed border-collapse text-base tabular-nums">
      <tbody>
        {rows.map(([label, a, b]) => {
          const quiet = a.same !== null && a.same === b.same;
          return (
            <tr key={label} className={quiet ? "text-muted" : ""}>
              <td className={`${cell} text-right`}>{a.node}</td>
              <th scope="row" className={`${cell} w-25 text-center font-medium text-muted rail:w-28`}>
                {label}
              </th>
              <td className={cell}>{b.node}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/** Two photos of a group beside each other, over the whole window. `at`: the photo it was opened from. */
export function Compare({ slug, group, pick, at, onKeep, onClose }: { slug: string; group: SimilarGroup; pick: Pick; at: string; onKeep: (assetId: string) => void; onClose: () => void }): ReactNode {
  const { photos } = group;
  // Chosen once: a press on "Keep this one" changes `pick`, and the photos must not jump.
  const [shown, setShown] = useState(() => {
    const kept = photos.find((one) => pick.fate[one.asset_id] === "keep") ?? photos[0]!;
    const other = photos.find((one) => one.asset_id !== kept.asset_id) ?? kept;
    return { left: kept.asset_id, right: at === kept.asset_id ? other.asset_id : at };
  });
  const left = photos.find((one) => one.asset_id === shown.left) ?? photos[0]!;
  const others = photos.filter((one) => one !== left);
  const right = others.find((one) => one.asset_id === shown.right) ?? others[0] ?? left;

  const [view, setView] = useState(FITTED);
  const [frame, setFrame] = useState(UNMEASURED);
  // The previews' own shapes, which are already the right way up.
  const [shapes, setShapes] = useState<Readonly<Record<string, Size>>>({});
  // On a phone: which of the two is on the screen.
  const [side, setSide] = useState<"a" | "b">("a");

  const shapeOf = (photo: SimilarPhoto): Size =>
    shapes[photo.asset_id] ?? (photo.width !== undefined && photo.height !== undefined && photo.width > 0 && photo.height > 0 ? { w: photo.width, h: photo.height } : { w: 4, h: 3 });
  const area = (photo: SimilarPhoto) => (photo.width ?? 0) * (photo.height ?? 0);
  const larger = area(right) > area(left) ? right : left;
  const most = area(larger) > 0 ? fullScale(frame, shapeOf(larger), Math.max(larger.width!, larger.height!), window.devicePixelRatio || 1) : UNKNOWN_FULL;

  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const node = dialog.current;
    if (!node) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    node.showModal();
    return () => {
      node.close();
      opener?.focus();
    };
  }, []);

  const toRight = (id: string) => {
    if (id !== left.asset_id) setShown({ left: left.asset_id, right: id });
  };

  const keys = (event: KeyboardEvent) => {
    // The segments' radio buttons have the arrows for themselves.
    if (event.ctrlKey || event.metaKey || event.altKey || event.target instanceof HTMLInputElement) return;
    const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
    if (by !== undefined && event.shiftKey) {
      const box = fitted(frame, shapeOf(larger));
      setView((was) => moveBy(was, -by[0]! * frame.w * STEP, -by[1]! * frame.h * STEP, frame, box));
    } else if (by !== undefined && by[0] !== 0) {
      const next = others[others.indexOf(right) + by[0]!];
      if (next !== undefined) toRight(next.asset_id);
    } else if (event.key.toLowerCase() === "k") {
      onKeep(right.asset_id);
    } else {
      return;
    }
    // Not for the page under the dialog.
    event.preventDefault();
    event.stopPropagation();
  };

  const zoom = () => {
    const box = fitted(frame, shapeOf(larger));
    setView((was) => (zoomed(was) ? FITTED : zoomAt(was, most, { x: frame.w / 2, y: frame.h / 2 }, frame, box, most)));
  };

  const pane = (photo: SimilarPhoto, here: "a" | "b") => {
    const kept = pick.fate[photo.asset_id] === "keep";
    return (
      <figure aria-label={t(here === "a" ? "similar.left" : "similar.right")} className={`m-0 row-span-2 grid min-h-0 min-w-0 grid-rows-subgrid gap-2 ${side === here ? "" : "max-rail:hidden"}`}>
        <Picture
          key={photo.asset_id}
          photo={photo}
          view={view}
          frame={frame}
          shape={shapeOf(photo)}
          most={most}
          onView={setView}
          onFrame={(next) => setFrame((was) => (was.w === next.w && was.h === next.h ? was : next))}
          onShape={(shape) => setShapes((was) => ({ ...was, [photo.asset_id]: shape }))}
        />
        <figcaption className="flex min-w-0 flex-wrap items-center justify-between gap-2">
          <b translate={photo.name === undefined ? undefined : "no"} className="min-w-0 wrap-anywhere">
            {nameOf(photo)}
          </b>
          <Button variant={kept ? "go" : "plain"} aria-pressed={kept} aria-keyshortcuts={here === "b" ? "K" : undefined} onClick={() => onKeep(photo.asset_id)}>
            {kept ? <CheckIcon size={14} /> : null}
            {t(kept ? "similar.keepingThis" : "similar.keepThis")}
          </Button>
        </figcaption>
      </figure>
    );
  };

  const sizes = [megapixels(left) ?? t("similar.left"), megapixels(right) ?? t("similar.right")] as const;
  // Two of the same size are told apart by their side.
  const segment = (label: string, of: "similar.left" | "similar.right") => (sizes[0] === sizes[1] ? `${label}, ${t(of)}` : label);

  return (
    <dialog
      ref={dialog}
      aria-label={t("similar.compareTwo")}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onKeyDown={keys}
      className="fixed inset-0 m-0 size-full max-h-none max-w-none flex-col gap-3 overflow-x-hidden overflow-y-auto border-0 bg-bg p-3 text-ink open:flex rail:px-5"
    >
      <header className="flex min-w-0 flex-none items-center gap-3">
        <button type="button" aria-label={t("common.close")} title={t("common.close")} onClick={onClose} className={circle}>
          <CloseIcon size={16} />
        </button>
        <div className="min-w-0">
          <h2 className="m-0 text-md font-bold">{t("similar.compare")}</h2>
          <p data-format className="m-0 text-sm text-muted">
            {t("similar.inGroup", { count: photos.length })}
          </p>
        </div>
        <div className="ml-auto flex min-w-0 gap-1.5 overflow-x-auto p-1 max-rail:hidden">
          {photos.map((photo) => {
            const where = photo === left ? "similar.left" : photo === right ? "similar.right" : null;
            return (
              <button
                key={photo.asset_id}
                type="button"
                aria-label={where === null ? nameOf(photo) : `${nameOf(photo)}, ${t(where)}`}
                translate={photo.name === undefined ? undefined : "no"}
                onClick={() => toRight(photo.asset_id)}
                className={`h-11 w-11 flex-none cursor-pointer overflow-hidden rounded border-0 bg-tile p-0 rail:pointer-fine:h-8 ${where === null ? "opacity-55" : "outline-2 outline-offset-1 outline-accent"}`}
              >
                <img src={`/t/${photo.asset_id}/256?v=${photo.v}`} alt="" className="block size-full object-cover" />
              </button>
            );
          })}
        </div>
        <button type="button" onClick={zoom} className={`${word} flex-none max-rail:ml-auto`}>
          {t(zoomed(view) ? "similar.fit" : "similar.fullSize")}
        </button>
      </header>
      <div className="flex-none rail:hidden">
        <Segmented
          label={t("similar.shown")}
          value={side}
          options={[
            { value: "a", label: segment(sizes[0], "similar.left") },
            { value: "b", label: segment(sizes[1], "similar.right") },
          ]}
          onChange={setSide}
        />
      </div>
      <div className="grid min-h-64 min-w-0 flex-1 grid-cols-2 grid-rows-[minmax(0,1fr)_auto] gap-x-4 gap-y-2 max-rail:grid-cols-1">
        {pane(left, "a")}
        {pane(right, "b")}
      </div>
      <Facts slug={slug} left={left} right={right} />
    </dialog>
  );
}
