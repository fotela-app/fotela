import type { ReactElement } from "react";
import { encode } from "uqr";

/** The longest text drawn: version 10 at level M, 213 bytes. Longer codes are too dense for a phone to read easily. */
const LONGEST_VERSION = 10;

/** The grid of `text` as `data[y][x]` (true for a dark module), or null when the text is too long or cannot be encoded. */
export function qrModules(text: string): boolean[][] | null {
  try {
    const code = encode(text, { ecc: "M", border: 0 });
    if (code.version > LONGEST_VERSION) return null;
    return code.data;
  } catch {
    return null;
  }
}

/** A QR code of `text`, error level M, drawn as SVG elements with a quiet zone of 4 modules. Null when the text is too long for a code a phone reads easily (more than version 10, 213 bytes at level M). */
export function QrCode({ text, label, size = 200 }: { text: string; label: string; size?: number }): ReactElement | null {
  const modules = qrModules(text);
  if (!modules) return null;
  const n = modules.length;
  const quiet = 4;
  let d = "";
  modules.forEach((row, y) => {
    row.forEach((dark, x) => {
      if (dark) d += `M${x + quiet} ${y + quiet}h1v1h-1z`;
    });
  });
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`0 0 ${n + 2 * quiet} ${n + 2 * quiet}`}
      width={size}
      height={size}
      shapeRendering="crispEdges"
      className="rounded bg-qr-light"
    >
      <rect width="100%" height="100%" className="fill-qr-light" />
      <path className="fill-qr-dark" d={d} />
    </svg>
  );
}
