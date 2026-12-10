import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { DayHeading, dayHover } from "./heading";

afterEach(cleanup);

const HIDDEN = "[@media(hover:hover)]:opacity-0";
const heading = (key: string) => ({ key, label: key, x: 0, y: 12, width: 200, labelWidth: 100 });

function grid() {
  render(
    <div data-testid="grid" {...dayHover}>
      <DayHeading heading={heading("a")}>a</DayHeading>
      <DayHeading heading={heading("b")}>b</DayHeading>
      <a href="#a1" data-day="a">
        a1
      </a>
      <a href="#a2" data-day="a">
        a2
      </a>
      <a href="#b1" data-day="b">
        b1
      </a>
    </div>,
  );
}

const hidden = (name: string) => screen.getByRole("heading", { name }).className.includes(HIDDEN);

describe("a day's heading over the photos", () => {
  it("is hidden where a pointer can hover, and shown while the pointer is over a photo of its day only", () => {
    grid();
    expect([hidden("a"), hidden("b")]).toEqual([true, true]);
    fireEvent.pointerOver(screen.getByText("a2"));
    expect([hidden("a"), hidden("b")]).toEqual([false, true]);
    fireEvent.pointerOver(screen.getByText("b1"));
    expect([hidden("a"), hidden("b")]).toEqual([true, false]);
    fireEvent.pointerLeave(screen.getByTestId("grid"));
    expect([hidden("a"), hidden("b")]).toEqual([true, true]);
  });

  it("holds its text and no control", () => {
    grid();
    const day = screen.getByRole("heading", { name: "a" });
    expect(day.querySelectorAll("button, input, a, [tabindex]").length).toBe(0);
  });

  it("is shown while a photo of its day holds the focus", () => {
    grid();
    fireEvent.focusIn(screen.getByText("a1"));
    expect(hidden("a")).toBe(false);
    fireEvent.focusOut(screen.getByText("a1"), { relatedTarget: screen.getByText("b1") });
    fireEvent.focusIn(screen.getByText("b1"));
    expect([hidden("a"), hidden("b")]).toEqual([true, false]);
    fireEvent.focusOut(screen.getByText("b1"), { relatedTarget: null });
    expect(hidden("b")).toBe(true);
  });
});
