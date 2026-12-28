import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, test, vi } from "vitest";
import { counts, fill, member, openAt, refusal, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const PATH = "/admin/libraries?library=family";
const state = { "GET /api/admin/server": { body: serverState({ libraries: [counts("family", { trashed: 2 }), counts("trips")] }) } };

const card = (name: string) => within(screen.getByRole("main")).getByText(name).closest("li")!;

describe("the libraries section", () => {
  it("lists every library with its photos and size, and offers a scan of an external one only", async () => {
    openAt(PATH, state);
    await screen.findByRole("button", { name: "Create a library" });
    const family = within(card("Name family"));
    expect(family.getByText("2.5 MB").hasAttribute("data-format")).toBe(true);
    expect(family.getByText(/12 photos/)).toBeTruthy();
    expect(family.getByText(/2 in the trash/)).toBeTruthy();
    expect(family.queryByRole("button", { name: /^Scan/ })).toBeNull();
    const trips = within(card("Name trips"));
    expect(trips.getByText(/^External library/)).toBeTruthy();
    expect(trips.getByRole("button", { name: "Scan Name trips" })).toBeTruthy();
    expect(trips.getByLabelText("Accept an empty folder")).toBeTruthy();
  });

  it("says of an external library on an encrypted server that its photos are not encrypted", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ mode: "encrypted" }) } });
    await screen.findByRole("button", { name: "Scan Name trips" });
    const said = /External library: its photos stay in a folder on the server and are not encrypted\. Everything fotela adds to them is\.$/;
    expect(within(card("Name trips")).getByText(said)).toBeTruthy();
    expect(within(card("Name family")).queryByText(said)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Create a library" }));
    expect(within(await screen.findByRole("dialog")).getByText(said)).toBeTruthy();
  });

  it("shows each library's albums, original files and journal records, the numbers marked as numbers", async () => {
    openAt(PATH, state);
    await screen.findByRole("button", { name: "Create a library" });
    const family = within(card("Name family"));
    expect(family.getByText("Journal records")).toBeTruthy();
    expect(family.getByText("40").hasAttribute("data-format")).toBe(true);
  });

  it("starts a scan with what was chosen, and follows it", async () => {
    const { sent, reads } = openAt(PATH, { ...state, "POST /api/admin/libraries/trips/scan": { status: 202, body: {} } });
    await screen.findByRole("button", { name: "Scan Name trips" });
    const trips = within(card("Name trips"));
    fireEvent.click(trips.getByLabelText("Read every file again"));
    fireEvent.click(trips.getByLabelText("Accept an empty folder"));
    fireEvent.click(trips.getByRole("button", { name: "Scan Name trips" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/trips/scan", method: "POST", body: { full: true, accept_empty: true } }]));
    await waitFor(() => expect(reads["/api/admin/jobs"]).toBe(2));
  });

  it("shows a scan that runs with its progress, reads it every 2 seconds, and stops once it has ended", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const running = { kind: "scan", library: "trips", started: "2026-12-04T10:00:00Z", progress: { done: 3, total: 10 } };
    const { world, reads } = openAt(PATH, { ...state, "GET /api/admin/jobs": { body: { running, last: {} } } });
    const bar = await screen.findByRole("progressbar", { name: "Progress of the scan" });
    expect(bar.getAttribute("value")).toBe("3");
    expect(within(card("Name trips")).queryByRole("button", { name: "Scan Name trips" })).toBeNull();
    const before = reads["/api/admin/jobs"]!;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(reads["/api/admin/jobs"]).toBe(before + 1);
    const last = { library: "trips", started: "2026-12-04T10:00:00Z", finished: "2026-12-04T10:00:09Z", ok: true, summary: "10 files scanned (10 read): 10 new assets" };
    world.routes["GET /api/admin/jobs"] = { body: { last: { scan: last } } };
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(await screen.findByText("10 files scanned (10 read): 10 new assets")).toBeTruthy();
    // What the scan changed is read again: the counts.
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(2));
    const after = reads["/api/admin/jobs"]!;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(reads["/api/admin/jobs"]).toBe(after);
  });

  it("shows the last scan of a library with what it could not read", async () => {
    const last = {
      library: "trips",
      started: "2026-12-04T10:00:00Z",
      finished: "2026-12-04T10:00:09Z",
      ok: false,
      summary: "2 files scanned (1 read): 1 new assets; 1 could not be read",
      findings: [{ path: "x:1:b.jpg", reason: "cannot be opened: Permission denied" }],
    };
    openAt(PATH, { ...state, "GET /api/admin/jobs": { body: { last: { scan: last } } } });
    await screen.findByRole("button", { name: "Create a library" });
    const trips = within(card("Name trips"));
    expect(await trips.findByText("Did not complete cleanly")).toBeTruthy();
    expect(trips.getByText("x:1:b.jpg").getAttribute("translate")).toBe("no");
    expect(trips.getByText("cannot be opened: Permission denied")).toBeTruthy();
    expect(within(card("Name family")).queryByText("Last scan")).toBeNull();
  });

  it("shows the sentence of a refused scan and keeps what was chosen", async () => {
    openAt(PATH, { ...state, "POST /api/admin/libraries/trips/scan": refusal(409, "a verify is running") });
    await screen.findByRole("button", { name: "Scan Name trips" });
    const trips = within(card("Name trips"));
    fireEvent.click(trips.getByLabelText("Read every file again"));
    fireEvent.click(trips.getByRole("button", { name: "Scan Name trips" }));
    expect((await trips.findByRole("alert")).textContent).toBe("a verify is running");
    expect((trips.getByLabelText("Read every file again") as HTMLInputElement).checked).toBe(true);
  });

  it("says another job runs when one does", async () => {
    openAt(PATH, { ...state, "GET /api/admin/jobs": { body: { running: { kind: "backup", started: "t", progress: { done: 0, total: 0 } }, last: {} } } });
    expect(await screen.findByText("A backup is running. Another job can start once it ends.")).toBeTruthy();
  });

  it("says it is loading until the server has answered", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/admin/server": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create a library" })).toBeNull();
    await act(async () => answer({ body: serverState() }));
    expect(await screen.findByRole("button", { name: "Create a library" })).toBeTruthy();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(PATH, state, { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/admin/server"]).toBeUndefined();
    expect(reads["/api/admin/jobs"]).toBeUndefined();
  });

  it("leaves the section when the server answers 403", async () => {
    const { router } = openAt(PATH, { "GET /api/admin/server": refusal(403, "no") });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });
});

describe("creating a library", () => {
  const made = { v: 1, library_id: "L9", slug: "pets", name: "Pets", created_at: "2026-12-04T10:00:00Z" };

  it("sends the short name and the name, says it was made and reads the libraries again", async () => {
    const { sent, reads } = openAt(PATH, { ...state, "POST /api/admin/libraries": { status: 201, body: made } });
    fireEvent.click(await screen.findByRole("button", { name: "Create a library" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Short name", " pets ");
    fill(dialog, "Name (optional)", "Pets");
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries", method: "POST", body: { slug: "pets", name: "Pets" } }]));
    expect(await screen.findByText("Pets was created.")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => expect(reads["/api/v1/libraries"]).toBe(2));
    expect(reads["/api/admin/server"]).toBe(2);
  });

  it("asks for the password for an external library and sends the folder with it", async () => {
    const { sent } = openAt(PATH, { ...state, "POST /api/admin/libraries": { status: 201, body: { ...made, external_root: "/mnt/photos" } } });
    fireEvent.click(await screen.findByRole("button", { name: "Create a library" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("link", { name: "From another service" }).getAttribute("href")).toContain("/admin/imports");
    fill(dialog, "Short name", "pets");
    fill(dialog, "Folder of an external library (optional)", "/mnt/photos");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.body).toEqual({ slug: "pets", external_root: "/mnt/photos", password: "pw" });
    expect(await screen.findByText("Pets was created. Scan it to show its photos.")).toBeTruthy();
  });

  it("asks for a short name before sending anything", async () => {
    const { sent } = openAt(PATH, state);
    fireEvent.click(await screen.findByRole("button", { name: "Create a library" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect(await within(dialog).findByText("Type a short name.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("empties and focuses a wrong password, and keeps the rest", async () => {
    openAt(PATH, { ...state, "POST /api/admin/libraries": refusal(403, "the password is wrong") });
    fireEvent.click(await screen.findByRole("button", { name: "Create a library" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Short name", "pets");
    fill(dialog, "Folder of an external library (optional)", "/mnt/photos");
    fill(dialog, "Your password", "wrong");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Short name") as HTMLInputElement).value).toBe("pets");
    expect((within(dialog).getByLabelText("Folder of an external library (optional)") as HTMLInputElement).value).toBe("/mnt/photos");
  });

  it("shows the sentence of a 409 and keeps everything typed, the password too", async () => {
    openAt(PATH, { ...state, "POST /api/admin/libraries": refusal(409, "a scan of trips is running") });
    fireEvent.click(await screen.findByRole("button", { name: "Create a library" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Short name", "pets");
    fill(dialog, "Folder of an external library (optional)", "/mnt/photos");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a scan of trips is running");
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("pw");
    expect((within(dialog).getByLabelText("Short name") as HTMLInputElement).value).toBe("pets");
  });

  it("offers no external folder when login is off, and says why", async () => {
    openAt(PATH, state, { noLogin: true });
    fireEvent.click(await screen.findByRole("button", { name: "Create a library" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Folder of an external library (optional)")).toBeNull();
    expect(within(dialog).getByText(/login is off \(--no-login\)/)).toBeTruthy();
  });
});

// What whoever runs the server has fixed: the screen shows it and says so, and offers no way to change it.
const NOTE = "Set by whoever runs this server.";
const NAMES = ["listen", "backup", "search", "folders", "libraries"];
const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });
describe("with every setting fixed", () => {
  /** The buttons whose names say they change something fixed. */
  const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

  test("the libraries are shown, and none is made", async () => {
    openAt("/admin/libraries", world());
    expect(await screen.findByText(NOTE)).toBeTruthy();
    expect(screen.getByText("Name family")).toBeTruthy();
    expect(buttons(/create|new library/i)).toEqual([]);
  });
});

test("with only folders fixed a library is made without a folder elsewhere being offered", async () => {
  openAt("/admin/libraries", world({}, ["folders"]));
  fireEvent.click(await screen.findByRole("button", { name: /create|new library/i }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getAllByRole("textbox").length).toBe(2);
});
