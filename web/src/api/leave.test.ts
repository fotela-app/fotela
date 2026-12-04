import { afterEach, describe, expect, it, vi } from "vitest";
import { getJson, leaveFor, sendJson } from "./client.ts";
import { object } from "./shapes.ts";

afterEach(() => vi.unstubAllGlobals());

// A file of its own: leaving cannot be undone in the module, as in the page.
describe("leaving for another origin", () => {
  it("goes there and sends nothing more to this origin", async () => {
    const fetchStub = vi.fn(async () => new Response("{}"));
    vi.stubGlobal("fetch", fetchStub);
    const assign = vi.spyOn(window.location, "assign").mockImplementation(() => {});
    leaveFor("http://127.0.0.1:8471/settings/server");
    expect(assign).toHaveBeenCalledWith("http://127.0.0.1:8471/settings/server");
    let settled = false;
    void getJson("/api/admin/jobs", object({})).finally(() => (settled = true));
    void sendJson("POST", "/api/admin/verify", { full: false }, null).finally(() => (settled = true));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(fetchStub).not.toHaveBeenCalled();
    expect(settled).toBe(false);
  });
});
