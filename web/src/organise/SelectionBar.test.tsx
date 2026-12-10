import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { Frame } from "../shell/Frame";
import { SelectionTools } from "./SelectionBar";
import { selection, type Scope } from "./selection";
import { resetBatch } from "./useBatch";

vi.mock("../shell/TopBar", () => ({ TopBar: () => <header>top bar</header> }));
vi.mock("../shell/PhoneTabs", () => ({ PhoneTabs: () => null }));

const scope = (over: Partial<Scope> = {}): Scope => ({ key: "k", slug: "family", writer: true, ...over });
const photo = (id: string, over: Record<string, unknown> = {}) => ({ id, mime: "image/jpeg", version: "v", thumb: true, name: `${id}.jpg`, ...over });

type Body = { op_id: string; op: string; args: Record<string, unknown> };
type Call = { url: string; body: Body };
let calls: Call[];
let answer: (call: Call) => Response;

/** A window `wide` (600 px or more) or a phone's. */
function windowOf(wide: boolean) {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: wide, media: query, addEventListener() {}, removeEventListener() {} }));
}

beforeEach(() => {
  // The bar is a phone's: on a wider screen the toolbar above the photos holds the selection.
  windowOf(false);
  calls = [];
  answer = (call) => {
    if (call.url.endsWith("/batch")) return new Response(JSON.stringify({ op_id: call.body.op_id, duplicate: false, left_out: [] }));
    if (call.url.endsWith("/ops")) return new Response(JSON.stringify({ seq: 1, op_id: call.body.op_id, duplicate: false }));
    if (call.url.endsWith("/albums")) return new Response(JSON.stringify({ albums: [] }));
    if (call.url.endsWith("/tags")) return new Response(JSON.stringify({ tags: [] }));
    return new Response(JSON.stringify({ error: "unknown" }), { status: 404 });
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const call = { url, body: init?.body ? JSON.parse(String(init.body)) : undefined };
      calls.push(call);
      return answer(call);
    }),
  );
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

afterEach(() => {
  cleanup();
  selection.setScope(null);
  resetBatch();
});

function page(s: Scope = scope(), content = <p>content</p>) {
  act(() => selection.setScope(s));
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <Frame nav={null}>
        {content}
      </Frame>
    </QueryClientProvider>,
  );
}

const batches = () => calls.filter((call) => call.url.endsWith("/batch"));

describe("the selection bar", () => {
  it("on a wider screen leaves the top bar, and how many with Clear and the actions are in the toolbar while anything is selected", () => {
    windowOf(true);
    page(scope(), <SelectionTools />);
    // Nothing selected: no count, and no action waiting greyed out.
    expect(screen.queryByRole("button", { name: "Move to trash" })).toBeNull();
    act(() => selection.select(["a", "b"]));
    expect(screen.getByText("top bar")).toBeTruthy();
    expect(screen.getByText("2 selected")).toBeTruthy();
    for (const name of ["Add to album", "Favourite", "Tag", "Move to trash"]) expect(screen.getByRole("button", { name })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    expect(selection.count()).toBe(0);
    expect(screen.queryByText("2 selected")).toBeNull();
    act(() => selection.toggle("a"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(selection.count()).toBe(0);
  });

  it("on a phone replaces the top bar while one id is selected and goes on Clear and on Esc", () => {
    page();
    expect(screen.getByText("top bar")).toBeTruthy();
    act(() => selection.toggle("a"));
    expect(screen.queryByText("top bar")).toBeNull();
    expect(screen.getByText("1 selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    expect(screen.getByText("top bar")).toBeTruthy();
    act(() => selection.toggle("a"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByText("top bar")).toBeTruthy();
  });

  it("reads Unfavourite when every selected item is a favourite", () => {
    page();
    act(() => selection.select(["a", "b"], [photo("a", { favorite: true }), photo("b", { favorite: true })]));
    expect(screen.getByRole("button", { name: "Unfavourite" })).toBeTruthy();
    act(() => selection.select(["c"], [photo("c")]));
    expect(screen.getByRole("button", { name: "Favourite" })).toBeTruthy();
  });

  it("keeps the selection on Esc typed in a field or while another screen's dialog is open", () => {
    page();
    act(() => selection.toggle("a"));
    const field = document.body.appendChild(document.createElement("input"));
    fireEvent.keyDown(field, { key: "Escape" });
    expect(selection.count()).toBe(1);
    field.remove();
    const other = document.body.appendChild(document.createElement("dialog"));
    other.setAttribute("open", "");
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(selection.count()).toBe(1);
    other.remove();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(selection.count()).toBe(0);
  });

  it("reads Unfavourite once items given for ids already selected are all favourites", () => {
    page();
    act(() => selection.select(["a"]));
    expect(screen.getByRole("button", { name: "Favourite" })).toBeTruthy();
    act(() => selection.select(["a"], [photo("a", { favorite: true })]));
    expect(screen.getByRole("button", { name: "Unfavourite" })).toBeTruthy();
  });

  it("reads Unfavourite in the favourites scope", () => {
    page(scope({ favorites: true }));
    act(() => selection.select(["a"]));
    expect(screen.getByRole("button", { name: "Unfavourite" })).toBeTruthy();
  });

  it("moves the selection to the trash in /batch and says how many", async () => {
    page();
    act(() => selection.select(["a", "b"]));
    fireEvent.click(screen.getByRole("button", { name: "Move to trash" }));
    expect(await screen.findByText("Moved 2 to the trash")).toBeTruthy();
    expect(batches()).toHaveLength(1);
    expect(batches()[0]!.body).toMatchObject({ op: "asset.trash", args: { assets: ["a", "b"] } });
    expect(selection.count()).toBe(0);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("Moved 2 to the trash")).toBeNull();
  });

  it("names the assets that were left out", async () => {
    answer = (call) => new Response(JSON.stringify({ op_id: call.body.op_id, duplicate: false, left_out: ["b"] }));
    page();
    act(() => selection.select(["a", "b"], [photo("a"), photo("b")]));
    fireEvent.click(screen.getByRole("button", { name: "Move to trash" }));
    expect(await screen.findByText("Moved 1 to the trash")).toBeTruthy();
    expect(screen.getByText(/1 was not changed: it is no longer in the library\./)).toBeTruthy();
    expect(screen.getByText("b.jpg")).toBeTruthy();
  });

  it("keeps the selection when a run stops and resends the failed chunk with the same op_id", async () => {
    let failing = true;
    answer = (call) =>
      failing
        ? new Response(JSON.stringify({ error: "no" }), { status: 400 })
        : new Response(JSON.stringify({ op_id: call.body.op_id, duplicate: false, left_out: [] }));
    page();
    act(() => selection.select(["a", "b"]));
    fireEvent.click(screen.getByRole("button", { name: "Move to trash" }));
    expect(await screen.findByText(/0 changed, then it stopped/)).toBeTruthy();
    expect(selection.count()).toBe(2);
    failing = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Moved 2 to the trash")).toBeTruthy();
    expect(batches()).toHaveLength(2);
    expect(batches()[1]!.body.op_id).toBe(batches()[0]!.body.op_id);
  });

  it("sends album.create and then album.add with the same album_id", async () => {
    page();
    act(() => selection.select(["a", "b"]));
    fireEvent.click(screen.getByRole("button", { name: "Add to album" }));
    const field = await screen.findByLabelText("New album");
    fireEvent.change(field, { target: { value: "  Trip  " } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    expect(await screen.findByText("Added 2 to the album")).toBeTruthy();
    const create = calls.find((call) => call.url.endsWith("/ops"))!;
    expect(create.body).toMatchObject({ op: "album.create", args: { title: "Trip" } });
    await waitFor(() => expect(batches()).toHaveLength(1));
    expect(batches()[0]!.body).toMatchObject({ op: "album.add", args: { album_id: create.body.args["album_id"], assets: ["a", "b"] } });
  });
});
