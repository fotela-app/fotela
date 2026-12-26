import { describe, expect, it } from "vitest";
import { LOGGED_OUT, makeLeaving, makeRecorder } from "./browser.ts";
import { makeReport, NotTested } from "./report.ts";
import { announcementReader } from "./server.ts";

const announcement = '{\n  "listen": "127.0.0.1:41999",\n  "url": "http://127.0.0.1:41999"\n}\n';

describe("the server's announcement", () => {
  it("is understood however the chunks split it", () => {
    for (let cut = 1; cut < announcement.length; cut++) {
      const reader = announcementReader();
      const first = reader.push(announcement.slice(0, cut));
      const second = reader.push(announcement.slice(cut));
      expect(first ?? second).toEqual({ url: "http://127.0.0.1:41999" });
    }
  });

  it("is not complete before its closing line has come", () => {
    const reader = announcementReader();
    expect(reader.push('{\n  "url": "http://127.0.0.1:1"')).toBeNull();
    expect(reader.push("\n}")).toEqual({ url: "http://127.0.0.1:1" });
  });

  it("is refused when it holds no url", () => {
    expect(() => announcementReader().push('{\n  "listen": "x"\n}\n')).toThrow(/no url/);
  });
});

describe("the report", () => {
  it("exits 0 when every check passed and 1 when one failed, and runs the checks after a failure", async () => {
    const lines: string[] = [];
    const report = makeReport((line) => lines.push(line));
    await report.check("fine", () => undefined);
    expect(report.exitCode()).toBe(0);
    await report.check("broken", () => {
      throw new Error("because");
    });
    const after = await report.check("still runs", async () => undefined);
    expect(after).toBe(true);
    expect(report.exitCode()).toBe(1);
    expect(report.failures()).toEqual(["broken"]);
    expect(lines.some((l) => l.startsWith("FAILED") && l.includes("because"))).toBe(true);
    expect(lines.filter((l) => l.startsWith("ok")).length).toBe(2);
  });

  it("says that a check was not tested, which is no failure and no ok", async () => {
    const lines: string[] = [];
    const report = makeReport((line) => lines.push(line));
    await report.check("backup", () => {
      throw new NotTested("no restic");
    });
    expect(lines).toEqual(["NOT TESTED  backup: no restic"]);
    expect(report.exitCode()).toBe(0);
  });

  it("prints what was exercised as it is given", () => {
    const lines: string[] = [];
    makeReport((line) => lines.push(line)).exercised("H.264 plays in this browser: yes");
    expect(lines).toEqual(["tested  H.264 plays in this browser: yes"]);
  });
});

describe("what a page records", () => {
  const origin = "http://127.0.0.1:9000";

  it("lists console errors, page errors, violations, other origins and failed requests", () => {
    const recorder = makeRecorder(origin);
    recorder.console("log", "fine");
    recorder.console("error", "bad");
    recorder.console("warning", "careful");
    recorder.pageError("thrown");
    recorder.violation("img-src blocked https://x");
    recorder.request(`${origin}/app.js`);
    recorder.request("data:image/png;base64,AA");
    recorder.request("https://fonts.example/a.css");
    recorder.failed(`${origin}/t/x/256`, "net::ERR_FAILED");
    expect(recorder.unexpected()).toEqual([
      "console error: bad",
      "console warning: careful",
      "page error: thrown",
      "policy violation: img-src blocked https://x",
      "request elsewhere: https://fonts.example/a.css",
      "failed request: /t/x/256: net::ERR_FAILED",
    ]);
  });

  it("lets an allowed answer through, and its console line, and nothing else", () => {
    const recorder = makeRecorder(origin);
    recorder.response(`${origin}/api/v1/session`, 401);
    recorder.console("error", "Failed to load resource: the server responded with a status of 401 (Unauthorized)", `${origin}/api/v1/session`);
    recorder.response(`${origin}/t/abc/256`, 404);
    recorder.response(`${origin}/api/v1/libraries`, 401);
    recorder.response(`${origin}/ok`, 200);
    const left = recorder.unexpected([
      { path: /^\/api\/v1\/session$/, status: 401 },
      { path: /^\/t\//, status: 404 },
    ]);
    expect(left).toEqual(["bad answer: 401 /api/v1/libraries"]);
  });

  it("lets a request the page gave up through only where that is allowed", () => {
    const recorder = makeRecorder(origin);
    recorder.failed(`${origin}/o/abc`, "net::ERR_ABORTED");
    recorder.failed(`${origin}/t/abc/256`, "net::ERR_ABORTED");
    recorder.failed(`${origin}/o/def`, "net::ERR_FAILED");
    expect(recorder.unexpected([{ path: /^\/o\//, status: "aborted" }])).toEqual([
      "failed request: /t/abc/256: net::ERR_ABORTED",
      "failed request: /o/def: net::ERR_FAILED",
    ]);
  });

  it("tells a request dropped by leaving the page from one the page gave up while it stayed", () => {
    const leaving = makeLeaving<{ name: string }>();
    const request = (name: string) => ({ name });
    const [first, before, done, next] = [request("first"), request("before"), request("done"), request("next")];
    const [between, after, file, beside] = [request("between"), request("after"), request("file"), request("beside")];
    leaving.asked(first, true);
    leaving.arrived();
    leaving.finished(first);
    leaving.asked(before, false);
    leaving.asked(done, false);
    expect(leaving.dropped(done)).toBe(false);
    leaving.asked(next, true);
    leaving.asked(between, false);
    leaving.arrived();
    leaving.asked(after, false);
    expect([before, between, after].map((one) => leaving.dropped(one))).toEqual([true, true, false]);
    // A download is asked for as a document and then is none: the page stays.
    leaving.asked(file, true);
    expect(leaving.dropped(file)).toBe(false);
    leaving.asked(beside, false);
    expect(leaving.dropped(beside)).toBe(false);
  });

  it("lets through, on every page, the 404 that says a library has no faces for this account, and its console line", () => {
    const recorder = makeRecorder(origin);
    recorder.response(`${origin}/api/v1/libraries/family/faces`, 404);
    recorder.console("error", "Failed to load resource: the server responded with a status of 404 (Not Found)", `${origin}/api/v1/libraries/family/faces`);
    recorder.response(`${origin}/api/v1/libraries/family/faces`, 500);
    recorder.response(`${origin}/api/v1/libraries/family/faces/queue`, 404);
    expect(recorder.unexpected()).toEqual(["bad answer: 500 /api/v1/libraries/family/faces", "bad answer: 404 /api/v1/libraries/family/faces/queue"]);
  });

  it("lets the 401s of a screen whose session ended through only with the list for it, the faces of a library among them", () => {
    const recorder = makeRecorder(origin);
    for (const path of ["/api/v1/libraries", "/api/v1/shared", "/api/v1/libraries/family/months/2025-07", "/api/libraries/family/time-zone", "/api/v1/libraries/family/faces"]) {
      recorder.response(`${origin}${path}`, 401);
      recorder.console("error", "Failed to load resource: the server responded with a status of 401 (Unauthorized)", `${origin}${path}`);
    }
    expect(recorder.unexpected()).toContain("bad answer: 401 /api/v1/libraries/family/faces");
    expect(recorder.unexpected(LOGGED_OUT)).toEqual([]);
    recorder.response(`${origin}/api/v1/libraries/family/faces/queue`, 401);
    expect(recorder.unexpected(LOGGED_OUT)).toEqual(["bad answer: 401 /api/v1/libraries/family/faces/queue"]);
  });

  it("lets a person go to the one other origin that is allowed", () => {
    const recorder = makeRecorder(origin);
    recorder.request("http://localhost:9001/authorize?state=1");
    recorder.request("http://localhost:9002/authorize");
    expect(recorder.unexpected([{ elsewhere: "http://localhost:9001" }])).toEqual(["request elsewhere: http://localhost:9002/authorize"]);
  });

  it("does not let a path through with another status", () => {
    const recorder = makeRecorder(origin);
    recorder.response(`${origin}/t/abc/256`, 500);
    expect(recorder.unexpected([{ path: /^\/t\//, status: 404 }])).toEqual(["bad answer: 500 /t/abc/256"]);
  });
});
