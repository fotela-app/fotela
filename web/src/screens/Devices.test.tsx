import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { Account } from "./Account";

const phone = { device_id: "D1", name: "Anna's phone", created: "2026-11-01T10:00:00Z", last_used: "2026-11-20T08:30:00Z" };
const laptop = { device_id: "D2", name: "Backup script", created: "2026-11-02T10:00:00Z" };

/**
 * Stubs fetch. Each list read answers the next of `reads` (the last one again
 * after that); a log out is answered by `revoke`.
 */
function open(reads: { devices: unknown[] }[], revoke: (url: string) => Response | Promise<Response> = () => new Response(null, { status: 204 })) {
  const calls: string[] = [];
  let next = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init: RequestInit) => {
      calls.push(`${init.method} ${url}`);
      if (url === "/api/v1/devices" && init.method === "GET") {
        const body = reads[Math.min(next, reads.length - 1)];
        next += 1;
        return new Response(JSON.stringify(body), { status: 200, statusText: "OK" });
      }
      if (url.startsWith("/api/v1/devices/") && init.method === "DELETE") return revoke(url);
      if (url === "/api/v1/session") return new Response(JSON.stringify({ setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role: "member" } }));
      return new Response(JSON.stringify({ error: "unknown" }), { status: 404, statusText: "Not Found" });
    }),
  );
  // The group is part of the account's page, whose links need a router.
  const router = createRouter({ routeTree: createRootRoute({ component: Account }), history: createMemoryHistory({ initialEntries: ["/settings/account"] }) });
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { calls };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the phones and programs of the account page", () => {
  it("lists two devices by name", async () => {
    open([{ devices: [phone, laptop] }]);
    expect(await screen.findByText("Anna's phone")).toBeTruthy();
    expect(screen.getByText("Backup script")).toBeTruthy();
  });

  it("says that a device never used has not been used since the server started", async () => {
    open([{ devices: [phone, laptop] }]);
    await screen.findByText("Backup script");
    expect(screen.getByText(/^Added .*, not used since the server started$/)).toBeTruthy();
    expect(screen.getByText(/^Added .*, last used .*$/)).toBeTruthy();
  });

  it("logging one out sends its delete and removes only that row from the list", async () => {
    const { calls } = open([{ devices: [phone, laptop] }, { devices: [laptop] }]);
    await screen.findByText("Anna's phone");
    fireEvent.click(screen.getByRole("button", { name: "Log out Anna's phone" }));
    await waitFor(() => expect(screen.queryByText("Anna's phone")).toBeNull());
    expect(screen.getByText("Backup script")).toBeTruthy();
    expect(calls).toContain("DELETE /api/v1/devices/D1");
  });

  it("moves focus to the group's heading once the logged-out row has gone", async () => {
    open([{ devices: [phone, laptop] }, { devices: [laptop] }]);
    await screen.findByText("Anna's phone");
    fireEvent.click(screen.getByRole("button", { name: "Log out Anna's phone" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("group", { name: "Phones and programs" })));
  });

  it("shows a failed log out and enables its button again so it can be pressed again", async () => {
    let attempts = 0;
    open([{ devices: [phone, laptop] }], () => {
      attempts += 1;
      if (attempts === 1) return new Response(JSON.stringify({ error: "The device is busy." }), { status: 409, statusText: "Conflict" });
      return new Response(null, { status: 204 });
    });
    await screen.findByText("Anna's phone");
    fireEvent.click(screen.getByRole("button", { name: "Log out Anna's phone" }));
    expect((await screen.findByRole("alert")).textContent).toContain("The device is busy.");
    const button = screen.getByRole("button", { name: "Log out Anna's phone" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    await waitFor(() => expect(attempts).toBe(2));
  });

  it("says that no phone or program is logged in when the list is empty", async () => {
    open([{ devices: [] }]);
    expect(await screen.findByText("No phone or program is logged in.")).toBeTruthy();
  });
});
