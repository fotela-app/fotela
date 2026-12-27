import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { t } from "../i18n";
import { chosen } from "./files";
import { UploadPanel } from "./UploadPanel";
import { AT_ONCE, forget, upload, uploadsFor, type Destination } from "./uploads";

/** A request of the page, answered by the test. */
class Request {
  static all: Request[] = [];
  headers: Record<string, string> = {};
  url = "";
  status = 0;
  responseText = "";
  file!: File;
  over = false;
  answered: Record<string, string> = {};
  upload: { onprogress?: (event: { loaded: number }) => void } = {};
  onload?: () => void;
  onerror?: () => void;
  onabort?: () => void;
  open(_method: string, url: string) {
    this.url = url;
  }
  setRequestHeader(name: string, value: string) {
    this.headers[name] = value;
  }
  getResponseHeader(name: string) {
    return this.answered[name] ?? null;
  }
  send(file: File) {
    this.file = file;
    Request.all.push(this);
  }
  abort() {
    if (this.over) return;
    this.over = true;
    this.onabort?.();
  }
  async answer(status: number, headers: Record<string, string> = {}, body: unknown = {}) {
    this.over = true;
    this.status = status;
    this.answered = headers;
    this.responseText = JSON.stringify(body);
    await act(async () => {
      this.onload?.();
      await vi.advanceTimersByTimeAsync(0);
    });
  }
  async lose() {
    this.over = true;
    await act(async () => {
      this.onerror?.();
      await vi.advanceTimersByTimeAsync(0);
    });
  }
  added = (id: string) => this.answer(201, { "Fotela-Outcome": "imported", "Fotela-Asset": id });
  there = (id: string) => this.answer(201, { "Fotela-Outcome": "duplicate", "Fotela-Asset": id });
}

const library: Destination = { slug: "family", library: "Family" };
const album: Destination = { ...library, album: { id: "ALBUM", title: "Party" } };
const client = createQueryClient();
const open = () => Request.all.filter((one) => !one.over);
const named = (name: string) => open().find((one) => one.file.name === name)!;
const add = (to: Destination, ...names: string[]) => act(() => upload(client, to, chosen(names.map((name) => new File([name], name)))));
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

let batches: Array<{ op_id: string; op: string; args: { album_id: string; assets: string[] } }>;
let batchStatus: number;
/** Whether the library shows a pair as one Live Photo. */
let live: boolean;

beforeEach(async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  Request.all = [];
  batches = [];
  batchStatus = 200;
  live = true;
  vi.stubGlobal("XMLHttpRequest", Request);
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (url.endsWith("/batch")) {
        const body = JSON.parse(String(init?.body));
        batches.push(body);
        return new Response(JSON.stringify(batchStatus === 200 ? { op_id: body.op_id, duplicate: false, left_out: [] } : { error: "no such album" }), { status: batchStatus });
      }
      const id = /\/assets\/(.+)$/.exec(url)?.[1];
      if (id !== undefined) return new Response(JSON.stringify({ id, version: "v", thumb: true, mime: "image/jpeg", name: `${id}.jpg`, live_video: live }));
      return new Response("{}", { status: 404 });
    }),
  );
  act(() => uploadsFor("ANNA"));
  const router = createRouter({ routeTree: createRootRoute({ component: UploadPanel }), history: createMemoryHistory() });
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  await wait(0);
});

afterEach(() => {
  act(() => {
    forget();
    uploadsFor(null);
  });
  client.clear();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const heading = () => screen.getByRole("heading").textContent;

describe("uploading", () => {
  it("sends a file whole, with its name and the page's header, and asks for no resumption", async () => {
    await add(library, "søndag 1.jpg");
    expect(open()[0]!.url).toBe("/api/v1/libraries/family/uploads");
    expect(open()[0]!.headers).toEqual({ "X-Fotela-Request": "1", "Fotela-Name": "s%C3%B8ndag%201.jpg" });
  });

  it("sends three at a time, and the next when one has its answer", async () => {
    await add(library, "1.jpg", "2.jpg", "3.jpg", "4.jpg", "5.jpg");
    expect(open()).toHaveLength(AT_ONCE);
    expect(heading()).toBe("Uploading 1 of 5");
    await named("1.jpg").added("A1");
    expect(open().map((one) => one.file.name)).toEqual(["2.jpg", "3.jpg", "4.jpg"]);
    expect(heading()).toBe("Uploading 2 of 5");
  });

  it("accounts for every file at the end: added, there before, and not added with its name and why", async () => {
    await add(library, "new.jpg", "old.jpg", "notes.txt", "broken.jpg");
    await named("new.jpg").added("NEW");
    await named("old.jpg").there("OLD");
    await named("broken.jpg").answer(422, { "Fotela-Outcome": "skipped" }, { error: "empty file", code: "skipped" });
    expect(Request.all.map((one) => one.file.name)).not.toContain("notes.txt");
    expect(heading()).toBe("1 added to Family");
    expect(screen.getByText(t("upload.alreadyMore", { count: 1 }))).toBeTruthy();
    expect(screen.getByText(t("upload.notAdded", { count: 2 }))).toBeTruthy();
    expect(screen.getByText("notes.txt").parentElement!.textContent).toContain(t("upload.why.notMedia"));
    expect(screen.getByText("broken.jpg").parentElement!.textContent).toContain(t("upload.why.empty"));
    // Neither goes better another time.
    expect(screen.queryByRole("button", { name: t("upload.tryAgain") })).toBeNull();
  });

  it("puts what came in, and what was there before, in the album it was uploaded to", async () => {
    await add(album, "new.jpg", "old.jpg");
    await named("new.jpg").added("NEW");
    expect(batches).toEqual([]);
    await named("old.jpg").there("OLD");
    expect(batches.map((one) => [one.op, one.args])).toEqual([["album.add", { album_id: "ALBUM", assets: ["NEW", "OLD"] }]]);
    expect(heading()).toBe("1 added to Party");
  });

  it("says when the album did not take them, and tries that again as the same operation", async () => {
    batchStatus = 400;
    await add(album, "new.jpg");
    await named("new.jpg").added("NEW");
    expect(screen.getByText(t("upload.notInAlbum", { name: "Party" }))).toBeTruthy();
    batchStatus = 200;
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("button", { name: t("upload.tryAgain") }));
    await wait(0);
    expect(batches).toHaveLength(2);
    expect(batches[1]!.op_id).toBe(batches[0]!.op_id);
    expect(Request.all).toHaveLength(1);
    expect(screen.queryByText(t("upload.notInAlbum", { name: "Party" }))).toBeNull();
  });

  it("sends a Live Photo as two halves of one group, and counts one", async () => {
    await add(album, "IMG_1.HEIC", "IMG_1.MOV");
    const picture = open()[0]!;
    expect(open()).toHaveLength(1);
    expect(picture.file.name).toBe("IMG_1.HEIC");
    await picture.answer(201, { "Fotela-Outcome": "held" });
    const video = open()[0]!;
    expect(video.headers["Fotela-Group"]).toBe(picture.headers["Fotela-Group"]);
    expect(video.headers["Fotela-Parts"]).toBe("2");
    await video.added("LIVE");
    expect(heading()).toBe("1 added to Party");
    expect(batches[0]!.args.assets).toEqual(["LIVE"]);
  });

  it("finds the picture too when a pair of one name was not a Live Photo", async () => {
    live = false;
    await add(album, "IMG_1.JPG", "IMG_1.MOV");
    await open()[0]!.answer(201, { "Fotela-Outcome": "held" });
    await open()[0]!.added("VIDEO");
    const again = open()[0]!;
    expect(open()).toHaveLength(1);
    expect(again.file.name).toBe("IMG_1.JPG");
    expect(again.headers["Fotela-Group"]).toBeUndefined();
    await again.there("PICTURE");
    expect(heading()).toBe("2 added to Party");
    expect([...batches[0]!.args.assets].sort()).toEqual(["PICTURE", "VIDEO"]);
  });

  it("begins a pair again under a new key when an answer was lost, as the server may have had both halves", async () => {
    await add(library, "IMG_1.HEIC", "IMG_1.MOV");
    const first = open()[0]!;
    await first.lose();
    await wait(2000);
    const second = open()[0]!;
    expect(second.file.name).toBe("IMG_1.HEIC");
    expect(second.headers["Fotela-Group"]).not.toBe(first.headers["Fotela-Group"]);
    await second.answer(201, { "Fotela-Outcome": "held" });
    await open()[0]!.lose();
    await wait(5000);
    const third = open()[0]!;
    expect(third.file.name).toBe("IMG_1.HEIC");
    await third.answer(201, { "Fotela-Outcome": "held" });
    expect(open()[0]!.headers["Fotela-Group"]).toBe(third.headers["Fotela-Group"]);
    await open()[0]!.there("LIVE");
    expect(Request.all).toHaveLength(5);
    expect(screen.getByText(t("upload.already", { count: 1 }))).toBeTruthy();
  });

  it("keeps the half that arrived when the server is only busy", async () => {
    await add(library, "IMG_1.HEIC", "IMG_1.MOV");
    const picture = open()[0]!;
    await picture.answer(201, { "Fotela-Outcome": "held" });
    await open()[0]!.answer(503, { "Retry-After": "5" });
    await wait(5000);
    expect(open()[0]!.file.name).toBe("IMG_1.MOV");
    expect(open()[0]!.headers["Fotela-Group"]).toBe(picture.headers["Fotela-Group"]);
  });

  it("names the picture of a pair that was none, where the answer was about the video", async () => {
    live = false;
    await add(library, "IMG_1.JPG", "IMG_1.MOV");
    await open()[0]!.answer(201, { "Fotela-Outcome": "held" });
    await open()[0]!.added("VIDEO");
    await open()[0]!.answer(422, {}, { error: "not a photo or video" });
    expect(heading()).toBe("1 added to Family");
    expect(screen.getByText("IMG_1.JPG").parentElement!.textContent).toContain(t("upload.why.notMedia"));
  });

  it("sends the picture of a pair whose video is refused, and names the video", async () => {
    await add(library, "IMG_1.JPG", "IMG_1.MOV");
    await open()[0]!.answer(201, { "Fotela-Outcome": "held" });
    await open()[0]!.answer(422, {}, { error: "not a photo or video" });
    expect(open()[0]!.file.name).toBe("IMG_1.JPG");
    await open()[0]!.there("PICTURE");
    expect(screen.getByText("IMG_1.MOV")).toBeTruthy();
  });

  it("takes a proxy's 502 for no answer, and tries again", async () => {
    await add(library, "a.jpg");
    await open()[0]!.answer(502);
    await wait(2000);
    await open()[0]!.added("A");
    expect(heading()).toBe("1 added to Family");
  });

  it("sends a lost file again by itself, then offers Try again", async () => {
    await add(library, "a.jpg");
    for (const ms of [2000, 5000, 15_000]) {
      await open()[0]!.lose();
      expect(open()).toHaveLength(0);
      await wait(ms);
      expect(open()).toHaveLength(1);
    }
    await open()[0]!.lose();
    expect(heading()).toBe(t("upload.nothingAdded"));
    expect(screen.getByText("a.jpg").parentElement!.textContent).toContain(t("upload.why.lost"));
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("button", { name: t("upload.tryAgain") }));
    await open()[0]!.added("A");
    expect(heading()).toBe("1 added to Family");
  });

  it("waits as long as a busy server asks, and counts no failure", async () => {
    await add(library, "a.jpg");
    await open()[0]!.answer(503, { "Retry-After": "30" });
    await wait(29_000);
    expect(open()).toHaveLength(0);
    await wait(1000);
    await open()[0]!.added("A");
    expect(heading()).toBe("1 added to Family");
  });

  it("says why it waits when the server's storage is behind, and goes on by itself", async () => {
    await add(library, "a.jpg");
    await open()[0]!.answer(503, { "Retry-After": "30", "Fotela-Code": "storage_behind" });
    expect(heading()).toBe(t("upload.waitingForStorage"));
    expect(screen.getByText(t("upload.storageBehind"))).toBeTruthy();
    await wait(30_000);
    await open()[0]!.added("A");
    expect(heading()).toBe("1 added to Family");
    expect(screen.queryByText(t("upload.storageBehind"))).toBeNull();
  });

  it("sends nothing more to a server with no room", async () => {
    await add(library, "1.jpg", "2.jpg", "3.jpg", "4.jpg");
    await named("1.jpg").answer(507);
    expect(open().map((one) => one.file.name)).toEqual(["2.jpg", "3.jpg"]);
    expect(screen.getByText("1.jpg, 4.jpg").parentElement!.textContent).toContain(t("upload.why.full"));
  });

  it("waits for the same person to log in again, and goes on", async () => {
    await add(library, "1.jpg", "2.jpg");
    await named("1.jpg").answer(401);
    act(() => uploadsFor(null));
    expect(open()).toHaveLength(0);
    expect(heading()).toBe(t("upload.waitingForLogin"));
    act(() => uploadsFor("ANNA"));
    expect(open().map((one) => one.file.name)).toEqual(["1.jpg", "2.jpg"]);
  });

  it("puts in the album, after the next login, what came in before the session ended", async () => {
    await add(album, "1.jpg", "2.jpg");
    await named("1.jpg").added("A1");
    await named("2.jpg").answer(401);
    act(() => uploadsFor(null));
    await wait(20_000);
    expect(batches).toEqual([]);
    act(() => uploadsFor("ANNA"));
    await named("2.jpg").added("A2");
    expect(batches.flatMap((one) => one.args.assets)).toEqual(["A1", "A2"]);
  });

  it("sends nothing of one person's for another", async () => {
    await add(library, "1.jpg");
    act(() => uploadsFor(null));
    act(() => uploadsFor("BEN"));
    expect(open()).toHaveLength(0);
    expect(screen.queryByRole("region", { name: t("upload.region") })).toBeNull();
  });

  it("stops when asked, keeps what arrived, and can send the rest", async () => {
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    await add(library, "1.jpg", "2.jpg", "3.jpg", "4.jpg");
    await named("1.jpg").added("A1");
    await user.click(screen.getByRole("button", { name: t("upload.stop") }));
    await wait(0);
    expect(open()).toHaveLength(0);
    expect(heading()).toBe("1 added to Family");
    expect(screen.getByText(t("upload.notAdded", { count: 3 }))).toBeTruthy();
    await user.click(screen.getByRole("button", { name: t("upload.tryAgain") }));
    expect(open()).toHaveLength(3);
  });

  it("has the browser ask before the page is left, only while files are sent", async () => {
    const asks = () => {
      const event = new Event("beforeunload", { cancelable: true });
      window.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(asks()).toBe(false);
    await add(library, "1.jpg");
    expect(asks()).toBe(true);
    await named("1.jpg").added("A1");
    expect(asks()).toBe(false);
  });
});
