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
const NEW = "New library…";

/** A group of the list, by its title. */
const group = async (name: string) => within((await screen.findByRole("heading", { name, level: 2 })).closest("section")!);
/** The dialog with a folder of one's own chosen. */
const inFolder = async () => {
  fireEvent.click(await screen.findByRole("button", { name: NEW }));
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(within(dialog).getByRole("radio", { name: "In a folder of your own" }));
  return dialog;
};

describe("the libraries section", () => {
  it("lists the libraries in two groups, each row with its photos and size and leading to its page", async () => {
    openAt(PATH, state);
    const kept = await group("Kept by fotela");
    const family = kept.getByRole("link", { name: /Name family/ });
    expect(family.getAttribute("href")).toBe("/admin/libraries/family?library=family");
    expect(within(family).getByText("2.5 MB").hasAttribute("data-format")).toBe(true);
    expect(within(family).getByText(/12 photos/)).toBeTruthy();
    expect(within(family).getByText(/2 in the trash/)).toBeTruthy();
    expect(kept.getByText("Only administrators see a new library until it is shared.")).toBeTruthy();
    expect(kept.queryByRole("link", { name: /Name trips/ })).toBeNull();
    const outside = await group("In folders of your own");
    expect(outside.getByRole("link", { name: /Name trips/ }).getAttribute("href")).toBe("/admin/libraries/trips?library=family");
    expect(outside.queryByText(/in the trash/)).toBeNull();
    expect(screen.queryByRole("button", { name: /^Scan/ })).toBeNull();
  });

  it("says so when no library is external", async () => {
    openAt(PATH, { ...state, "GET /api/backup": { body: { supported: true, settable: true, external_libraries: [] } } });
    expect((await group("In folders of your own")).getByText("No external library")).toBeTruthy();
  });

  it("lists every library in one group while the backup's answer is not there", async () => {
    openAt(PATH, { ...state, "GET /api/backup": () => new Promise(() => {}) });
    expect(await screen.findByRole("link", { name: /Name trips/ })).toBeTruthy();
    expect(screen.getByRole("link", { name: /Name family/ })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Kept by fotela" })).toBeNull();
    expect(screen.queryByText("No external library")).toBeNull();
  });

  it("says it is loading until the server has answered", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/admin/server": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    expect(screen.queryByRole("button", { name: NEW })).toBeNull();
    await act(async () => answer({ body: serverState() }));
    expect(await screen.findByRole("button", { name: NEW })).toBeTruthy();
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
    fireEvent.click(await screen.findByRole("button", { name: NEW }));
    const dialog = await screen.findByRole("dialog");
    expect((within(dialog).getByRole("radio", { name: "Kept by fotela" }) as HTMLInputElement).checked).toBe(true);
    expect(within(dialog).queryByLabelText("Folder")).toBeNull();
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
    const dialog = await inFolder();
    expect(within(dialog).getByRole("link", { name: "From another service" }).getAttribute("href")).toContain("/admin/imports");
    fill(dialog, "Short name", "pets");
    fill(dialog, "Folder", "/mnt/photos");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.body).toEqual({ slug: "pets", external_root: "/mnt/photos", password: "pw" });
    expect(await screen.findByText("Pets was created. Scan it to show its photos.")).toBeTruthy();
  });

  it("asks for the folder before sending anything when a folder of one's own is chosen", async () => {
    const { sent } = openAt(PATH, state);
    const dialog = await inFolder();
    fill(dialog, "Short name", "pets");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect(await within(dialog).findByText("Choose or type the folder.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("says in the dialog of an encrypted server that the photos of a folder are not encrypted", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: serverState({ mode: "encrypted" }) } });
    const dialog = await inFolder();
    expect(within(dialog).getByText(/are not encrypted\. Everything fotela adds to them is\.$/)).toBeTruthy();
  });

  it("asks for a short name before sending anything", async () => {
    const { sent } = openAt(PATH, state);
    fireEvent.click(await screen.findByRole("button", { name: NEW }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect(await within(dialog).findByText("Type a short name.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("empties and focuses a wrong password, and keeps the rest", async () => {
    openAt(PATH, { ...state, "POST /api/admin/libraries": refusal(403, "the password is wrong") });
    const dialog = await inFolder();
    fill(dialog, "Short name", "pets");
    fill(dialog, "Folder", "/mnt/photos");
    fill(dialog, "Your password", "wrong");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Short name") as HTMLInputElement).value).toBe("pets");
    expect((within(dialog).getByLabelText("Folder") as HTMLInputElement).value).toBe("/mnt/photos");
  });

  it("shows the sentence of a 409 and keeps everything typed, the password too", async () => {
    openAt(PATH, { ...state, "POST /api/admin/libraries": refusal(409, "a scan of trips is running") });
    const dialog = await inFolder();
    fill(dialog, "Short name", "pets");
    fill(dialog, "Folder", "/mnt/photos");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Create" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a scan of trips is running");
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("pw");
    expect((within(dialog).getByLabelText("Short name") as HTMLInputElement).value).toBe("pets");
  });

  it("offers no external folder when login is off, and says why", async () => {
    openAt(PATH, state, { noLogin: true });
    fireEvent.click(await screen.findByRole("button", { name: NEW }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Folder")).toBeNull();
    expect(within(dialog).queryByRole("radio", { name: "In a folder of your own" })).toBeNull();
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
  expect(within(dialog).queryByRole("radio", { name: "In a folder of your own" })).toBeNull();
});
