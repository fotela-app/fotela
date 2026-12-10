// The size the slider gives the rows of photos (`optionsFor`), kept in the browser: one value for every grid.
import { useSyncExternalStore } from "react";
import { sizeOf } from "./layout";

const KEY = "fotela.size";

/** What was kept, or 1: storage may be refused (a private window) or hold anything. */
function kept(): number {
  try {
    const value = window.localStorage.getItem(KEY);
    return value === null ? 1 : sizeOf(Number.parseFloat(value));
  } catch {
    return 1;
  }
}

let size = kept();
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Sets the size (clamped to the slider's range) for every grid, and keeps it for the next visit. */
export function setSize(value: number): void {
  const next = sizeOf(value);
  if (next === size) return;
  size = next;
  try {
    window.localStorage.setItem(KEY, String(next));
  } catch {
    // Not kept: it holds for this page.
  }
  for (const listener of listeners) listener();
}

export function useSize(): number {
  return useSyncExternalStore(subscribe, () => size);
}
