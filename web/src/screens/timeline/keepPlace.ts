import { useEffect, useLayoutEffect, useState } from "react";

export type Anchor = { id: string; top: number };
type Box = { id: string; top: number; bottom: number };

/** The first tile whose bottom is below `from` (the bottom of the top bar). */
export function pickAnchor(tiles: Box[], from: number): Anchor | null {
  const found = tiles.find((tile) => tile.bottom > from);
  return found ? { id: found.id, top: found.top } : null;
}

/** How far to scroll so that the anchor is where it was; nothing when it cannot be found. */
export function correction(anchor: Anchor | null, topNow: number | null): number {
  return anchor === null || topNow === null ? 0 : topNow - anchor.top;
}

const tileElements = () => Array.from(document.querySelectorAll<HTMLElement>("[data-asset]"));

function take(): Anchor | null {
  if (window.scrollY <= 0) return null;
  const from = document.querySelector("header")?.getBoundingClientRect().bottom ?? 0;
  const boxes: Box[] = [];
  for (const element of tileElements()) {
    const rect = element.getBoundingClientRect();
    boxes.push({ id: element.dataset["asset"] ?? "", top: rect.top, bottom: rect.bottom });
    if (rect.bottom > from) break;
  }
  return pickAnchor(boxes, from);
}

/** What the hook remembers between renders; a plain object, since the anchor is taken while rendering. */
class Held {
  anchor: Anchor | null = null;
  key: string;
  ids: readonly string[];
  constructor(key: string, ids: readonly string[]) {
    this.key = key;
    this.ids = ids;
  }
  /** The items changed: remember the anchor, while the old items are still in the document. */
  before(key: string): void {
    if (this.key !== key) this.anchor = take();
  }
  /** The new items are in the document: the anchor and the items it was taken for. */
  after(key: string, ids: readonly string[]): { anchor: Anchor | null; ids: readonly string[] } | null {
    if (this.key === key) return null;
    const was = { anchor: this.anchor, ids: this.ids };
    this.key = key;
    this.ids = ids;
    this.anchor = null;
    return was;
  }
}

/**
 * When the items are read again and something arrived above, the photo at the
 * top of the view stays where it was. `ids` are the items in order.
 */
export function useKeepPlace(ids: readonly string[]): void {
  const key = ids.join("\n");
  const [held] = useState(() => new Held(key, ids));
  held.before(key);

  // The browser's own anchoring would correct a second time.
  useEffect(() => {
    const root = document.documentElement;
    const before = root.style.overflowAnchor;
    root.style.overflowAnchor = "none";
    return () => {
      root.style.overflowAnchor = before;
    };
  }, []);

  useLayoutEffect(() => {
    const was = held.after(key, ids);
    if (was === null) return;
    const { anchor, ids: before } = was;
    if (anchor === null || window.scrollY <= 0) return;
    const present = new Set(ids);
    let target: string | undefined = anchor.id;
    if (!present.has(target)) {
      const at = before.indexOf(anchor.id);
      target = at < 0 ? undefined : before.slice(at + 1).find((id) => present.has(id));
    }
    const element = target === undefined ? undefined : tileElements().find((one) => one.dataset["asset"] === target);
    const delta = correction(anchor, element ? element.getBoundingClientRect().top : null);
    if (delta !== 0) window.scrollBy(0, delta);
  }, [held, key, ids]);
}
