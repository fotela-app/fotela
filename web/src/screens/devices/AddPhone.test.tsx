import { type QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { Account } from "../Account";

const DEVICES = "/api/v1/devices";
const MAKE = "/api/v1/devices/code";
const CANCEL = "/api/v1/devices/code/cancel";
// Not the page's own address, as when the page is open on the server's own computer.
const ORIGIN = "https://photos.example";
const codeOf = (n: number) => `pc1_${String(n).padStart(64, "0")}`;

type Device = { device_id: string; name: string; created: string; by?: string };
const ipad: Device = { device_id: "D1", name: "Anna's iPad", created: "2026-11-21T10:00:00Z", by: "code" };

/** A server with one account: its devices, and its one live code, which a new one replaces and a cancel ends. */
function serverWith(devices: Device[], { role = "administrator", life = 300_000, outside = false } = {}) {
  const calls: { method: string; url: string; keepalive: boolean }[] = [];
  const server = {
    calls,
    devices: [...devices],
    live: null as string | null,
    made: 0,
    /** What a route answers instead of its own answer, once each. */
    instead: new Map<string, () => Response>(),
    /** The request is on its way until this resolves. */
    arrives: new Map<string, Promise<void>>(),
    /** The server has done what it was asked, and the answer is on its way until this resolves. */
    answers: new Map<string, Promise<void>>(),
    /** A phone reads the live code. */
    phoneIn(name: string) {
      if (server.live === null) throw new Error("no code is live");
      server.live = null;
      server.devices.push({ device_id: `P${server.devices.length}`, name, created: "2026-12-21T10:00:00Z", by: "code" });
    },
    asked: (url: string) => calls.filter((call) => call.url === url),
  };
  const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
  const answer = (method: string, url: string): Response => {
    const other = server.instead.get(url);
    if (other !== undefined) {
      server.instead.delete(url);
      return other();
    }
    if (url === DEVICES && method === "GET") return json({ devices: server.devices });
    if (url === MAKE) {
      server.made += 1;
      server.live = codeOf(server.made);
      return json({ code: server.live, origin: ORIGIN, ends: new Date(Date.now() + life).toISOString() }, 201);
    }
    if (url === CANCEL) {
      server.live = null;
      return new Response(null, { status: 204 });
    }
    if (url.startsWith(`${DEVICES}/`) && method === "DELETE") {
      server.devices = server.devices.filter((device) => !url.endsWith(`/${device.device_id}`));
      return new Response(null, { status: 204 });
    }
    if (url === "/api/v1/session")
      return json({
        setup: false,
        no_login: false,
        account: { account_id: "A1", login: "anna", name: "Anna", role, ...(outside ? { outside } : {}) },
        ...(outside ? { sign_in: { name: "Example sign-in" } } : {}),
      });
    if (url === "/api/v1/libraries") return json({ libraries: [] });
    return json({ error: "unknown" }, 404);
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, keepalive: init.keepalive === true });
      await server.arrives.get(url);
      const answered = answer(init.method ?? "GET", url);
      await server.answers.get(url);
      return answered;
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

async function open({ client = createQueryClient(), strict = false }: { client?: QueryClient; strict?: boolean } = {}) {
  // The way to the address setting is a link, so the screen is drawn inside a router of its own.
  const router = createRouter({
    routeTree: createRootRoute({ component: Account }),
    history: createMemoryHistory({ initialEntries: ["/settings/account"] }),
  });
  const page = (
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>
  );
  const view = render(strict ? <StrictMode>{page}</StrictMode> : page);
  await pass();
  return view;
}

const button = (name: string) => screen.getByRole("button", { name });
const press = async (name: string) => {
  fireEvent.click(button(name));
  await pass();
};
const panel = () => screen.queryByRole("region", { name: "Add a phone" });
const link = () => screen.getByRole("link", { name: "Open in fotela on this phone" }).getAttribute("href");

function deferred() {
  let resolve = () => {};
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(async () => {
  // While the fake server is still there: a panel left open sends its cancel.
  cleanup();
  await pass();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
});

describe("adding a phone", () => {
  it("asks for no code until the person asks", async () => {
    const server = serverWith([ipad]);
    await open();
    expect(button("Add a phone")).toBeTruthy();
    expect(panel()).toBeNull();
    expect(server.made).toBe(0);
  });

  it("shows the code as a QR code and a link, both with the address the server chose", async () => {
    serverWith([ipad]);
    await open();
    await press("Add a phone");
    expect(within(panel()!).getByRole("img", { name: "QR code to log the fotela app in" })).toBeTruthy();
    expect(link()).toBe(`fotela://phone#o=https%3A%2F%2Fphotos.example&c=${codeOf(1)}`);
    expect(panel()!.textContent).toContain("The phone will use https://photos.example");
    expect(panel()!.textContent).toContain("In the fotela app, tap Scan a code on the login screen and point the phone here.");
  });

  it("counts down the time the code has left", async () => {
    serverWith([ipad]);
    await open();
    await press("Add a phone");
    expect(screen.getByText("Works once. Ends in 5:00.")).toBeTruthy();
    await pass(28_000);
    expect(screen.getByText("Works once. Ends in 4:32.")).toBeTruthy();
  });

  it("moves the focus into the panel, and back to the button when it is closed", async () => {
    serverWith([ipad]);
    await open();
    await press("Add a phone");
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Add a phone" }));
    button("Close").focus();
    await press("Close");
    expect(panel()).toBeNull();
    expect(document.activeElement).toBe(button("Add a phone"));
  });
});

describe("a phone that comes in", () => {
  it("ends the panel and is named, announced and listed", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    // There before its words: a screen reader hears them arrive.
    const said = within(screen.getByRole("group", { name: "Phones and programs" })).getAllByRole("status").find((region) => region.textContent === "");
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    expect(panel()).toBeNull();
    expect(said?.textContent).toBe("Anna's iPhone is logged in.Not your phone? Log it out below.");
    expect(button("Log out Anna's iPhone")).toBeTruthy();
    expect(document.activeElement).toBe(button("Add another phone"));
  });

  it("leaves nothing to cancel", async () => {
    const server = serverWith([ipad]);
    const view = await open();
    await press("Add a phone");
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    view.unmount();
    await pass(10_000);
    expect(server.asked(CANCEL)).toHaveLength(0);
  });

  it("does not take the focus from where the person had moved it", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    button("Log out Anna's iPad").focus();
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    expect(document.activeElement).toBe(button("Log out Anna's iPad"));
  });

  it("is not a device that logged in with its password meanwhile", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    server.devices.push({ device_id: "D9", name: "Backup script", created: "2026-12-21T10:00:00Z" });
    await pass(4_000);
    expect(screen.getByText("Backup script")).toBeTruthy();
    expect(panel()).toBeTruthy();
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    expect(screen.getByText(/is logged in\./).textContent).toBe("Anna's iPhone is logged in.");
  });

  it("is not one that a code added before this one was made, though the page had not seen it", async () => {
    const server = serverWith([]);
    await open();
    server.devices.push(ipad);
    await press("Add a phone");
    await pass(4_000);
    expect(button("Log out Anna's iPad")).toBeTruthy();
    expect(panel()).toBeTruthy();
  });

  it("can be followed by another, which the first does not stand in for", async () => {
    const server = serverWith([]);
    await open();
    await press("Add a phone");
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    await press("Add another phone");
    await pass(4_000);
    expect(panel()).toBeTruthy();
    expect(link()).toContain(codeOf(2));
    server.phoneIn("Ben's Pixel");
    await pass(2_000);
    expect(screen.getByText(/is logged in\./).textContent).toBe("Ben's Pixel is logged in.");
  });

  it("is no longer said to be logged in once it is revoked", async () => {
    const server = serverWith([]);
    await open();
    await press("Add a phone");
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    await press("Log out Anna's iPhone");
    expect(screen.queryByText("Anna's iPhone")).toBeNull();
    expect(button("Add a phone")).toBeTruthy();
  });

  it("is found by a later look when one is not answered", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    server.instead.set(DEVICES, () => new Response(JSON.stringify({ error: "busy" }), { status: 503 }));
    await pass(2_000);
    expect(server.instead.size).toBe(0);
    expect(panel()).toBeTruthy();
    server.phoneIn("Anna's iPhone");
    await pass(2_000);
    expect(screen.getByText(/is logged in\./)).toBeTruthy();
  });

  it("is named though the code ended before the next look, as after the page slept", async () => {
    const server = serverWith([ipad], { life: 3_000 });
    await open();
    await press("Add a phone");
    await pass(2_500);
    server.phoneIn("Anna's iPhone");
    await pass(500);
    expect(screen.getByText(/is logged in\./)).toBeTruthy();
    expect(screen.queryByText("This code has ended.")).toBeNull();
  });
});

describe("no code stays live", () => {
  it("when the panel is closed", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    expect(server.live).toBe(codeOf(1));
    await press("Close");
    expect(server.live).toBeNull();
    const looks = server.asked(DEVICES).length;
    await pass(10_000);
    expect(server.asked(DEVICES)).toHaveLength(looks);
  });

  it("when the panel is closed before the code was answered", async () => {
    const server = serverWith([ipad]);
    const answer = deferred();
    server.answers.set(MAKE, answer.promise);
    await open();
    await press("Add a phone");
    expect(server.live).toBe(codeOf(1));
    await press("Close");
    answer.resolve();
    await pass();
    expect(server.live).toBeNull();
  });

  it("when the person goes to another screen", async () => {
    const server = serverWith([ipad]);
    const view = await open();
    await press("Add a phone");
    view.unmount();
    await pass();
    expect(server.live).toBeNull();
  });

  it("when the tab is closed or reloaded, by a request that outlives the page", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    fireEvent(window, new Event("pagehide"));
    await pass();
    expect(server.live).toBeNull();
    expect(server.asked(CANCEL).map((call) => call.keepalive)).toEqual([true]);
    // Shown again by the browser as it was, the page does not offer a code that is gone.
    expect(screen.getByText("This code has ended.")).toBeTruthy();
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("but one does while the page is only hidden, as when the app is opened on the same phone", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    await pass(10_000);
    expect(server.live).toBe(codeOf(1));
    server.phoneIn("This phone");
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    fireEvent(document, new Event("visibilitychange"));
    await pass(2_000);
    expect(screen.getByText(/is logged in\./).textContent).toBe("This phone is logged in.");
  });

  it("and a cancel that is slow to arrive does not end the code of a panel opened again", async () => {
    const server = serverWith([ipad]);
    await open();
    await press("Add a phone");
    const way = deferred();
    server.arrives.set(CANCEL, way.promise);
    await press("Close");
    await press("Add a phone");
    await pass(1_000);
    way.resolve();
    await pass();
    expect(server.live).toBe(codeOf(2));
    expect(link()).toContain(codeOf(2));
  });

  it("but the one shown, when effects run twice as under StrictMode", async () => {
    const server = serverWith([ipad]);
    await open({ strict: true });
    await press("Add a phone");
    expect(server.live).not.toBeNull();
    expect(link()).toContain(server.live);
  });
});

describe("a code that cannot be used", () => {
  it("is said to have ended when its time is over, and another is offered", async () => {
    const server = serverWith([ipad], { life: 5_000 });
    await open();
    await press("Add a phone");
    await pass(5_000);
    expect(screen.getByRole("alert").textContent).toBe("This code has ended.");
    expect(screen.queryByRole("img")).toBeNull();
    expect(within(panel()!).queryByRole("link")).toBeNull();
    expect(server.live).toBeNull();
    await press("Show a new code");
    expect(link()).toContain(codeOf(2));
    expect(server.live).toBe(codeOf(2));
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Add a phone" }));
  });

  const noAddress = () => new Response(JSON.stringify({ error: "phones cannot reach this server yet", code: "no_address" }), { status: 409 });

  it("is not shown on a server phones cannot reach, and an administrator is led to the setting", async () => {
    const server = serverWith([ipad]);
    server.instead.set(MAKE, noAddress);
    await open();
    await press("Add a phone");
    expect(screen.getByRole("alert").textContent).toBe("Phones cannot reach this server yet: it has no address other than this computer's own.");
    expect(screen.getByRole("link", { name: "Set an address in Administration" }).getAttribute("href")).toBe("/admin/address");
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("is not shown on a server phones cannot reach, and a member is told who can change that", async () => {
    const server = serverWith([ipad], { role: "member" });
    server.instead.set(MAKE, noAddress);
    await open();
    await press("Add a phone");
    expect(screen.getByText("An administrator can set an address in Administration, under Address.")).toBeTruthy();
    expect(within(panel()!).queryByRole("link")).toBeNull();
  });

  it("is asked for again when the request failed", async () => {
    const server = serverWith([ipad]);
    server.instead.set(MAKE, () => new Response(null, { status: 500 }));
    await open();
    await press("Add a phone");
    expect(screen.getByRole("alert").textContent).toBe("The server could not do that.");
    await press("Try again");
    expect(link()).toContain(server.live);
  });
});

it("the code is in no cache, storage or address of the page", async () => {
  serverWith([ipad]);
  const client = createQueryClient();
  const before = window.location.href;
  await open({ client });
  await press("Add a phone");
  await pass(4_000);
  expect(link()).toContain(codeOf(1));
  const places = [
    ...client.getQueryCache().getAll().map((query) => JSON.stringify([query.queryKey, query.state.data ?? null])),
    ...client.getMutationCache().getAll().map((mutation) => JSON.stringify(mutation.state)),
    JSON.stringify({ ...localStorage }),
    JSON.stringify({ ...sessionStorage }),
    JSON.stringify(window.history.state ?? null),
    window.location.href,
  ];
  expect(places.length).toBeGreaterThan(4);
  for (const place of places) expect(place).not.toContain("pc1_");
  expect(window.location.href).toBe(before);
});

it("says that a password changed at the sign-in service logs no phone out", async () => {
  serverWith([ipad], { outside: true });
  await open();
  screen.getByText(/stay logged in, also after you change your password with Example sign-in/);
  expect(screen.queryByText(/until you log them out here or change your password/)).toBeNull();
  await press("Add a phone");
  expect(link()).toContain(codeOf(1));
  cleanup();
  serverWith([ipad]);
  await open();
  screen.getByText(/until you log them out here or change your password/);
});
