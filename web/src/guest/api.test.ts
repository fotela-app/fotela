import { afterEach, describe, expect, it, vi } from "vitest";
import { enter, forgetQueue, send } from "./api";

type Sent = { method: string; url: string; headers: Record<string, string>; body: unknown };

class FakeRequest {
  static all: FakeRequest[] = [];
  upload: { onprogress: ((event: { lengthComputable: boolean; loaded: number; total: number }) => void) | null } = { onprogress: null };
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onabort: (() => void) | null = null;
  ontimeout: (() => void) | null = null;
  status = 201;
  responseText = '{"outcome":"imported"}';
  sent: Sent = { method: "", url: "", headers: {}, body: null };
  constructor() {
    FakeRequest.all.push(this);
  }
  open(method: string, url: string) {
    this.sent.method = method;
    this.sent.url = url;
  }
  setRequestHeader(name: string, value: string) {
    this.sent.headers[name] = value;
  }
  getResponseHeader() {
    return null;
  }
  send(body: unknown) {
    this.sent.body = body;
  }
}

afterEach(() => {
  FakeRequest.all = [];
  forgetQueue();
  vi.unstubAllGlobals();
});

describe("the guest's requests", () => {
  it("sends the token only in the X-Fotela-Link header", async () => {
    const calls: Array<{ url: string; init: RequestInit | undefined }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        calls.push({ url, init });
        return new Response(JSON.stringify({ album: "Lucy", guests_see: false, name: "Rose" }), { status: 200 });
      }),
    );
    await enter("fc1_secret", "Rose");
    expect(calls).toHaveLength(1);
    expect(calls[0]?.url).toBe("/c/guest");
    expect(calls[0]?.url).not.toContain("fc1_secret");
    expect((calls[0]!.init!.headers as Record<string, string>)["X-Fotela-Link"]).toBe("fc1_secret");
    // Without it the server refuses a change that has no session (not_from_page).
    expect((calls[0]!.init!.headers as Record<string, string>)["X-Fotela-Request"]).toBe("1");
    expect(calls[0]?.init?.body).toBe(JSON.stringify({ name: "Rose" }));
  });

  it("sends each file whole with its name and the guest's name percent-encoded", async () => {
    vi.stubGlobal("XMLHttpRequest", FakeRequest);
    const file = new File(["bytes"], "Åke's day.heic", { type: "image/heic" });
    const progress: number[] = [];
    const sending = send(file, "Zoë / Rose", (percent) => progress.push(percent));
    await vi.waitFor(() => expect(FakeRequest.all).toHaveLength(1));
    const request = FakeRequest.all[0]!;
    expect(request.sent.method).toBe("POST");
    expect(request.sent.url).toBe("/c/uploads");
    expect(request.sent.headers["Fotela-Name"]).toBe(encodeURIComponent("Åke's day.heic"));
    expect(request.sent.headers["Fotela-Guest-Name"]).toBe(encodeURIComponent("Zoë / Rose"));
    expect(request.sent.headers["Upload-Complete"]).toBe("?1");
    expect(request.sent.headers["X-Fotela-Request"]).toBe("1");
    expect(request.sent.body).toBe(file);
    request.upload.onprogress?.({ lengthComputable: true, loaded: 5, total: 10 });
    request.onload?.();
    expect(await sending).toEqual({ kind: "added" });
    expect(progress).toEqual([0, 50]);
  });

  it("sends three files at a time and the next when one ends", async () => {
    vi.stubGlobal("XMLHttpRequest", FakeRequest);
    const results = [1, 2, 3, 4].map((n) => send(new File(["x"], `f${n}.jpg`), "Rose", () => undefined));
    await vi.waitFor(() => expect(FakeRequest.all).toHaveLength(3));
    FakeRequest.all[0]!.onload?.();
    await vi.waitFor(() => expect(FakeRequest.all).toHaveLength(4));
    for (const request of FakeRequest.all.slice(1)) request.onload?.();
    await Promise.all(results);
  });
});
