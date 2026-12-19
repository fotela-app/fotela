import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { t } from "../i18n";
import { DropArea } from "./DropArea";
import { upload } from "./uploads";

const here = vi.hoisted(() => ({ place: null as { slug: string; library: string } | null }));
vi.mock("./place", () => ({ usePlace: () => here.place, nameOf: (to: { library: string }) => to.library }));
vi.mock("./uploads", () => ({ upload: vi.fn() }));

/** A drag event over the page; gives whether the page kept the browser from acting on it itself. */
async function drag(type: string, kinds = ["Files"]): Promise<{ kept: boolean; effect: string }> {
  const event = new Event(type, { bubbles: true, cancelable: true });
  const dataTransfer = { types: kinds, dropEffect: "", items: [{ kind: "file", getAsFile: () => new File(["x"], "a.jpg") }] };
  Object.assign(event, { dataTransfer });
  await act(async () => {
    document.body.dispatchEvent(event);
    await Promise.resolve();
  });
  return { kept: event.defaultPrevented, effect: dataTransfer.dropEffect };
}

function show(place: typeof here.place) {
  here.place = place;
  render(
    <QueryClientProvider client={createQueryClient()}>
      <DropArea />
    </QueryClientProvider>,
  );
}

const family = { slug: "family", library: "Family" };
const said = () => screen.queryByText(t("upload.dropTo", { name: "Family" }));

afterEach(() => {
  vi.mocked(upload).mockClear();
  document.querySelector("dialog")?.remove();
});

describe("dropping files on the page", () => {
  it("names where they go while they are over it, and takes them there", async () => {
    show(family);
    expect(said()).toBeNull();
    expect((await drag("dragover")).effect).toBe("copy");
    expect(said()).not.toBeNull();
    await drag("drop");
    expect(said()).toBeNull();
    await vi.waitFor(() => expect(upload).toHaveBeenCalledOnce());
    expect(vi.mocked(upload).mock.calls[0]![1]).toEqual(family);
  });

  it("never lets the browser leave the page for a file, even where none can be added", async () => {
    show(null);
    expect(await drag("dragover")).toEqual({ kept: true, effect: "none" });
    expect((await drag("drop")).kept).toBe(true);
    expect(upload).not.toHaveBeenCalled();
  });

  it("takes none while a dialog or a photo is open over the page", async () => {
    show(family);
    document.body.append(Object.assign(document.createElement("dialog"), { open: true }));
    await drag("dragover");
    expect(said()).toBeNull();
    await drag("drop");
    expect(upload).not.toHaveBeenCalled();
  });

  it("does not take a photo of the page itself for a file, and leaves other drags alone", async () => {
    show(family);
    await drag("dragstart");
    await drag("dragover");
    expect(said()).toBeNull();
    await drag("dragend");
    expect((await drag("dragover", ["text/plain"])).kept).toBe(false);
  });
});
