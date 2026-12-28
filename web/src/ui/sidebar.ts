// Whether the sidebar is shown. Beside the page (900 px and wider) that is kept in the browser; below, it opens over the
// page for a moment, and is hidden at first whatever was kept.
import { useEffect, useLayoutEffect, useState, useSyncExternalStore } from "react";

const KEY = "fotela.sidebar";
const ROOM = "(min-width: 900px)";

/** Storage may be refused (a private window): then it is shown, as for someone who never hid it. */
function kept(): boolean {
  try {
    return window.localStorage.getItem(KEY) !== "hidden";
  } catch {
    return true;
  }
}

let beside = kept();
let over = false;
const listeners = new Set<() => void>();
function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Whether there is room for the sidebar beside the page; without `matchMedia` there is taken to be. */
export function useSideRoom(): boolean {
  const query = () => (typeof window.matchMedia === "function" ? window.matchMedia(ROOM) : null);
  const [room, setRoom] = useState(() => query()?.matches ?? true);
  useEffect(() => {
    const media = query();
    if (media === null) return;
    const change = () => setRoom(media.matches);
    change();
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  return room;
}

/** Whether the sidebar is shown, and whether it stands beside the page or opens over it. */
export function useSidebar(): { shown: boolean; room: boolean } {
  const room = useSideRoom();
  const shown = useSyncExternalStore(subscribe, () => (room ? beside : over));
  return { shown, room };
}

/** Shows or hides the sidebar, for the room there is (`useSidebar`). */
export function showSidebar(shown: boolean, room: boolean): void {
  if ((room ? beside : over) === shown) return;
  if (room) {
    beside = shown;
    try {
      window.localStorage.setItem(KEY, shown ? "shown" : "hidden");
    } catch {
      // Not kept: it holds for this page.
    }
  } else over = shown;
  tell();
}

function tell(): void {
  for (const listener of listeners) listener();
}

let toolbars = 0;

/** A page's toolbar is here: it holds the button that shows the sidebar. */
export function useToolbarHere(): void {
  useLayoutEffect(() => {
    toolbars += 1;
    tell();
    return () => {
      toolbars -= 1;
      tell();
    };
  }, []);
}

/** Whether the page has no toolbar (some screens, a loading page, an error): the frame then has that button itself. */
export function useNoToolbar(): boolean {
  return useSyncExternalStore(subscribe, () => toolbars === 0);
}

/**
 * The buttons that show and hide it take each other's place: the focus goes from the one pressed to the other. The page
 * behind an open photo has its own button too, which is out of reach.
 */
export function toggleSidebar(shown: boolean, room: boolean): void {
  showSidebar(shown, room);
  requestAnimationFrame(() => {
    const buttons = document.querySelectorAll<HTMLElement>(shown ? "[data-hide-sidebar]" : "[data-show-sidebar]");
    [...buttons].find((one) => one.closest("[inert]") === null)?.focus({ preventScroll: true });
  });
}
