import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { member, openAt, refusal, serverState } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/settings/server?library=family";

describe("the server section", () => {
  it("says it is loading until the server has answered", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/admin/server": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    await act(async () => answer({ body: serverState() }));
    expect(await screen.findByRole("heading", { name: "Server", level: 1 })).toBeTruthy();
  });

  it("shows the version, the data directory, the lock, the login and the emptying of the trash", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ empty_trash: true }) } });
    expect(await screen.findByText("0.0.1")).toBeTruthy();
    const page = within(screen.getByRole("main"));
    expect(page.getByText("/srv/fotela").getAttribute("translate")).toBe("no");
    expect(page.getByText(/^A file lock/)).toBeTruthy();
    expect(page.getByText("People log in with their accounts.")).toBeTruthy();
    expect(page.getByText(/^Every day, what has been in the trash/)).toBeTruthy();
  });

  it("names each helper found, and says what a person sees for one that is not", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect((await screen.findByText("fotela-raw (included)")).getAttribute("translate")).toBe("no");
    expect(screen.getByText("ffmpeg (found on this computer)")).toBeTruthy();
    expect(screen.getByText("None found: HEIC photos show a placeholder instead of a thumbnail.")).toBeTruthy();
    expect(screen.getByText("None found: this server cannot make backups.")).toBeTruthy();
  });

  it("shows what recovery did at the start, in the server's words, or that nothing needed it", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    expect(await screen.findByText("Nothing needed repair.")).toBeTruthy();
    world.routes["GET /api/admin/server"] = { body: serverState({ recovery: ["removed 2 staging files of an import that stopped"] }) };
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "server"] });
    });
    const note = await screen.findByText("removed 2 staging files of an import that stopped");
    expect(note.getAttribute("lang")).toBe("en");
    expect(screen.queryByText("Nothing needed repair.")).toBeNull();
  });

  it("shows each library's counts and size, the numbers marked as numbers", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState() } });
    await screen.findByText("0.0.1");
    const family = within(screen.getByRole("main")).getByText("Name family").closest("li")!;
    expect(within(family).getByText("2.5 MB").hasAttribute("data-format")).toBe(true);
    expect(within(family).getByText("Journal records")).toBeTruthy();
    expect(within(family).getByText("40")).toBeTruthy();
  });

  it("says where the server listens and where each value came from", async () => {
    openAt(PATH, {
      "GET /api/admin/server": { body: serverState({ origins: { value: ["http://nas.local:8470"], from: "saved" }, trust_proxy: { value: [], from: "default" } }) },
    });
    const section = (await screen.findByRole("heading", { name: "Where the server listens" })).closest("section")!;
    expect(within(section).getByText("127.0.0.1:8470")).toBeTruthy();
    expect(within(section).getByText("http://nas.local:8470").getAttribute("translate")).toBe("no");
    expect(within(section).getAllByText("Saved on the server.")).toHaveLength(2);
    expect(within(section).getByText("The built-in setting.")).toBeTruthy();
  });

  it("is read-only and names the flag when the server was started with one", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ listen: { value: "127.0.0.1:8470", from: "flag", flag: "--port" } }) } });
    expect(await screen.findByText("Set on the command line with --port.")).toBeTruthy();
    expect(screen.getByText(/^The server was started with --port, so where it listens is the command line's/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change where it listens" })).toBeNull();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(PATH, { "GET /api/admin/server": { body: serverState() } }, { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/admin/server"]).toBeUndefined();
  });

  it("leaves the section and reads the session again when the server answers 403", async () => {
    const { router, reads } = openAt(PATH, { "GET /api/admin/server": refusal(403, "no") });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
    await waitFor(() => expect(reads["/api/v1/session"]).toBeGreaterThan(1));
  });

  it("offers to try again when the first reading fails, and keeps what is shown when a later one does", async () => {
    const { world, client } = openAt(PATH, { "GET /api/admin/server": refusal(500, "x") });
    expect(await screen.findByRole("button", { name: "Try again" })).toBeTruthy();
    world.routes["GET /api/admin/server"] = { body: serverState() };
    await act(async () => {
      screen.getByRole("button", { name: "Try again" }).click();
    });
    expect(await screen.findByText("0.0.1")).toBeTruthy();
    world.routes["GET /api/admin/server"] = refusal(500, "x");
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "server"] });
      // The query tells its observers on a timeout of its own.
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(client.getQueryState(["admin", "server"])?.status).toBe("error");
    expect(screen.getByText("0.0.1")).toBeTruthy();
  });
});
