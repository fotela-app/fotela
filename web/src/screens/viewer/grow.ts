// A photo grows out of its tile into the viewer, and shrinks back into the tile when it is closed. The browser's view
// transition does it: the tile's picture and the stage's have one name in turn, and only while it runs. Where the browser
// has none, or less motion is asked for, the photo is simply there.

const NAME = "photo";
/** How long the page may stand still for what it changes to: past it, what is there by then is shown. */
const LIMIT_MS = 250;

/** The tile of a photo in the grid, wherever that is. */
const tileOf = (id: string) => document.querySelector<HTMLElement>(`[data-asset="${CSS.escape(id)}"]`);
const stagePicture = () => document.querySelector<HTMLElement>("dialog[open] [data-stage] img");

let named: HTMLElement | null = null;
/** Gives the name to one picture, and takes it from the one that had it: two with one name end the transition. */
function name(picture: HTMLElement | null): void {
  named?.style.removeProperty("view-transition-name");
  named = picture;
  picture?.style.setProperty("view-transition-name", NAME);
}

/** Waits for `ready` without a frame being drawn: none is while a transition takes its second picture. */
async function until(ready: () => boolean): Promise<void> {
  const end = performance.now() + LIMIT_MS;
  while (!ready() && performance.now() < end) await new Promise((resolve) => setTimeout(resolve, 8));
}

const mayMove = () =>
  typeof document.startViewTransition === "function" &&
  document.visibilityState === "visible" &&
  !window.matchMedia("(prefers-reduced-motion: reduce)").matches;

let run = 0;
function move(from: HTMLElement, change: () => void, arrived: () => boolean, to: () => HTMLElement | null): void {
  const mine = ++run;
  name(from);
  const transition = document.startViewTransition(async () => {
    change();
    await until(arrived);
    if (mine === run) name(to());
  });
  // Ended early (by another one, a window resized) is no error; the name of a later one stays.
  transition.ready.catch(() => {});
  const over = () => {
    if (mine === run) name(null);
  };
  transition.finished.then(over, over);
}

/** Opens a photo with `open`, growing out of `picture`; false when it cannot, and then nothing has been done. */
export function growFrom(picture: HTMLElement | null, open: () => void): boolean {
  if (picture === null || !mayMove()) return false;
  move(picture, open, () => document.querySelector("dialog[open] [data-stage]") !== null, stagePicture);
  return true;
}

/** Closes the viewer with `close`, the photo shrinking into its tile where that is in view. */
export function shrinkInto(id: string, close: () => void): void {
  const picture = mayMove() ? stagePicture() : null;
  if (picture === null) {
    close();
    return;
  }
  move(
    picture,
    close,
    // The grid gives the tile the focus once it has brought it into view.
    () => !picture.isConnected && tileOf(id)?.contains(document.activeElement) === true,
    () => {
      const tile = tileOf(id)?.querySelector<HTMLElement>("img") ?? null;
      const box = tile?.getBoundingClientRect();
      return box !== undefined && box.bottom > 0 && box.top < window.innerHeight ? tile : null;
    },
  );
}
