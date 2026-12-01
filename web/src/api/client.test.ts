import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, getJson, onLoggedOut, sendJson, useReachable } from "./client.ts";
import { bool, object } from "./shapes.ts";

const shape = object({ ok: bool });

function answer(status: number, body: unknown, headers: Record<string, string> = {}) {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  return new Response(status === 204 ? null : text, { status, statusText: "Text", headers });
}

function stub(...responses: (Response | Error)[]) {
  const fetchStub = vi.fn(async () => {
    const next = responses.shift();
    if (next instanceof Error) throw next;
    return next ?? answer(200, { ok: true });
  });
  vi.stubGlobal("fetch", fetchStub);
  return fetchStub;
}

async function failureOf(promise: Promise<unknown>): Promise<ApiError> {
  try {
    await promise;
  } catch (error) {
    return error as ApiError;
  }
  throw new Error("it did not fail");
}

afterEach(() => vi.unstubAllGlobals());

describe("requests", () => {
  it("a read asks for JSON and sends the cookie of this origin only", async () => {
    const fetchStub = stub(answer(200, { ok: true }));
    expect(await getJson("/api/x", shape)).toEqual({ ok: true });
    const [path, init] = fetchStub.mock.calls[0] as unknown as [string, RequestInit];
    expect(path).toBe("/api/x");
    expect(init.method).toBe("GET");
    expect(init.credentials).toBe("same-origin");
    expect(init.headers).toEqual({ accept: "application/json" });
    expect(init.body).toBeUndefined();
  });

  it("a change carries the JSON headers and always a JSON body", async () => {
    const fetchStub = stub(answer(200, { ok: true }), answer(200, { ok: true }));
    await sendJson("POST", "/api/x", { a: 1 }, shape);
    await sendJson("DELETE", "/api/x", {}, shape);
    const [, post] = fetchStub.mock.calls[0] as unknown as [string, RequestInit];
    const [, del] = fetchStub.mock.calls[1] as unknown as [string, RequestInit];
    expect(post.headers).toEqual({
      accept: "application/json",
      "content-type": "application/json",
      "X-Fotela-Request": "1",
    });
    expect(post.method).toBe("POST");
    expect(post.body).toBe('{"a":1}');
    expect(del.method).toBe("DELETE");
    expect(del.body).toBe("{}");
    expect(post.credentials).toBe("same-origin");
  });

  it("a 204 and a missing shape both resolve to null", async () => {
    stub(answer(204, ""), answer(200, { ok: true }));
    expect(await sendJson("DELETE", "/api/x", {}, shape)).toBeNull();
    expect(await sendJson("POST", "/api/x", {}, null)).toBeNull();
  });

  it("an answer nobody looks at is read to its end, or its request would stay open", async () => {
    const unread = answer(200, { ok: true });
    stub(unread);
    await sendJson("POST", "/api/x", {}, null);
    expect(unread.bodyUsed).toBe(true);
  });

  it("an error answer says what the server said", async () => {
    stub(answer(409, { error: "That login is taken" }));
    const error = await failureOf(getJson("/api/x", shape));
    expect(error).toBeInstanceOf(ApiError);
    expect(error.message).toBe("That login is taken");
    expect(error.kind).toBe("answer");
    expect(error.status).toBe(409);
    expect(error.loggedOut).toBe(false);
  });

  it("an error answer that is not JSON says its status and text", async () => {
    stub(answer(502, "<html>bad gateway</html>"));
    const error = await failureOf(getJson("/api/x", shape));
    expect(error.message).toBe("502 Text");
    expect(error.status).toBe(502);
  });

  it("Retry-After becomes a number of seconds, or null", async () => {
    stub(answer(429, { error: "slow" }, { "Retry-After": "12" }), answer(429, { error: "slow" }), answer(429, {}, { "Retry-After": "soon" }));
    expect((await failureOf(getJson("/api/x", shape))).retryAfter).toBe(12);
    expect((await failureOf(getJson("/api/x", shape))).retryAfter).toBeNull();
    expect((await failureOf(getJson("/api/x", shape))).retryAfter).toBeNull();
  });

  it("a fetch that rejects is a network error with status 0", async () => {
    stub(new TypeError("Failed to fetch"));
    const error = await failureOf(getJson("/api/x", shape));
    expect(error.kind).toBe("network");
    expect(error.status).toBe(0);
    expect(error.retryAfter).toBeNull();
  });

  it("an aborted request is rethrown as it is", async () => {
    const abort = new DOMException("aborted", "AbortError");
    stub(answer(200, { ok: true }), abort);
    const reachable = renderHook(() => useReachable());
    await getJson("/api/x", shape);
    const error = await failureOf(getJson("/api/x", shape));
    expect(error).toBe(abort);
    expect(reachable.result.current).toBe(true);
  });
});

describe("a 401", () => {
  it("logs out every listener before the promise rejects", async () => {
    stub(answer(401, { error: "Log in first" }));
    const order: string[] = [];
    const off = onLoggedOut(() => order.push("listener"));
    const second = vi.fn();
    const off2 = onLoggedOut(second);
    const error = await failureOf(getJson("/api/x", shape).finally(() => order.push("rejected")));
    expect(order).toEqual(["listener", "rejected"]);
    expect(second).toHaveBeenCalledOnce();
    expect(error.loggedOut).toBe(true);
    off();
    off2();
  });

  it("is a wrong password, not a logout, when it answers the login itself", async () => {
    stub(answer(401, { error: "Wrong login or password" }));
    const listener = vi.fn();
    const off = onLoggedOut(listener);
    const error = await failureOf(sendJson("POST", "/api/v1/session", { login: "a", password: "b" }, shape));
    expect(error.loggedOut).toBe(false);
    expect(error.message).toBe("Wrong login or password");
    expect(listener).not.toHaveBeenCalled();
    off();
  });

  it("is a logout when a change other than the login gets it", async () => {
    stub(answer(401, {}));
    const listener = vi.fn();
    const off = onLoggedOut(listener);
    const error = await failureOf(sendJson("DELETE", "/api/v1/session", {}, null));
    expect(error.loggedOut).toBe(true);
    expect(listener).toHaveBeenCalledOnce();
    off();
  });
});

describe("useReachable", () => {
  it("is false after a network error and true again after any answer", async () => {
    const { result } = renderHook(() => useReachable());
    expect(result.current).toBe(true);
    stub(new TypeError("down"), answer(500, { error: "broken" }));
    await act(async () => {
      await failureOf(getJson("/api/x", shape));
    });
    expect(result.current).toBe(false);
    await act(async () => {
      await failureOf(getJson("/api/x", shape));
    });
    expect(result.current).toBe(true);
  });
});
