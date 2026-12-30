import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, test, vi } from "vitest";
import { fill, member, openAt, refusal, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const PATH = "/admin/imports?library=family";

const folder = (dir: string, more: Record<string, unknown> = {}) => ({
  dir,
  library: "family",
  delete_after_import: false,
  reachable: true,
  problem: null,
  imported: 4,
  duplicates: 1,
  skipped: [],
  failed: [],
  waiting: 0,
  notifications: true,
  last_scan: "2026-12-04T10:00:00Z",
  ...more,
});

const card = (dir: string) => within(within(screen.getByRole("main")).getByText(dir).closest("li")!);

/** Opens the dialog of a folder that is there. */
async function edit(dir: string) {
  fireEvent.click(card(dir).getByRole("button", { name: "Edit…" }));
  return screen.findByRole("dialog", { name: "Watched folder" });
}

const deleting = (dialog: HTMLElement) => within(dialog).getByLabelText("Delete files once they are in the library") as HTMLInputElement;

describe("the watched folders section", () => {
  it("shows each folder: its library, the counts, what happens to the files, how changes are noticed and when it was last looked at", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone", { waiting: 2 }), folder("/mnt/scans", { delete_after_import: true })] } } });
    await screen.findByText("/mnt/phone");
    const phone = card("/mnt/phone");
    expect(phone.getByText("Into Name family · 4 imported · 1 already there · 2 waiting to stop changing · keeps the files")).toBeTruthy();
    expect(phone.getByText("Changes are noticed at once.")).toBeTruthy();
    expect(phone.getByText(/^Last looked at/).querySelector("time")?.getAttribute("datetime")).toBe("2026-12-04T10:00:00Z");
    expect(card("/mnt/scans").getByText("Into Name family · 4 imported · 1 already there · deletes the files once they are safely in")).toBeTruthy();
  });

  it("says on an encrypted library, and only there, that a watched folder is not", async () => {
    const said = /Photos in a watched folder are not encrypted until they are imported and removed from it\.$/;
    const state = { "GET /api/watch": { body: { folders: [] } } };
    openAt(PATH, { ...state, "GET /api/admin/server": { body: serverState({ mode: "encrypted" }) } });
    expect(await screen.findByText(said)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Watch a folder…" }));
    expect(within(await screen.findByRole("dialog")).getByText(said)).toBeTruthy();
    cleanup();
    const { reads } = openAt(PATH, { ...state, "GET /api/admin/server": { body: serverState() } });
    await screen.findByText("No folder is watched");
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    expect(screen.queryByText(said)).toBeNull();
  });

  it("says when nothing is watched", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [] } }, "GET /api/admin/migrate": { body: { sources: [{ id: "takeout", service: "Google Photos" }] } } });
    expect(await screen.findByText("No folder is watched")).toBeTruthy();
    // The other way for photos to come in stands beside it.
    expect(await screen.findByRole("heading", { name: "From another service" })).toBeTruthy();
  });

  it("leads to the libraries, for photos that are to stay where they are", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [] } } });
    await screen.findByText("No folder is watched");
    const libraries = within(screen.getByRole("main")).getByRole("link", { name: "external library" });
    expect(libraries.getAttribute("href")).toBe("/admin/libraries?library=family");
  });

  it("shows a folder that cannot be listed, its problem, the files skipped and failed, and the watcher's own problem, in the server's words", async () => {
    const files = { skipped: [{ path: "a.txt", reason: "not a photo or video" }], failed: [{ path: "b.jpg", reason: "cannot be read" }] };
    openAt(PATH, {
      "GET /api/watch": {
        body: { folders: [folder("/mnt/nas", { reachable: false, problem: "the folder is not there", notifications: false, ...files })], problem: "watch.json cannot be read" },
      },
    });
    expect((await screen.findByText("watch.json cannot be read")).getAttribute("translate")).toBe("no");
    const nas = card("/mnt/nas");
    expect(nas.getByText("It could not be listed at the last look. Is the drive connected?")).toBeTruthy();
    expect(nas.getByText("the folder is not there")).toBeTruthy();
    expect(nas.getByText("Changes are noticed at the next look, within a minute.")).toBeTruthy();
    fireEvent.click(nas.getByText("1 skipped", { selector: "summary > span" }));
    expect(nas.getByText("not a photo or video")).toBeTruthy();
    // Said in the folder's row, and listed in its fold.
    expect(nas.getAllByText("1 could not be imported").filter((found) => found.closest("summary") === null)).toHaveLength(1);
    fireEvent.click(nas.getByText("1 could not be imported", { selector: "summary > span" }));
    expect(nas.getByText("b.jpg").getAttribute("translate")).toBe("no");
  });

  it("adds a folder with its library, the switch and the password, and reads the list until it shows it", async () => {
    const answer = { dir: "/private/mnt/phone", library: "trips", delete_after_import: true };
    const { sent, world, reads } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } }, "POST /api/admin/watch": { status: 201, body: answer } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder…" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", " /mnt/phone ");
    fireEvent.change(within(dialog).getByLabelText("Library"), { target: { value: "trips" } });
    fireEvent.click(within(dialog).getByLabelText("Delete files once they are in the library"));
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/watch", method: "POST", body: { dir: "/mnt/phone", library: "trips", delete_after_import: true, password: "pw" } }]));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    // The watcher has not read watch.json yet: the list is read again until it shows the folder.
    expect(await screen.findByText("Saved. The list shows the change once the watcher has read it.")).toBeTruthy();
    const before = reads["/api/watch"]!;
    await waitFor(() => expect(reads["/api/watch"]).toBeGreaterThan(before), { timeout: 2000 });
    world.routes["GET /api/watch"] = { body: { folders: [folder(answer.dir, { library: "trips", delete_after_import: true })] } };
    expect(await screen.findByText("/private/mnt/phone", {}, { timeout: 2000 })).toBeTruthy();
    expect(screen.queryByText("Saved. The list shows the change once the watcher has read it.")).toBeNull();
    const after = reads["/api/watch"]!;
    await new Promise((resolve) => setTimeout(resolve, 1200));
    expect(reads["/api/watch"]).toBe(after);
  });

  it("asks for the password only when files are to be deleted", async () => {
    const { sent } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } }, "POST /api/admin/watch": { status: 201, body: { dir: "/mnt/phone", library: "family", delete_after_import: false } } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder…" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    fireEvent.click(deleting(dialog));
    expect(within(dialog).getByLabelText("Your password")).toBeTruthy();
    fill(dialog, "Your password", "pw");
    fireEvent.click(deleting(dialog));
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    fill(dialog, "Folder on the server", "/mnt/phone");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/watch", method: "POST", body: { dir: "/mnt/phone", library: "family", delete_after_import: false } }]));
    expect(sent[0]!.body).not.toHaveProperty("password");
  });

  it("asks for the folder, and with deletion on the password, before sending anything", async () => {
    const { sent } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    expect(await within(dialog).findByText("Type the folder.")).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/phone");
    fireEvent.click(deleting(dialog));
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("empties and focuses a wrong password and keeps the folder; keeps all of it on a 409", async () => {
    const { world } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } }, "POST /api/admin/watch": refusal(403, "the password is wrong") });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder…" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/phone");
    fireEvent.click(deleting(dialog));
    fill(dialog, "Your password", "wrong");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe("/mnt/phone");
    world.routes["POST /api/admin/watch"] = refusal(409, "a backup is running");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toBe("a backup is running"));
    expect(own.value).toBe("pw");
  });

  it("turns deletion on with the password, and off without one", async () => {
    const { sent, world } = openAt(PATH, {
      "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } },
      "POST /api/admin/watch/change": (body) => ({ body: { dir: "/mnt/phone", library: "family", delete_after_import: (body as { delete_after_import: boolean }).delete_after_import } }),
    });
    await screen.findByText("/mnt/phone");
    let dialog = await edit("/mnt/phone");
    expect(within(dialog).getByText("/mnt/phone")).toBeTruthy();
    expect(within(dialog).getByText("Name family")).toBeTruthy();
    // Cancelled, the folder is as the server has it.
    fireEvent.click(deleting(dialog));
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    dialog = await edit("/mnt/phone");
    expect(deleting(dialog).checked).toBe(false);
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    fireEvent.click(deleting(dialog));
    expect(within(dialog).getByText(/^From now on, a file in this folder is deleted/)).toBeTruthy();
    expect(within(dialog).getByText(/^A file is deleted only after its copy/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/watch/change", method: "POST", body: { dir: "/mnt/phone", delete_after_import: true, password: "pw" } }]));
    world.routes["GET /api/watch"] = { body: { folders: [folder("/mnt/phone", { delete_after_import: true })] } };
    await waitFor(() => expect(card("/mnt/phone").getByText(/deletes the files once they are safely in$/)).toBeTruthy(), { timeout: 2000 });
    dialog = await edit("/mnt/phone");
    fireEvent.click(deleting(dialog));
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent[1]).toEqual({ url: "/api/admin/watch/change", method: "POST", body: { dir: "/mnt/phone", delete_after_import: false } }));
  });

  it("stops watching a folder after asking, and says the photos stay", async () => {
    const { sent, world } = openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } }, "POST /api/admin/watch/remove": { status: 204 } });
    await screen.findByText("/mnt/phone");
    fireEvent.click(within(await edit("/mnt/phone")).getByRole("button", { name: "Stop watching…" }));
    const dialog = await screen.findByRole("dialog", { name: "Stop watching this folder?" });
    expect(within(dialog).getByText(/Photos already imported stay in the library/)).toBeTruthy();
    world.routes["GET /api/watch"] = { body: { folders: [] } };
    fireEvent.click(within(dialog).getByRole("button", { name: "Stop watching" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/watch/remove", method: "POST", body: { dir: "/mnt/phone" } }]));
    expect(await screen.findByText("No folder is watched")).toBeTruthy();
  });

  it("offers nothing that asks for the password when login is off, and says why", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } } }, { noLogin: true });
    await screen.findByText("/mnt/phone");
    expect(screen.getByText(/login is off \(--no-login\)/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Watch a folder…" })).toBeNull();
    const dialog = await edit("/mnt/phone");
    expect(deleting(dialog).disabled).toBe(true);
    expect(within(dialog).getByRole("button", { name: "Stop watching…" })).toBeTruthy();
  });

  it("stops reading the list for a change it never shows, and drops the line, after 30 seconds", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout"], shouldAdvanceTime: true });
    const { reads } = openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } }, "POST /api/admin/watch/remove": { status: 204 } });
    await screen.findByText("/mnt/phone");
    fireEvent.click(within(await edit("/mnt/phone")).getByRole("button", { name: "Stop watching…" }));
    fireEvent.click(within(await screen.findByRole("dialog", { name: "Stop watching this folder?" })).getByRole("button", { name: "Stop watching" }));
    expect(await screen.findByText("Saved. The list shows the change once the watcher has read it.")).toBeTruthy();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(31_000);
    });
    expect(screen.queryByText("Saved. The list shows the change once the watcher has read it.")).toBeNull();
    const after = reads["/api/watch"]!;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    expect(reads["/api/watch"]).toBe(after);
  });

  it("says it is loading until the folders have been read", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/watch": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/watch"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    await act(async () => answer({ body: { folders: [] } }));
    expect(await screen.findByText("No folder is watched")).toBeTruthy();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } } }, { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/watch"]).toBeUndefined();
  });

  it("leaves the section when the server answers 403", async () => {
    const { router } = openAt(PATH, { "GET /api/watch": refusal(403, "no") });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });
});

describe("choosing the folder among the server's folders", () => {
  const watching = { "GET /api/watch": { body: { folders: [] } } };
  const listing = (path: string, parent: string | null, names: string[], more: Record<string, unknown> = {}) => ({
    body: { path, parent, folders: names.map((name) => ({ name, path: `${path === "/" ? "" : path}/${name}` })), roots: ["/"], truncated: false, problem: null, ...more },
  });
  const at = (path: string) => `GET /api/admin/folders?path=${encodeURIComponent(path)}`;
  const field = (form: HTMLElement) => within(form).getByLabelText("Folder on the server") as HTMLInputElement;

  async function openForm() {
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder…" }));
    return screen.findByRole("dialog", { name: "Watch a folder" });
  }

  it("starts at the folder typed, goes in and up, and the folder chosen fills the field", async () => {
    const { reads } = openAt(PATH, {
      ...watching,
      [at("/Volumes")]: listing("/Volumes", "/", ["Photo Drive", "Backup"]),
      [at("/Volumes/Photo Drive")]: listing("/Volumes/Photo Drive", "/Volumes", []),
    });
    const form = await openForm();
    fireEvent.change(field(form), { target: { value: " /Volumes " } });
    fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
    const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
    expect(within(browser).getByText("Choose the folder whose photos fotela imports.")).toBeTruthy();
    expect(await within(browser).findByText("/Volumes")).toBeTruthy();
    fireEvent.click(within(browser).getByRole("button", { name: "Photo Drive" }));
    expect(await within(browser).findByText("No folders here.")).toBeTruthy();
    expect(within(browser).getByText("/Volumes/Photo Drive")).toBeTruthy();
    fireEvent.click(within(browser).getByRole("button", { name: "Up one folder" }));
    expect(await within(browser).findByRole("button", { name: "Backup" })).toBeTruthy();
    fireEvent.click(within(browser).getByRole("button", { name: "Photo Drive" }));
    await within(browser).findByText("No folders here.");
    fireEvent.click(within(browser).getByRole("button", { name: "Choose this folder" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a folder" })).toBeNull());
    expect(field(form).value).toBe("/Volumes/Photo Drive");
    expect(screen.getByRole("dialog", { name: "Watch a folder" })).toBeTruthy();
    expect(reads["/api/admin/folders?path=%2FVolumes"]).toBeGreaterThanOrEqual(1);
  });

  it("says at once which folder it goes into, and offers nothing to choose until that folder has answered", async () => {
    let answer: (value: ReturnType<typeof listing>) => void = () => {};
    openAt(PATH, {
      ...watching,
      [at("/photos")]: listing("/photos", "/", ["takeout"]),
      [at("/photos/takeout")]: () => new Promise((resolve) => (answer = resolve)),
    });
    const form = await openForm();
    fireEvent.change(field(form), { target: { value: "/photos" } });
    fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
    const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
    fireEvent.click(await within(browser).findByRole("button", { name: "takeout" }));
    expect(await within(browser).findByText("/photos/takeout")).toBeTruthy();
    expect((await within(browser).findByRole("status")).textContent).toBe("Loading");
    const choose = within(browser).getByRole<HTMLButtonElement>("button", { name: "Choose this folder" });
    expect(choose.disabled).toBe(true);
    answer(listing("/photos/takeout", "/photos", ["part 1"]));
    expect(await within(browser).findByRole("button", { name: "part 1" })).toBeTruthy();
    expect(within(browser).queryByRole("status")).toBeNull();
    fireEvent.click(choose);
    await waitFor(() => expect(field(form).value).toBe("/photos/takeout"));
  });

  it("starts where the server says without a folder typed, leaves the field as it was on Cancel, and says why a folder cannot be read", async () => {
    openAt(PATH, {
      ...watching,
      "GET /api/admin/folders": listing("/root", "/", ["shut"]),
      [at("/root/shut")]: listing("/root/shut", "/root", [], { problem: "Permission denied (os error 13)" }),
    });
    const form = await openForm();
    fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
    const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
    fireEvent.click(await within(browser).findByRole("button", { name: "shut" }));
    expect(await within(browser).findByText("Permission denied (os error 13)")).toBeTruthy();
    expect(within(browser).getByText("This folder cannot be read:")).toBeTruthy();
    fireEvent.click(within(browser).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a folder" })).toBeNull());
    expect(field(form).value).toBe("");
  });

  it("offers each drive when the server has several, and says when not every folder is shown", async () => {
    openAt(PATH, {
      ...watching,
      [at("C:\\")]: { body: { path: "C:\\", parent: null, folders: [{ name: "Users", path: "C:\\Users" }], roots: ["C:\\", "D:\\"], truncated: true, problem: null } },
      [at("D:\\")]: { body: { path: "D:\\", parent: null, folders: [], roots: ["C:\\", "D:\\"], truncated: false, problem: null } },
    });
    const form = await openForm();
    fireEvent.change(field(form), { target: { value: "C:\\" } });
    fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
    const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
    expect(await within(browser).findByText("Not every folder is shown: there are too many. Type the path instead.")).toBeTruthy();
    expect(within(browser).queryByRole("button", { name: "Up one folder" })).toBeNull();
    const drives = within(browser).getByRole("group", { name: "Drives" });
    expect(within(drives).getByRole("button", { name: "C:\\" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(within(drives).getByRole("button", { name: "D:\\" }));
    expect(await within(browser).findByText("No folders here.")).toBeTruthy();
  });

  it("offers macOS's own dialog on the Mac the server runs on: it starts at the folder shown and what is chosen fills the field", async () => {
    const { sent } = openAt(PATH, {
      ...watching,
      "GET /api/admin/server": { body: serverState({ folder_dialog: true }) },
      [at("/Volumes")]: listing("/Volumes", "/", []),
      "POST /api/admin/folder-dialog": { body: { dir: "/Volumes/Photo Drive" } },
    });
    const form = await openForm();
    fireEvent.change(field(form), { target: { value: "/Volumes" } });
    fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
    const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
    await within(browser).findByText("No folders here.");
    fireEvent.click(await within(browser).findByRole("button", { name: "Use the Mac's dialog…" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a folder" })).toBeNull());
    expect(field(form).value).toBe("/Volumes/Photo Drive");
    expect(sent).toEqual([
      { url: "/api/admin/folder-dialog", method: "POST", body: { prompt: "Choose the folder whose photos fotela imports.", start: "/Volumes" } },
    ]);
  });

  it("says macOS's dialog waits for a click, and closes it when the folder browser is closed", async () => {
    const abort = vi.spyOn(AbortController.prototype, "abort");
    openAt(PATH, {
      ...watching,
      "GET /api/admin/server": { body: serverState({ folder_dialog: true }) },
      "GET /api/admin/folders": listing("/Users", "/", []),
      "POST /api/admin/folder-dialog": () => new Promise(() => {}),
    });
    const form = await openForm();
    fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
    const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
    fireEvent.click(await within(browser).findByRole("button", { name: "Use the Mac's dialog…" }));
    expect((await within(browser).findByRole("status")).textContent).toBe("The folder dialog is open on this Mac. Click it to choose a folder.");
    expect(abort).not.toHaveBeenCalled();
    fireEvent.click(within(browser).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a folder" })).toBeNull());
    expect(abort).toHaveBeenCalledOnce();
    abort.mockRestore();
  });

  for (const [why, hostname, here] of [
    ["the server is elsewhere or not a Mac", "localhost", false],
    ["the page is reached by another name", "photos.example.org", true],
  ] as const) {
    it(`does not offer macOS's dialog when ${why}`, async () => {
      vi.stubGlobal("location", { ...window.location, hostname });
      const { reads } = openAt(PATH, {
        ...watching,
        "GET /api/admin/server": { body: serverState({ folder_dialog: here }) },
        "GET /api/admin/folders": listing("/srv", "/", ["photos"]),
      });
      const form = await openForm();
      fireEvent.click(within(form).getByRole("button", { name: "Choose…" }));
      const browser = await screen.findByRole("dialog", { name: "Choose a folder" });
      await within(browser).findByRole("button", { name: "photos" });
      await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
      await new Promise((resolve) => setTimeout(resolve, 50));
      expect(within(browser).queryByRole("button", { name: "Use the Mac's dialog…" })).toBeNull();
    });
  }
});

// What whoever runs the server has fixed: the screen shows it and says so, and offers no way to change it.
describe("with every setting fixed", () => {
  const NOTE = "Set by whoever runs this server.";
  const NAMES = ["listen", "backup", "search", "folders", "libraries"];
  const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });
  const watch: Route = {
    body: {
      folders: [
        { dir: "/srv/in", library: "family", delete_after_import: false, reachable: true, notifications: true, last_scan: null, waiting: 0, imported: 0, duplicates: 0, skipped: [], failed: [], problem: null },
      ],
    },
  };
  /** The buttons whose names say they change something fixed. */
  const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

  test("a watched folder is shown, and none is added, changed or removed", async () => {
    openAt("/admin/imports", world({ "GET /api/watch": watch }));
    expect(await screen.findByText(NOTE)).toBeTruthy();
    expect(screen.getByText("/srv/in")).toBeTruthy();
    expect(buttons(/watch|edit|remove/i)).toEqual([]);
    expect(screen.queryAllByRole("checkbox")).toEqual([]);
  });
});
