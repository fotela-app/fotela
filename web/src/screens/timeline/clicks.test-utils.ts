// For tests: clicks on a tile as a browser sends them. A tile reads what pressed it (`pointerdown`) and the click's
// count (`detail`); a bare `fireEvent.click` has a count of 0, which is a click no pointer made (Enter, a screen reader).
import { fireEvent } from "@testing-library/react";

type Keys = { shiftKey?: boolean; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean };

/** One click of a mouse, the `count`th of a run of clicks. True when nothing prevented its default. */
export function mouseClick(element: HTMLElement, keys: Keys = {}, count = 1): boolean {
  fireEvent.pointerDown(element, { pointerType: "mouse", ...keys });
  fireEvent.pointerUp(element, { pointerType: "mouse", ...keys });
  return fireEvent.click(element, { detail: count, ...keys });
}

/** A double-click of a mouse: two clicks, the second counted 2, then `dblclick`. True when the second click's default ran. */
export function doubleClick(element: HTMLElement, keys: Keys = {}): boolean {
  mouseClick(element, keys, 1);
  const second = mouseClick(element, keys, 2);
  fireEvent.dblClick(element, { detail: 2, ...keys });
  return second;
}

/** A tap of a finger. True when nothing prevented its default. */
export function tap(element: HTMLElement): boolean {
  fireEvent.pointerDown(element, { pointerType: "touch", clientX: 10, clientY: 10 });
  fireEvent.pointerUp(element, { pointerType: "touch", clientX: 10, clientY: 10 });
  return fireEvent.click(element, { detail: 1 });
}
