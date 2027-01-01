import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import type { SimilarGroup, SimilarPhoto } from "../api/shapes";
import type { Pick } from "./choice";
import { Compare, FITTED, fitted, fullScale, moveBy, placed, zoomAt } from "./Compare";

const photo = (asset_id: string, more: Partial<SimilarPhoto> = {}): SimilarPhoto => ({
  asset_id,
  v: "v1",
  width: 6000,
  height: 4000,
  bytes: 4_000_000,
  mime: "image/jpeg",
  name: `${asset_id}.jpg`,
  captured: "2022-05-06T07:08:09",
  camera: "Canon EOS R6",
  position: false,
  video: false,
  named_faces: 0,
  ...more,
});

const photos = [
  photo("a"),
  photo("b", { width: 3000, height: 2000, bytes: 900_000, mime: "image/heic", name: "b.heic" }),
  photo("c"),
];
const group: SimilarGroup = {
  id: "g",
  kind: "copies",
  photos,
  choices: { recommended: "a", largest: "a", smallest: "b", best: "a" },
  reason: "most_detail",
  less_certain: [],
  decided: 0,
};

const asset = (id: string) => ({
  id,
  mime: "image/jpeg",
  version: "v1",
  thumb: true,
  sort_ts: 1,
  imported_at: "2024-01-01T00:00:00Z",
  favorite: false,
  tags: [],
  albums: id === "a" ? ["road"] : [],
  files: [],
  ...(id === "a" ? { place: { town: { name: "Big Sur" }, region: { name: "California" } } } : {}),
});

beforeEach(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      const url = new URL(path, "http://x");
      if (url.pathname.endsWith("/albums")) {
        return new Response(JSON.stringify({ albums: [{ album_id: "road", title: "Road trip", count: 1, shared: false, people: [], groups: [] }] }));
      }
      return new Response(JSON.stringify(asset(url.pathname.split("/").pop()!)));
    }),
  );
});

const kept = (id: string): Pick => ({ fate: Object.fromEntries(photos.map((one) => [one.asset_id, one.asset_id === id ? ("keep" as const) : ("trash" as const)])) });

function open(at = "b") {
  const onKeep = vi.fn<(id: string) => void>();
  const onClose = vi.fn();
  function Owner() {
    const [shown, setShown] = useState(false);
    const [pick, setPick] = useState(kept("a"));
    return (
      <>
        <button type="button" onClick={() => setShown(true)}>
          opener
        </button>
        {shown ? (
          <Compare
            slug="family"
            group={group}
            pick={pick}
            at={at}
            onKeep={(id) => {
              onKeep(id);
              setPick(kept(id));
            }}
            onClose={() => {
              onClose();
              setShown(false);
            }}
          />
        ) : null}
      </>
    );
  }
  render(
    <QueryClientProvider client={createQueryClient()}>
      <Owner />
    </QueryClientProvider>,
  );
  const opener = screen.getByRole("button", { name: "opener" });
  opener.focus();
  fireEvent.click(opener);
  return { onKeep, onClose, opener };
}

const dialog = () => screen.getByRole("dialog", { name: "Compare two photos" });
const side = (name: "Left" | "Right") => screen.getByRole("figure", { name });
const names = () => [side("Left"), side("Right")].map((figure) => figure.querySelector("b")!.textContent);
const frameOf = (figure: HTMLElement) => figure.querySelector<HTMLElement>("[data-frame]")!;
const where = (figure: HTMLElement) => frameOf(figure).querySelector<HTMLElement>("div")!.getAttribute("style");
const real = (figure: HTMLElement) => figure.querySelector<HTMLImageElement>("img[data-full]");
/** happy-dom's WheelEvent has neither modifier keys nor a pointer's place: here the middle of the assumed frame. */
function wheel(figure: HTMLElement, deltaY: number, ctrlKey: boolean) {
  const event = new WheelEvent("wheel", { deltaY, bubbles: true, cancelable: true });
  Object.defineProperties(event, { ctrlKey: { value: ctrlKey }, clientX: { value: 300 }, clientY: { value: 225 } });
  fireEvent(frameOf(figure), event);
}
const press = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));

describe("the arithmetic of zoom and place", () => {
  const frame = { w: 600, h: 450 };
  const box = fitted(frame, { w: 3, h: 2 });

  it("one image pixel stands for one screen pixel at full size, however the photo was turned", () => {
    expect(fullScale(frame, { w: 3, h: 2 }, 6000, 2)).toBe(5);
    expect(fullScale(frame, { w: 2, h: 3 }, 6000, 1)).toBeCloseTo(6000 / 450);
    expect(fullScale(frame, { w: 3, h: 2 }, 300, 1)).toBe(1);
  });

  it("what is under the pointer stays there while zooming", () => {
    const point = { x: 450, y: 150 };
    const at = (view: typeof FITTED) => {
      const p = placed(view, frame, box);
      return [(point.x - p.left) / p.width, (point.y - p.top) / p.height];
    };
    const before = zoomAt(FITTED, 2, { x: 300, y: 225 }, frame, box, 10);
    const after = zoomAt(before, 4, point, frame, box, 10);
    expect(at(after)[0]).toBeCloseTo(at(before)[0]!);
    expect(at(after)[1]).toBeCloseTo(at(before)[1]!);
  });

  it("a picture is not dragged past its edge, and stays in the middle while it is fitted", () => {
    expect(moveBy(FITTED, 100, 100, frame, box)).toEqual(FITTED);
    const view = zoomAt(FITTED, 2, { x: 300, y: 225 }, frame, box, 10);
    expect(moveBy(view, 10_000, 0, frame, box).x).toBeCloseTo(0.25);
    expect(moveBy(view, -10_000, 0, frame, box).x).toBeCloseTo(0.75);
  });
});

describe("two photos beside each other", () => {
  it("the kept photo is at the left and the one it was opened from at the right", () => {
    open("b");
    expect(names()).toEqual(["a.jpg", "b.heic"]);
    expect(within(side("Left")).getByRole("button", { name: "Keeping this one" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(side("Right")).getByRole("button", { name: "Keep this one" }).getAttribute("aria-keyshortcuts")).toBe("K");
    expect(within(side("Right")).getByRole("img", { name: "b.heic" }).getAttribute("src")).toBe("/t/b/1440?v=v1");
  });

  it("opened from the kept photo, the first other one is at the right", () => {
    open("a");
    expect(names()).toEqual(["a.jpg", "b.heic"]);
  });

  it("the strip puts another photo at the right", () => {
    open();
    press("c.jpg");
    expect(names()).toEqual(["a.jpg", "c.jpg"]);
    expect(screen.getByRole("button", { name: /c\.jpg.*Right/ })).toBeTruthy();
    press(/a\.jpg.*Left/);
    expect(names()).toEqual(["a.jpg", "c.jpg"]);
  });

  it("zooming one zooms the other to the same spot", () => {
    open();
    const start = where(side("Left"));
    wheel(side("Left"), -50, true);
    expect(where(side("Left"))).not.toBe(start);
    expect(where(side("Right"))).toBe(where(side("Left")));
    const zoomedIn = where(side("Left"));
    fireEvent.keyDown(dialog(), { key: "ArrowRight", shiftKey: true });
    expect(where(side("Left"))).not.toBe(zoomedIn);
    expect(where(side("Right"))).toBe(where(side("Left")));
    press("Fit");
    expect(where(side("Right"))).toBe(start);
  });

  it("the original is loaded only when it is zoomed", () => {
    open();
    expect(document.querySelector('[src^="/o/"], [src*="/jpeg"]')).toBeNull();
    wheel(side("Left"), -50, false);
    expect(real(side("Left"))).toBeNull();
    press("Full size");
    expect(real(side("Left"))!.getAttribute("src")).toBe("/o/a");
    expect(within(side("Left")).getByText("Loading the full size…")).toBeTruthy();
    // 6000 pixels in a frame that fits them in 600.
    expect(frameOf(side("Left")).querySelector<HTMLElement>("div")!.style.width).toBe("6000px");
    fireEvent.load(real(side("Left"))!);
    expect(within(side("Left")).queryByText("Loading the full size…")).toBeNull();
  });

  it("a double click switches between full size and fitted", () => {
    open();
    fireEvent.doubleClick(frameOf(side("Left")));
    expect(screen.getByRole("button", { name: "Fit" })).toBeTruthy();
    fireEvent.doubleClick(frameOf(side("Left")));
    expect(screen.getByRole("button", { name: "Full size" })).toBeTruthy();
  });

  it("a HEIC is shown through its JPEG copy", () => {
    open();
    press("Full size");
    expect(real(side("Right"))!.getAttribute("src")).toBe("/api/v1/assets/b/jpeg");
  });

  it("a picture that cannot be shown keeps its preview and says so", () => {
    open();
    press("Full size");
    fireEvent.error(real(side("Right"))!);
    expect(within(side("Right")).getByText("The full size could not be shown.")).toBeTruthy();
    expect(real(side("Right"))).toBeNull();
    expect(within(side("Right")).getByRole("img", { name: "b.heic" })).toBeTruthy();
  });

  it("keeping one hands its id on and does not close", () => {
    const { onKeep, onClose } = open();
    fireEvent.click(within(side("Right")).getByRole("button", { name: "Keep this one" }));
    expect(onKeep).toHaveBeenLastCalledWith("b");
    expect(names()).toEqual(["a.jpg", "b.heic"]);
    expect(within(side("Right")).getByRole("button", { name: "Keeping this one" })).toBeTruthy();
    press("c.jpg");
    fireEvent.keyDown(dialog(), { key: "k" });
    expect(onKeep).toHaveBeenLastCalledWith("c");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("Escape closes it and the focus goes back", () => {
    const { onClose, opener } = open();
    screen.getByRole("button", { name: "Close" }).focus();
    fireEvent(dialog(), new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledOnce();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("the arrow keys go through the group", () => {
    open();
    fireEvent.keyDown(dialog(), { key: "ArrowRight" });
    expect(names()).toEqual(["a.jpg", "c.jpg"]);
    fireEvent.keyDown(dialog(), { key: "ArrowRight" });
    expect(names()).toEqual(["a.jpg", "c.jpg"]);
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    expect(names()).toEqual(["a.jpg", "b.heic"]);
    fireEvent.keyDown(dialog(), { key: "ArrowLeft" });
    expect(names()).toEqual(["a.jpg", "b.heic"]);
  });

  it("the table shows both sides, with the place and the albums by name", async () => {
    open();
    const row = (label: string) => {
      const cells = [...screen.getByRole("rowheader", { name: label }).closest("tr")!.querySelectorAll("td")];
      return cells.map((cell) => cell.textContent);
    };
    expect(row("Resolution")).toEqual(["6000 × 4000, 24 MP", "3000 × 2000, 6 MP"]);
    expect(row("Size")).toEqual(["4 MB", "900 kB"]);
    expect(row("Camera")).toEqual(["Canon EOS R6", "Canon EOS R6"]);
    // Two that are equal are quieter.
    expect(screen.getByRole("rowheader", { name: "Camera" }).closest("tr")!.className).toContain("text-muted");
    expect(screen.getByRole("rowheader", { name: "Size" }).closest("tr")!.className).not.toContain("text-muted");
    await waitFor(() => expect(row("Albums")).toEqual(["Road trip", "None"]));
    expect(row("Place")).toEqual(["Big Sur, California", "No place"]);
  });
});
