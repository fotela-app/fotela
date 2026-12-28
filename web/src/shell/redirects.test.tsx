// The addresses the settings had before the administrator's pages moved under `/admin`, and the ways into them.
import { cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { member, openAt, serverState } from "../screens/console/world.test-helper";

vi.mock("../screens/Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../screens/Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("an old settings address", () => {
  it.each([
    ["devices", "/settings/account"],
    ["server", "/admin/address"],
    ["watched-folders", "/admin/imports"],
    ["from-another-service", "/admin/imports"],
    ["libraries", "/admin/libraries"],
    ["search", "/admin/search"],
    ["backup", "/admin/backup"],
    ["maintenance", "/admin/maintenance"],
    ["accounts", "/family"],
  ])("of %s leads to %s", async (old, now) => {
    const { router } = openAt(`/settings/${old}`, {});
    await waitFor(() => expect(router.state.location.pathname).toBe(now));
  });

  // `accounts` is not here: Family & friends is of no library.
  it.each(["devices", "server", "watched-folders", "from-another-service", "libraries", "search", "backup", "maintenance"])(
    "of %s keeps the library the address names",
    async (old) => {
      const { router } = openAt(`/settings/${old}?library=trips`, {});
      await waitFor(() => expect(router.state.location.pathname).not.toBe(`/settings/${old}`));
      expect(router.state.location.search).toEqual({ library: "trips" });
    },
  );

  it("is left as it is for the account and the time zones", async () => {
    for (const section of ["account", "time-zones"]) {
      const { router } = openAt(`/settings/${section}`, {});
      await screen.findAllByRole("navigation", { name: "Views" });
      expect(router.state.location.pathname).toBe(`/settings/${section}`);
      cleanup();
    }
  });
});

describe("an administrator's address", () => {
  it("that no section has shows that there is nothing there", async () => {
    openAt("/admin/nothing", {});
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
  });

  it("shows a member that there is nothing there, and asks the server for nothing of an administrator's", async () => {
    const { sent, reads } = openAt("/admin/backup", {}, { account: member });
    await screen.findByText("There is nothing at this address.");
    // The frame has asked for what it shows: an administrator's page would have asked by now.
    await waitFor(() => expect(reads["/api/v1/libraries"]).toBe(1));
    await new Promise((done) => setTimeout(done, 50));
    const asked = [...Object.keys(reads), ...sent.map((one) => one.url)];
    expect(asked.filter((url) => /^\/api\/(admin\/|backup|watch)/.test(url))).toEqual([]);
  });

  it.each(["/admin", "/admin/libraries/family", "/admin/imports/last"])("has administration's sidebar at %s", async (path) => {
    openAt(path, {});
    expect(await screen.findByRole("navigation", { name: "Administration" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Favourites" })).toBeNull();
  });

  it.each([
    ["/admin", "More", "/more"],
    ["/settings/account", "More", "/more"],
    ["/settings/time-zones?library=trips", "Account settings", "/settings/account?library=trips"],
    ["/admin/backup", "Administration", "/admin"],
    ["/admin/libraries/family", "Libraries", "/admin/libraries"],
    ["/admin/imports/last?library=trips", "Imports", "/admin/imports?library=trips"],
  ])("%s leads back to %s on a phone", async (path, name, href) => {
    openAt(path, { "GET /api/admin/server": { body: serverState() } });
    // Other links are named More and Administration too: the way back is the one in the page's toolbar.
    await waitFor(() => {
      const back = screen.queryAllByRole("link", { name }).filter((link) => link.closest("main [data-toolbar]") !== null);
      expect(back.map((link) => link.getAttribute("href"))).toEqual([href]);
    });
  });
});
