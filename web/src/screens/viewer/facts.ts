// What the information card says about a photo's file and exposure, worked out from the asset as the server gives it.
import type { Asset, Item } from "../../api/shapes";
import { formatBytes, formatMeasure, t } from "../../i18n";
import { typeLabel } from "../timeline/groups";

// Names of formats, the same in every language; the pictures' are `typeLabel`'s.
const VIDEO_LABELS: Record<string, string> = {
  "video/quicktime": "MOV",
  "video/mp4": "MP4",
  "video/x-m4v": "M4V",
  "video/webm": "WebM",
  "video/3gpp": "3GP",
  "video/x-matroska": "MKV",
  "video/x-msvideo": "AVI",
};

/** The format's name for the badge: "JPEG", "HEIC", "MOV"; null for a video of a kind without one. */
export function formatName(item: Item): string | null {
  return typeLabel(item) ?? (Object.hasOwn(VIDEO_LABELS, item.mime) ? VIDEO_LABELS[item.mime]! : null);
}

/** Seconds from the file's fraction ("1/500", "2", "747943/1000000000"); null when it is none or not positive. */
export function seconds(text: string): number | null {
  const [top, bottom, ...rest] = text.split("/");
  if (rest.length > 0 || top === undefined) return null;
  const value = Number(top) / (bottom === undefined ? 1 : Number(bottom));
  return Number.isFinite(value) && value > 0 ? value : null;
}

/** The shutter: 1/N below 0.3 s, N the nearest whole number; else seconds with one decimal at most. */
export function shutter(text: string): string | null {
  const s = seconds(text);
  if (s === null) return null;
  if (s < 0.3) return t("viewer.shutter", { value: formatMeasure(Math.round(1 / s)) });
  return t("viewer.seconds", { value: formatMeasure(Math.round(s * 10) / 10) });
}

const THIRDS: [number, string][] = [
  [1 / 3, "⅓"],
  [2 / 3, "⅔"],
];

/** The exposure bias: "0", "+⅓", "−0.7", "+1⅔"; thirds as fractions where the value is one to 0.01. */
export function bias(ev: number): string {
  const size = Math.abs(Math.round(ev * 100) / 100);
  if (size === 0) return formatMeasure(0);
  const sign = ev > 0 ? "+" : "−";
  const whole = Math.trunc(size);
  const third = THIRDS.find(([part]) => Math.abs(size - whole - part) <= 0.01);
  if (third === undefined) return `${sign}${formatMeasure(size)}`;
  return `${sign}${whole > 0 ? formatMeasure(whole) : ""}${third[1]}`;
}

/** The focal length: the 35 mm equivalent when the file has it, else the physical length. */
export function focal(asset: Asset): string | null {
  const mm = asset.focal_length_35mm ?? asset.focal_length_mm;
  return mm === undefined ? null : t("viewer.millimetres", { value: formatMeasure(mm) });
}

const aperture = (asset: Asset) => (asset.f_number === undefined ? null : t("viewer.aperture", { value: formatMeasure(asset.f_number) }));

/** The exposure strip: ISO, focal length, bias, aperture and shutter, each only when known. */
export function exposureCells(asset: Asset): { key: string; text: string }[] {
  const cells: [string, string | null][] = [
    ["iso", asset.iso === undefined ? null : t("viewer.iso", { value: formatMeasure(asset.iso) })],
    ["focal", focal(asset)],
    ["ev", asset.exposure_bias_ev === undefined ? null : t("viewer.ev", { value: bias(asset.exposure_bias_ev) })],
    ["aperture", aperture(asset)],
    ["shutter", asset.exposure_time === undefined ? null : shutter(asset.exposure_time)],
  ];
  return cells.flatMap(([key, text]) => (text === null ? [] : [{ key, text }]));
}

/** The lens line: the lens's name when the file has one, else the focal length and the aperture that are known. */
export function lens(asset: Asset): string | null {
  if (asset.lens_model !== undefined) return asset.lens_model;
  const parts = [focal(asset), aperture(asset)].filter((part) => part !== null);
  return parts.length === 0 ? null : parts.join(" · ");
}

/** The size line: megapixels and the dimensions when known, and the file's size on disk; `data` is a number alone. */
export function sizeParts(asset: Asset, bytes: number | undefined): { key: string; text: string; data: boolean }[] {
  const parts: { key: string; text: string; data: boolean }[] = [];
  if (asset.width !== undefined && asset.height !== undefined) {
    const mp = (asset.width * asset.height) / 1e6;
    // Ten and more whole, as cameras are sold; below ten with one decimal. A picture under 0.05 MP is not counted in them.
    if (mp >= 0.05) parts.push({ key: "mp", text: t("viewer.megapixels", { value: formatMeasure(mp >= 10 ? Math.round(mp) : Math.round(mp * 10) / 10) }), data: false });
    parts.push({ key: "dimensions", text: t("viewer.dimensions", { width: asset.width, height: asset.height }), data: true });
  }
  if (bytes !== undefined) parts.push({ key: "bytes", text: formatBytes(bytes), data: true });
  return parts;
}

/** Where a photo is in the dated timeline: its place counted from the newest, of all. `months` newest first. */
export function positionOf(months: readonly { month: string; count: number }[], month: string, index: number): { n: number; total: number } | null {
  const at = months.findIndex((one) => one.month === month);
  if (at < 0 || index < 0) return null;
  const before = months.slice(0, at).reduce((sum, one) => sum + one.count, 0);
  const total = months.reduce((sum, one) => sum + one.count, 0);
  const n = before + index + 1;
  return n > total ? null : { n, total };
}
