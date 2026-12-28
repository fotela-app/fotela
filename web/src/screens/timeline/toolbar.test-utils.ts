import { vi } from "vitest";

/** The toolbar's height in a browser, where the photos start being seen: `toolbarHeight` gives it to a test's document, which lays nothing out. */
export const BAR = 52;

export function toolbarHeight(): void {
  const real = Element.prototype.getBoundingClientRect;
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const box = real.call(this);
    return this.hasAttribute("data-toolbar") ? new DOMRect(box.x, box.y, box.width, BAR) : box;
  });
}
