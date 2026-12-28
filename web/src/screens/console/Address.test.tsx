import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { openAt, serverState } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "clipboard");
});

const PATH = "/admin/address?library=family";
const open = (more: Record<string, unknown> = {}, opts: { noLogin?: boolean } = {}) => openAt(PATH, { "GET /api/admin/server": { body: serverState(more) } }, opts);
const names = (...value: string[]) => ({ origins: { value, from: "saved" } });
const clipboard = (writeText: unknown) => Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
const section = async (name: string) => within((await screen.findByRole("heading", { name })).closest("section")!);

describe("the address page", () => {
  it("shows first the address people type, and copies it", async () => {
    const writeText = vi.fn(async () => {});
    clipboard(writeText);
    open(names("https://photos.example.org", "http://nas.local:8470"));
    const title = await screen.findByRole("heading", { name: "https://photos.example.org" });
    expect(screen.getByRole("heading", { name: "Address", level: 1 })).toBeTruthy();
    expect(title.firstElementChild?.getAttribute("translate")).toBe("no");
    expect(screen.getByText("What people type in a browser, and what phones use.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
    expect(writeText).toHaveBeenCalledWith("https://photos.example.org");
  });

  it("selects the address and says to copy it where the clipboard says no", async () => {
    clipboard(vi.fn(async () => Promise.reject(new Error("no"))));
    open(names("https://photos.example.org"));
    fireEvent.click(await screen.findByRole("button", { name: "Copy" }));
    expect(await screen.findByText("Select the address and copy it.")).toBeTruthy();
    expect(window.getSelection()?.toString()).toBe("https://photos.example.org");
  });

  it.each(["http://127.0.0.1:8470", "http://localhost:8470", "http://[::1]:8470"])("says only this computer can open %s, and offers no copy", async (address) => {
    open(names(address));
    expect(await screen.findByRole("heading", { name: address })).toBeTruthy();
    expect(screen.getByText("Only this computer can open it. Phones and other computers need an address of their own.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Copy" })).toBeNull();
  });

  it("shows the address others can open though this computer's own is named first", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ origins: { value: ["http://localhost:8470", "https://photos.example"], from: "saved" } }) } });
    expect(await screen.findByRole("heading", { name: "https://photos.example", level: 2 })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copy" })).toBeTruthy();
  });

  it("shows where the page came to when the server answers to no name", async () => {
    open();
    expect(await screen.findByRole("heading", { name: window.location.origin })).toBeTruthy();
  });

  it("says what an address for this computer or for every network stands for, and what a proxy is", async () => {
    open({ trust_proxy: { value: ["127.0.0.1"], from: "saved" } });
    const reach = await section("How people reach it");
    expect(reach.getByText("This computer only")).toBeTruthy();
    expect(reach.getByText("The reverse proxy in front of fotela")).toBeTruthy();
    cleanup();
    open({ listen: { value: "0.0.0.0:8470", from: "saved" } });
    expect((await section("How people reach it")).getByText("Every network this computer is on")).toBeTruthy();
  });

  it("says where the server listens and where each value came from", async () => {
    open({ origins: { value: ["http://nas.local:8470"], from: "saved" }, trust_proxy: { value: [], from: "default" } });
    const reach = await section("How people reach it");
    expect(reach.getByText("127.0.0.1:8470")).toBeTruthy();
    expect(reach.getByText("http://nas.local:8470").getAttribute("translate")).toBe("no");
    expect(reach.getAllByText("Saved on the server.")).toHaveLength(2);
    expect(reach.getByText("The built-in setting.")).toBeTruthy();
    expect(reach.queryByText(/^Set on the command line/)).toBeNull();
  });

  it("is read-only and names the flag when the server was started with one", async () => {
    open({ listen: { value: "127.0.0.1:8470", from: "flag", flag: "--port" } });
    expect(await screen.findByText("Set on the command line with --port.")).toBeTruthy();
    expect(screen.getByText("--port").getAttribute("translate")).toBe("no");
    expect(screen.getByText(/^The server was started with --port, so where it listens is the command line's/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change where it listens" })).toBeNull();
  });

  it("says whether people log in, and when login is off", async () => {
    open();
    const login = await section("Login");
    expect(login.getByText("People log in with their accounts.")).toBeTruthy();
    expect(login.getByText("On")).toBeTruthy();
    cleanup();
    open({ login: "off" });
    const off = await section("Login");
    expect(off.getByText(/^Login is off \(--no-login\)/)).toBeTruthy();
    expect(off.getByText("Off")).toBeTruthy();
  });
});

// What whoever runs the server has fixed: the page shows it and says so, and offers no way to change it.
describe("with every setting fixed", () => {
  it("shows where the server listens and offers no change", async () => {
    openAt("/admin/address", { "GET /api/admin/server": { body: serverState({ fixed: ["listen", "backup", "search", "folders", "libraries"] }) } });
    expect(await screen.findByText("127.0.0.1:8470")).toBeTruthy();
    expect(screen.getByText("Set by whoever runs this server.")).toBeTruthy();
    await waitFor(() => expect(screen.queryAllByRole("button", { name: /change/i })).toEqual([]));
  });
});
