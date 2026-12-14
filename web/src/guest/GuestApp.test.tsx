import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetQueue, forgetToken } from "./api";
import { GuestApp } from "./GuestApp";

const TOKEN = `fc1_${"ab".repeat(32)}`;

class FakeRequest {
  static all: FakeRequest[] = [];
  upload: { onprogress: ((event: { lengthComputable: boolean; loaded: number; total: number }) => void) | null } = { onprogress: null };
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onabort: (() => void) | null = null;
  ontimeout: (() => void) | null = null;
  status = 0;
  responseText = "";
  headers: Record<string, string> = {};
  url = "";
  file: File | null = null;
  retry: string | null = null;
  constructor() {
    FakeRequest.all.push(this);
  }
  open(_method: string, url: string) {
    this.url = url;
  }
  setRequestHeader(name: string, value: string) {
    this.headers[name] = value;
  }
  getResponseHeader(name: string) {
    return name === "Retry-After" ? this.retry : null;
  }
  send(body: File) {
    this.file = body;
  }
  abort() {
    this.onabort?.();
  }
  answer(status: number, body: unknown, retry: string | null = null) {
    this.status = status;
    this.responseText = JSON.stringify(body);
    this.retry = retry;
    act(() => this.onload?.());
  }
}

type Answers = { mine: unknown[]; album: unknown[] | null };
let requested: string[];
let answers: Answers;
let enterAnswer: () => Response;

const json = (status: number, body: unknown, code?: string) =>
  new Response(JSON.stringify(code === undefined ? body : { error: "x", code }), { status });

beforeEach(() => {
  requested = [];
  answers = { mine: [], album: null };
  enterAnswer = () => json(200, { album: "Lucy's 12th birthday", guests_see: false, name: "Rose" });
  vi.stubGlobal("XMLHttpRequest", FakeRequest);
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      requested.push(url);
      if (url === "/c/guest") return enterAnswer();
      if (url === "/c/mine") return json(200, answers.mine);
      if (url === "/c/album") return answers.album === null ? json(404, {}, "missing") : json(200, answers.album);
      return json(404, {});
    }),
  );
});

afterEach(() => {
  cleanup();
  forgetToken();
  FakeRequest.all = [];
  forgetQueue();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  window.sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});

async function enterAs(name = "Rose") {
  window.history.replaceState(null, "", `/c#${TOKEN}`);
  render(<GuestApp />);
  fireEvent.change(await screen.findByLabelText("Your name"), { target: { value: name } });
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await screen.findByRole("heading", { name: "Lucy's 12th birthday" });
}

async function choose(...names: string[]) {
  const files = names.map((name) => new File(["x"], name, { type: "image/jpeg" }));
  fireEvent.change(screen.getByTestId("picker"), { target: { files } });
  await waitFor(() => expect(FakeRequest.all).toHaveLength(names.length));
}

function rowOf(name: string): HTMLElement {
  return screen.getByText(name).closest("li") as HTMLElement;
}

describe("the guests' page", () => {
  it("takes the token from the address and clears it before anything is sent", async () => {
    window.history.replaceState(null, "", `/c#${TOKEN}`);
    render(<GuestApp />);
    await screen.findByLabelText("Your name");
    expect(window.location.hash).toBe("");
    expect(window.location.href).not.toContain(TOKEN);
    expect(requested).toEqual([]);
    fireEvent.change(screen.getByLabelText("Your name"), { target: { value: "Rose" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await screen.findByRole("heading", { name: "Lucy's 12th birthday" });
    expect(requested.every((url) => !url.includes(TOKEN))).toBe(true);
    expect(JSON.stringify(Object.entries(window.sessionStorage))).not.toContain(TOKEN);
  });

  it("asks for a name, then shows the album's name", async () => {
    window.history.replaceState(null, "", `/c#${TOKEN}`);
    render(<GuestApp />);
    expect(await screen.findByRole("heading", { name: "Add your photos" })).toBeTruthy();
    expect(screen.getByText("So they know whose photos these are.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Your name"), { target: { value: "Rose" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("heading", { name: "Lucy's 12th birthday" })).toBeTruthy();
    expect(window.sessionStorage.getItem("fotela-guest-name")).toBe("Rose");
    expect(screen.getByText(/go straight to this family's own server/)).toBeTruthy();
  });

  it("shows a file added, with what was added below", async () => {
    await enterAs();
    const files = ["IMG_1.jpg", "IMG_0a.jpg", "IMG_0b.jpg", "IMG_0c.jpg"].map((n) => new File(["x"], n));
    fireEvent.change(screen.getByTestId("picker"), { target: { files } });
    await waitFor(() => expect(FakeRequest.all).toHaveLength(3));
    expect(within(rowOf("IMG_0c.jpg")).getByText("Waiting")).toBeTruthy();
    FakeRequest.all[0]!.upload.onprogress?.({ lengthComputable: true, loaded: 62, total: 100 });
    await screen.findByText("Sending 62%");
    expect(screen.getByRole("progressbar", { name: "Sending IMG_1.jpg" }).getAttribute("aria-valuenow")).toBe("62");
    expect(FakeRequest.all[0]!.headers["Fotela-Name"]).toBe("IMG_1.jpg");
    answers.mine = [{ id: "a1", version: "v1", waiting: false }];
    FakeRequest.all[0]!.answer(201, { outcome: "imported" });
    expect(await within(rowOf("IMG_1.jpg")).findByText("Added")).toBeTruthy();
    await waitFor(() => expect(document.querySelector('img[src^="/c/t/a1/256"]')).not.toBeNull());
  });

  it("shows a file sent through a link that reviews as waiting to be looked at", async () => {
    await enterAs();
    await choose("IMG_2.jpg");
    answers.mine = [{ id: "a2", waiting: true }];
    FakeRequest.all[0]!.answer(201, { outcome: "imported" });
    expect(await within(rowOf("IMG_2.jpg")).findByText("Sent · waiting to be looked at")).toBeTruthy();
    expect(await screen.findByText("Waiting to be looked at")).toBeTruthy();
  });

  it("shows a file the library already has", async () => {
    await enterAs();
    await choose("IMG_3.jpg");
    FakeRequest.all[0]!.answer(200, { outcome: "duplicate" });
    expect(await within(rowOf("IMG_3.jpg")).findByText("Already there")).toBeTruthy();
  });

  it("shows a file the library had in the trash or waiting as already there, not as sent", async () => {
    await enterAs();
    await choose("IMG_4.jpg");
    answers.mine = [{ id: "a4", waiting: true }];
    FakeRequest.all[0]!.answer(200, { outcome: "already_there" });
    expect(await within(rowOf("IMG_4.jpg")).findByText("Already there")).toBeTruthy();
  });

  it("shows a kind of file that is not taken", async () => {
    await enterAs();
    await choose("notes.txt");
    FakeRequest.all[0]!.answer(415, { error: "x", code: "unsupported" });
    expect(await within(rowOf("notes.txt")).findByText("This kind of file is not taken.")).toBeTruthy();
  });

  it("shows a link that has taken all it can", async () => {
    await enterAs();
    await choose("IMG_4.jpg");
    FakeRequest.all[0]!.answer(403, { error: "x", code: "link_full" });
    expect(await within(rowOf("IMG_4.jpg")).findByText("This link has taken all it can.")).toBeTruthy();
  });

  it("shows a server with no room", async () => {
    await enterAs();
    await choose("IMG_5.jpg");
    FakeRequest.all[0]!.answer(507, { error: "x", code: "no_room" });
    expect(await within(rowOf("IMG_5.jpg")).findByText("The server has no room for more.")).toBeTruthy();
  });

  it("says a slowed file will try again, and sends it again after Retry-After", async () => {
    await enterAs();
    await choose("IMG_6.jpg");
    FakeRequest.all[0]!.answer(429, { error: "x", code: "slow" }, "0");
    expect(await within(rowOf("IMG_6.jpg")).findByText("Too many at once; it will try again.")).toBeTruthy();
    await waitFor(() => expect(FakeRequest.all).toHaveLength(2));
    FakeRequest.all[1]!.answer(201, { outcome: "imported" });
    expect(await within(rowOf("IMG_6.jpg")).findByText("Added")).toBeTruthy();
  });

  it("shows a dropped connection and sends the file again on Try again", async () => {
    await enterAs();
    await choose("IMG_7.jpg");
    act(() => FakeRequest.all[0]!.onerror?.());
    expect(await within(rowOf("IMG_7.jpg")).findByText("The connection dropped.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(FakeRequest.all).toHaveLength(2));
    FakeRequest.all[1]!.answer(201, { outcome: "imported" });
    expect(await within(rowOf("IMG_7.jpg")).findByText("Added")).toBeTruthy();
  });

  it("shows the link off, ended and gone screens", async () => {
    for (const [answer, heading, text] of [
      [() => json(403, {}, "link_off"), "This album is not taking photos now", "The link was switched off. What you already sent is safe."],
      [() => json(403, {}, "link_ended"), "This album is not taking photos now", "The link has ended. What you already sent is safe."],
      [() => json(404, {}, "missing"), "This link doesn't work", "It may have been removed. Ask for a new link."],
    ] as const) {
      enterAnswer = answer;
      window.history.replaceState(null, "", `/c#${TOKEN}`);
      forgetToken();
      render(<GuestApp />);
      fireEvent.change(await screen.findByLabelText("Your name"), { target: { value: "Rose" } });
      fireEvent.click(screen.getByRole("button", { name: "Continue" }));
      expect(await screen.findByRole("heading", { name: heading })).toBeTruthy();
      expect(screen.getByText(text)).toBeTruthy();
      expect(screen.getByText("Nothing on this page was sent anywhere.")).toBeTruthy();
      cleanup();
    }
  });

  it("shows the gone screen when the link was removed while a file was sent", async () => {
    await enterAs();
    await choose("IMG_8.jpg");
    FakeRequest.all[0]!.answer(403, { error: "x", code: "link_gone" });
    expect(await screen.findByRole("heading", { name: "This link doesn't work" })).toBeTruthy();
    expect(screen.queryByText("Nothing on this page was sent anywhere.")).toBeNull();
  });

  it("asks to open the link again after a reload without the cookie", async () => {
    window.sessionStorage.setItem("fotela-guest-name", "Rose");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => json(401, {}, "no_guest")),
    );
    render(<GuestApp />);
    expect(await screen.findByRole("heading", { name: "Open the link again" })).toBeTruthy();
    expect(screen.getByText(/Open the link you were sent again/)).toBeTruthy();
  });

  it("sends nothing more once the link is switched off while files are being sent", async () => {
    await enterAs();
    const files = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"].map((n) => new File(["x"], n));
    fireEvent.change(screen.getByTestId("picker"), { target: { files } });
    await waitFor(() => expect(FakeRequest.all).toHaveLength(3));
    FakeRequest.all[0]!.answer(403, { error: "x", code: "link_off" });
    expect(await screen.findByRole("heading", { name: "This album is not taking photos now" })).toBeTruthy();
    await new Promise((go) => setTimeout(go, 50));
    expect(FakeRequest.all).toHaveLength(3);
  });

  it("shows that the link was switched off after a reload, without saying nothing was sent", async () => {
    window.sessionStorage.setItem("fotela-guest-name", "Rose");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => json(403, {}, "link_off")),
    );
    render(<GuestApp />);
    expect(await screen.findByRole("heading", { name: "This album is not taking photos now" })).toBeTruthy();
    expect(screen.queryByText("Nothing on this page was sent anywhere.")).toBeNull();
  });

  it("goes on as the same guest after a reload with the cookie", async () => {
    window.sessionStorage.setItem("fotela-guest-name", "Rose");
    render(<GuestApp />);
    expect(await screen.findByRole("button", { name: "Choose photos and videos" })).toBeTruthy();
  });

  it("shows the album when guests may see it", async () => {
    enterAnswer = () => json(200, { album: "Lucy's 12th birthday", guests_see: true, name: "Rose" });
    answers.album = [{ id: "z9", version: "v9" }];
    await enterAs();
    expect(await screen.findByRole("heading", { name: "The album" })).toBeTruthy();
    await waitFor(() => expect(document.querySelector('img[src^="/c/t/z9/256"]')).not.toBeNull());
  });

  it("does not show the album when guests may not see it", async () => {
    await enterAs();
    expect(screen.queryByRole("heading", { name: "The album" })).toBeNull();
    expect(requested).not.toContain("/c/album");
  });
});
