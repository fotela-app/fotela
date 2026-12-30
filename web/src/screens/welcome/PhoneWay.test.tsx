import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { PhoneWay } from "./PhoneWay";

const DEVICES = "/api/v1/devices";
const MAKE = "/api/v1/devices/code";
const CANCEL = "/api/v1/devices/code/cancel";
const APPS = "https://fotela.app/apps";
const CODE = `pc1_${"1".padStart(64, "0")}`;
const NETWORK = "The phone has to be on the same network as the server now.";

type Device = { device_id: string; name: string; created: string; by?: string };

/** A server with one account, an administrator's, and its one live code. */
function serverWith({ origin = "https://photos.example.org", noAddress = false } = {}) {
  const calls: string[] = [];
  const server = {
    calls,
    devices: [] as Device[],
    live: null as string | null,
    /** A phone reads the live code. */
    phoneIn(name: string) {
      if (server.live === null) throw new Error("no code is live");
      server.live = null;
      server.devices.push({ device_id: `P${server.devices.length}`, name, created: "2026-12-21T10:00:00Z", by: "code" });
    },
    asked: (url: string) => calls.filter((call) => call === url),
  };
  const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      calls.push(url);
      if (url === DEVICES) return json({ devices: server.devices });
      if (url === MAKE) {
        if (noAddress) return json({ error: "phones cannot reach this server yet", code: "no_address" }, 409);
        server.live = CODE;
        return json({ code: CODE, origin, ends: new Date(Date.now() + 300_000).toISOString() }, 201);
      }
      if (url === CANCEL) {
        server.live = null;
        return new Response(null, { status: 204 });
      }
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role: "administrator" } });
      if (url === "/api/v1/libraries") return json({ libraries: [] });
      return json({ error: "unknown" }, 404);
    }),
  );
  return server;
}

/** Lets time pass, and what is drawn at the end of it ask for what it needs. */
const pass = async (ms = 20) => {
  for (const step of [ms, 20]) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(step);
    });
  }
};

async function open() {
  const onBack = vi.fn();
  const onDone = vi.fn();
  // The way to the address setting is a link, so the component is drawn inside a router of its own.
  const router = createRouter({
    routeTree: createRootRoute({ component: () => <PhoneWay onBack={onBack} onDone={onDone} /> }),
    history: createMemoryHistory({ initialEntries: ["/welcome"] }),
  });
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  await pass();
  return { onBack, onDone };
}

const press = async (name: string) => {
  fireEvent.click(screen.getByRole("button", { name }));
  await pass();
};
const codes = () => screen.queryAllByRole("img");
const heading = () => screen.getByRole("heading", { level: 1 });
const href = (name: string) => screen.getByRole("link", { name }).getAttribute("href");
const phone = () => vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(pointer: coarse) and (max-width: 599px)", media: query }));

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query }));
});

afterEach(async () => {
  // While the fake server is still there: a part left open sends its cancel.
  cleanup();
  await pass();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("from your phone", () => {
  it("asks for no code before the person says they have the app", async () => {
    const server = serverWith();
    await open();
    await pass(10_000);
    expect(heading().textContent).toBe("Get the app");
    expect(document.activeElement).toBe(heading());
    expect(server.asked(MAKE)).toHaveLength(0);
    await press("I have the app");
    expect(server.asked(MAKE)).toHaveLength(1);
  });

  it("shows one QR code at a time, and asks nothing of fotela.app", async () => {
    const server = serverWith();
    await open();
    expect(codes().map((code) => code.getAttribute("aria-label"))).toEqual(["QR code to the page with the fotela apps"]);
    await press("I have the app");
    expect(codes().map((code) => code.getAttribute("aria-label"))).toEqual(["QR code to log the fotela app in"]);
    expect(server.calls.filter((url) => url.includes("fotela.app"))).toHaveLength(0);
  });

  it("ends the code when the person goes back", async () => {
    const server = serverWith();
    const { onBack } = await open();
    await press("I have the app");
    expect(server.live).toBe(CODE);
    await press("Back");
    expect(server.asked(CANCEL)).toHaveLength(1);
    expect(server.live).toBeNull();
    expect(heading().textContent).toBe("Get the app");
    expect(onBack).not.toHaveBeenCalled();
    await press("Back");
    expect(onBack).toHaveBeenCalledOnce();
  });

  it("names the phone that comes in, in a heading that has the focus, and goes on", async () => {
    const server = serverWith();
    const { onDone } = await open();
    await press("I have the app");
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    expect(heading().textContent).toBe("Anna's iPhone is logged in.");
    expect(document.activeElement).toBe(heading());
    expect(codes()).toHaveLength(0);
    await press("Continue");
    expect(onDone).toHaveBeenCalledOnce();
  });

  it("says that a server phones cannot reach has no address, and leads to Administration", async () => {
    serverWith({ noAddress: true });
    await open();
    await press("I have the app");
    expect(screen.getByRole("alert").textContent).toBe("Phones cannot reach this server yet: it has no address other than this computer's own.");
    expect(href("Set an address in Administration")).toBe("/admin/address");
    expect(codes()).toHaveLength(0);
  });

  it("offers links on a phone, and no QR code in any part", async () => {
    phone();
    const server = serverWith();
    await open();
    expect(codes()).toHaveLength(0);
    expect(href("Get the fotela app")).toBe(APPS);
    await press("I have it: log in to the app");
    expect(codes()).toHaveLength(0);
    expect(href("Log in to the app")?.startsWith("fotela://phone#")).toBe(true);
    server.phoneIn("This phone");
    await pass(2_000);
    expect(heading().textContent).toBe("This phone is logged in.");
    expect(codes()).toHaveLength(0);
  });

  it.each([
    ["http://192.168.1.20:8470", true],
    ["http://10.0.0.5:8470", true],
    ["http://172.31.0.2:8470", true],
    ["http://tower.local:8470", true],
    ["http://172.32.0.2:8470", false],
    ["https://photos.example.org", false],
    ["https://10.example.org", false],
  ])("says for %s whether the phone has to be on the same network", async (origin, said) => {
    serverWith({ origin });
    await open();
    await press("I have the app");
    expect(screen.queryByText(NETWORK) !== null).toBe(said);
  });
});
