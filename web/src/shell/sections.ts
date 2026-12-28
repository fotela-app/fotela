// Which sections of the sidebar are folded, and the order of its albums, kept in the browser.
import { useSyncExternalStore } from "react";

const FOLDED = "fotela.sidebar.folded";
const ORDER = "fotela.albums.order";

export type AlbumOrder = "changed" | "name";

/** What was kept, or nothing: storage may be refused (a private window). */
function kept(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function keep(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Not kept: it holds for this page.
  }
}

/** The folded ids: anything but a list of them is read as none. */
function keptFolded(): ReadonlySet<string> {
  try {
    const value: unknown = JSON.parse(kept(FOLDED) ?? "[]");
    return new Set(Array.isArray(value) && value.every((id) => typeof id === "string") ? value : []);
  } catch {
    return new Set();
  }
}

let folded = keptFolded();
let order: AlbumOrder = kept(ORDER) === "name" ? "name" : "changed";
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function tell(): void {
  for (const listener of listeners) listener();
}

export function setFolded(id: string, value: boolean): void {
  if (folded.has(id) === value) return;
  const next = new Set(folded);
  if (value) next.add(id);
  else next.delete(id);
  folded = next;
  keep(FOLDED, JSON.stringify([...next]));
  tell();
}

export function useFolded(id: string): boolean {
  return useSyncExternalStore(subscribe, () => folded.has(id));
}

export function setAlbumOrder(value: AlbumOrder): void {
  if (value === order) return;
  order = value;
  keep(ORDER, value);
  tell();
}

export function useAlbumOrder(): AlbumOrder {
  return useSyncExternalStore(subscribe, () => order);
}
