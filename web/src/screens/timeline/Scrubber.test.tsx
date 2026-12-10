import { act, cleanup, createEvent, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatDayHeading } from "../../i18n";
import type { Band } from "./layout";
import { Scrubber } from "./Scrubber";
import { BAR, rowsOf, slotsOf, type Row, type Slot } from "./place";

/** Three years of twelve months of 1000 px, the newest first (2024-12 down to 2022-01). */
const slots = () =>
  slotsOf(
    Array.from({ length: 36 }, (_, index) => {
      const year = 2024 - Math.floor(index / 12);
      return { month: `${year}-${String(12 - (index % 12)).padStart(2, "0")}`, height: 1000, applied: false };
    }),
  );
const totalOf = (list: readonly Slot[]) => list.reduce((sum, slot) => sum + slot.height, 0);

const mount = (onGo = vi.fn(), list: readonly Slot[] = slots(), listTop = 0, rows: readonly Row[] = rowsOf(list, () => undefined)) => {
  const view = render(<Scrubber slots={list} rows={rows} total={totalOf(list)} listTop={listTop} top={BAR} onGo={onGo} />);
  return { onGo, ...view };
};

/** A pointer event at `clientY`, which jsdom's events do not carry. */
const pointer = (type: "pointerDown" | "pointerMove" | "pointerUp", target: Element, clientY: number) => {
  const event = createEvent[type](target, { button: 0, pointerId: 1 });
  Object.defineProperty(event, "clientY", { value: clientY });
  fireEvent(target, event);
};

/** The page scrolled to `y`, and the frame that reads it run. */
const scrollTo = (y: number) => {
  Object.defineProperty(window, "scrollY", { value: y, configurable: true });
  fireEvent.scroll(window);
  act(() => void vi.advanceTimersByTime(20));
};

/** A window narrower than `rail`: the phone's tab. */
const phone = () =>
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));

beforeEach(() => {
  vi.useFakeTimers();
  Object.defineProperty(window, "innerHeight", { value: BAR + 800, configurable: true });
  Object.defineProperty(window, "scrollY", { value: 0, configurable: true });
  // The track: from below the bar, 800 px high.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
    top: BAR, height: 800, bottom: BAR + 800, left: 0, right: 48, width: 48, x: 0, y: BAR, toJSON: () => ({}),
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** A band of one day of `height` px, with its heading 12 px from its top when `first`. */
const dayBand = (day: string, top: number, height: number, first: boolean): Band => ({
  key: `${day}/${top}`,
  top,
  height,
  headings: first ? [{ key: day, label: day, x: 0, y: 12, width: 300, labelWidth: 120 }] : [],
  cells: [{ id: `${day}-${top}`, x: 0, y: first ? 12 : 0, width: 300, height: height - (first ? 15 : 3) }],
});

describe("the scrubber", () => {
  it("draws each year once, the newest at the top", () => {
    mount();
    const years = screen.getAllByText(/^20\d\d$/).map((one) => one.textContent);
    expect(years).toEqual(["2024", "2023", "2022"]);
  });

  it("leaves out a year label closer than 16 px to the one above", () => {
    // 2024 is 99 % of the list: 2023 and 2022 would be drawn 4 px apart, so only 2023 is.
    const list = slotsOf([
      { month: "2024-12", height: 99_000, applied: false },
      { month: "2023-06", height: 500, applied: false },
      { month: "2022-03", height: 500, applied: false },
    ]);
    mount(vi.fn(), list);
    expect(screen.getAllByText(/^20\d\d$/).map((one) => one.textContent)).toEqual(["2024", "2023"]);
  });

  it("goes to the month at the middle when dragged there and released, and only then", () => {
    const { onGo } = mount();
    const slider = screen.getByRole("slider");
    pointer("pointerDown", slider, BAR);
    pointer("pointerMove", slider, 464);
    expect(onGo).not.toHaveBeenCalled();
    expect(slider.getAttribute("aria-valuetext")).toBe("June 2023");
    pointer("pointerUp", slider, 464);
    // Half way of 36 months is the 19th: 2023-06 is index 18.
    expect(onGo).toHaveBeenCalledExactlyOnceWith("2023-06");
  });

  it("goes to the next older month 300 ms after ArrowDown", () => {
    const { onGo } = mount();
    const slider = screen.getByRole("slider");
    fireEvent.keyDown(slider, { key: "ArrowDown" });
    act(() => void vi.advanceTimersByTime(299));
    expect(onGo).not.toHaveBeenCalled();
    expect(slider.getAttribute("aria-valuetext")).toBe("November 2024");
    act(() => void vi.advanceTimersByTime(1));
    expect(onGo).toHaveBeenCalledExactlyOnceWith("2024-11");
  });

  it("goes once, to where the last of several quick keys chose", () => {
    const { onGo } = mount();
    const slider = screen.getByRole("slider");
    fireEvent.keyDown(slider, { key: "PageDown" });
    act(() => void vi.advanceTimersByTime(200));
    fireEvent.keyDown(slider, { key: "ArrowDown" });
    act(() => void vi.advanceTimersByTime(300));
    // Twelve months and one older than December 2024.
    expect(onGo).toHaveBeenCalledExactlyOnceWith("2023-11");
  });

  it("goes to the newest month on Home and the oldest on End", () => {
    const { onGo } = mount();
    const slider = screen.getByRole("slider");
    fireEvent.keyDown(slider, { key: "End" });
    act(() => void vi.advanceTimersByTime(300));
    expect(onGo).toHaveBeenLastCalledWith("2022-01");
    fireEvent.keyDown(slider, { key: "Home" });
    act(() => void vi.advanceTimersByTime(300));
    expect(onGo).toHaveBeenLastCalledWith("2024-12");
  });

  it("shows a label next to its marker while the page scrolls, which fades out a second after, unless motion is reduced, and whose text is not drawn once gone", () => {
    mount();
    const label = screen.getByText("December 2024", { selector: "span" });
    expect(label.className).toContain("opacity-0");
    expect(label.className).toContain("invisible");
    scrollTo(14_000 - BAR);
    expect(label.textContent).toBe("October 2023");
    expect(label.className).toContain("opacity-100");
    expect(label.className).not.toContain("invisible");
    act(() => void vi.advanceTimersByTime(1000));
    expect(label.className).toContain("opacity-0");
    expect(label.className).toContain("invisible");
    expect(label.className).toContain("transition-[opacity,visibility]");
    expect(label.className).toContain("motion-reduce:transition-none");
  });

  it("says the month in view as its value text", () => {
    mount();
    const slider = screen.getByRole("slider");
    expect(slider.getAttribute("aria-valuetext")).toBe("December 2024");
    expect(slider.getAttribute("aria-valuemin")).toBe("0");
    expect(slider.getAttribute("aria-valuemax")).toBe("35");
    expect(slider.getAttribute("aria-valuenow")).toBe("0");
    expect(slider.getAttribute("aria-label")).toBe("Date");
    expect(slider.getAttribute("aria-orientation")).toBe("vertical");
    // 2023-10 starts at 14 000 px in the list: scrolled so that it is just below the bar.
    scrollTo(14_000 - BAR);
    expect(slider.getAttribute("aria-valuetext")).toBe("October 2023");
  });

  it("is on each month when that month's start is just below the bar, whatever the heights and the list's offset", () => {
    const list = slotsOf(
      [337, 1201, 91, 4999, 2, 777, 1337, 50].map((height, index) => ({
        month: `2024-${String(12 - index).padStart(2, "0")}`,
        height,
        applied: index % 2 === 0,
      })),
    );
    mount(vi.fn(), list, 173);
    const slider = screen.getByRole("slider");
    list.forEach((slot, index) => {
      scrollTo(173 + slot.top - BAR);
      expect(slider.getAttribute("aria-valuenow")).toBe(String(index));
    });
  });

  it("draws nothing for one month", () => {
    const { container } = mount(vi.fn(), slots().slice(0, 1));
    expect(container.childElementCount).toBe(0);
  });
});

describe("the scrubber on a phone", () => {
  beforeEach(phone);

  it("is a tab that names the month, and goes to the month it is dragged to on release", () => {
    const { onGo } = mount();
    const tab = screen.getByRole("slider");
    expect(tab.textContent).toBe("December 2024");
    // Taken hold of where it is (at the top, its middle 22 px below the track's top) and moved half way down.
    pointer("pointerDown", tab, BAR + 22);
    pointer("pointerMove", tab, BAR + 22 + 400);
    expect(onGo).not.toHaveBeenCalled();
    expect(tab.textContent).toBe("June 2023");
    pointer("pointerUp", tab, BAR + 22 + 400);
    expect(onGo).toHaveBeenCalledExactlyOnceWith("2023-06");
  });

  it("does not jump to where the finger is when taken hold of off its middle", () => {
    const { onGo } = mount();
    scrollTo(12_000 - BAR);
    const tab = screen.getByRole("slider");
    expect(tab.textContent).toBe("December 2023");
    // Pressed 20 px below the tab's middle (a month is 22 px of the track) and moved 3 px.
    pointer("pointerDown", tab, BAR + 800 / 3 + 20);
    expect(tab.textContent).toBe("December 2023");
    pointer("pointerMove", tab, BAR + 800 / 3 + 23);
    expect(tab.textContent).toBe("December 2023");
    pointer("pointerUp", tab, BAR + 800 / 3 + 23);
    expect(onGo).toHaveBeenCalledExactlyOnceWith("2023-12");
  });

  it("is a target 44 px high that the page's touch gestures leave to it", () => {
    mount();
    const tab = screen.getByRole("slider");
    expect(tab.className).toContain("h-11");
    expect(tab.className).toContain("touch-none");
    expect(tab.parentElement?.className).toContain("bottom-[calc(3.5rem+env(safe-area-inset-bottom))]");
    expect(tab.className).toContain("motion-reduce:transition-none");
  });

  it("is shown while scrolling and fades out a second after, even when a month arrives meanwhile", () => {
    const { rerender } = mount();
    const tab = screen.getByRole("slider");
    expect(tab.className).toContain("opacity-0");
    scrollTo(5000);
    expect(tab.className).toContain("opacity-100");
    // A month laid out: new slots, the same months.
    const arrived = slotsOf(slots().map((slot, index) => ({ ...slot, height: index === 3 ? 1200 : slot.height })));
    rerender(<Scrubber slots={arrived} rows={rowsOf(arrived, () => undefined)} total={totalOf(arrived)} listTop={0} top={BAR} onGo={vi.fn()} />);
    // 20 ms of the second went by in the frame that read the scroll.
    act(() => void vi.advanceTimersByTime(960));
    expect(tab.className).toContain("opacity-100");
    act(() => void vi.advanceTimersByTime(20));
    expect(tab.className).toContain("opacity-0");
    expect(tab.className).toContain("transition-opacity");
    expect(tab.className).toContain("motion-reduce:transition-none");
  });

  it("names the day of the photos at the top of the window while scrolling, and the month where the month is not read yet", () => {
    // December 2024 laid out: the 14th from the top, the 2nd from 600; the other months not read.
    const list = slots().map((slot, index) => (index === 0 ? { ...slot, applied: true } : slot));
    const december = [
      dayBand("2024-12-14", 0, 300, true),
      dayBand("2024-12-14", 300, 300, false),
      dayBand("2024-12-02", 600, 400, true),
    ];
    mount(vi.fn(), list, 0, rowsOf(list, (month) => (month === "2024-12" ? december : undefined)));
    const tab = screen.getByRole("slider");
    scrollTo(500 - BAR);
    expect(tab.textContent).toBe(formatDayHeading("2024-12-14T00:00:00", true));
    scrollTo(700 - BAR);
    expect(tab.textContent).toBe(formatDayHeading("2024-12-02T00:00:00", true));
    // The value text stays the month.
    expect(tab.getAttribute("aria-valuetext")).toBe("December 2024");
    scrollTo(1500 - BAR);
    expect(tab.textContent).toBe("November 2024");
  });

  it("can be focused while hidden, and focus from the keyboard shows it", () => {
    mount();
    const tab = screen.getByRole("slider");
    expect(tab.className).toContain("opacity-0");
    expect(tab.tabIndex).toBe(0);
    act(() => tab.focus());
    expect(document.activeElement).toBe(tab);
    expect(tab.className).toContain("opacity-100");
    act(() => tab.blur());
    expect(tab.className).toContain("opacity-0");
  });

  it("is shown by focus from the keyboard after it was dragged without being focused", () => {
    mount();
    const tab = screen.getByRole("slider");
    scrollTo(5000);
    pointer("pointerDown", tab, 300);
    pointer("pointerMove", tab, 400);
    pointer("pointerUp", tab, 400);
    act(() => void vi.advanceTimersByTime(1500));
    expect(tab.className).toContain("opacity-0");
    fireEvent.keyDown(document.body, { key: "Tab" });
    act(() => tab.focus());
    expect(tab.className).toContain("opacity-100");
  });

  it("is not kept shown by the focus a press gives it", () => {
    mount();
    const tab = screen.getByRole("slider");
    scrollTo(5000);
    pointer("pointerDown", tab, 300);
    act(() => tab.focus());
    pointer("pointerUp", tab, 300);
    act(() => void vi.advanceTimersByTime(1500));
    expect(tab.className).toContain("opacity-0");
  });

  it("lets touches through to the tiles while hidden", () => {
    mount();
    const tab = screen.getByRole("slider");
    expect(tab.className).not.toContain("pointer-events-auto");
    scrollTo(5000);
    expect(tab.className).toContain("pointer-events-auto");
  });
});
