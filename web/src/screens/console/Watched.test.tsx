import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fill, member, openAt, refusal, serverState } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const PATH = "/settings/watched-folders?library=family";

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

describe("the watched folders section", () => {
  it("shows each folder: its library, the switch, the counts, how changes are noticed and when it was last looked at", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone", { waiting: 2 })] } } });
    await screen.findByText("/mnt/phone");
    const phone = card("/mnt/phone");
    expect(phone.getByText("Into Name family")).toBeTruthy();
    expect(phone.getByText("Files are left in the folder.")).toBeTruthy();
    expect(phone.getByText("4 files imported · 1 already in the library · 2 waiting to stop changing")).toBeTruthy();
    expect(phone.getByText("Changes are noticed at once.")).toBeTruthy();
    expect(phone.getByText(/^Last looked at/).querySelector("time")?.getAttribute("datetime")).toBe("2026-12-04T10:00:00Z");
    expect(phone.getByRole("button", { name: "Delete files after import" })).toBeTruthy();
  });

  it("says when nothing is watched", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [] } } });
    expect(await screen.findByText("No folder is watched.")).toBeTruthy();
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
    expect(nas.getByText("The folder could not be listed at the last look.")).toBeTruthy();
    expect(nas.getByText("the folder is not there")).toBeTruthy();
    expect(nas.getByText("Changes are noticed at the next look, within a minute.")).toBeTruthy();
    fireEvent.click(nas.getByText("1 skipped"));
    expect(nas.getByText("not a photo or video")).toBeTruthy();
    fireEvent.click(nas.getByText("1 could not be imported"));
    expect(nas.getByText("b.jpg").getAttribute("translate")).toBe("no");
  });

  it("adds a folder with its library, the switch and the password, and reads the list until it shows it", async () => {
    const answer = { dir: "/private/mnt/phone", library: "trips", delete_after_import: true };
    const { sent, world, reads } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } }, "POST /api/admin/watch": { status: 201, body: answer } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", " /mnt/phone ");
    fireEvent.change(within(dialog).getByLabelText("Library"), { target: { value: "trips" } });
    fireEvent.click(within(dialog).getByLabelText("Delete files from the folder once they are in the library"));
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

  it("asks for the folder and the password before sending anything", async () => {
    const { sent } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    expect(await within(dialog).findByText("Type the folder.")).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/phone");
    fireEvent.click(within(dialog).getByRole("button", { name: "Watch the folder" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("empties and focuses a wrong password and keeps the folder; keeps all of it on a 409", async () => {
    const { world } = openAt(PATH, { "GET /api/watch": { body: { folders: [] } }, "POST /api/admin/watch": refusal(403, "the password is wrong") });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/phone");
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
    fireEvent.click(card("/mnt/phone").getByRole("button", { name: "Delete files after import" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/^From now on, a file in this folder is deleted/)).toBeTruthy();
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete files after import" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/watch/change", method: "POST", body: { dir: "/mnt/phone", delete_after_import: true, password: "pw" } }]));
    world.routes["GET /api/watch"] = { body: { folders: [folder("/mnt/phone", { delete_after_import: true })] } };
    const keep = await screen.findByRole("button", { name: "Keep files in the folder" }, { timeout: 2000 });
    fireEvent.click(keep);
    await waitFor(() => expect(sent[1]).toEqual({ url: "/api/admin/watch/change", method: "POST", body: { dir: "/mnt/phone", delete_after_import: false } }));
  });

  it("stops watching a folder after asking, and says the photos stay", async () => {
    const { sent, world } = openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } }, "POST /api/admin/watch/remove": { status: 204 } });
    await screen.findByText("/mnt/phone");
    fireEvent.click(card("/mnt/phone").getByRole("button", { name: "Stop watching" }));
    const dialog = await screen.findByRole("dialog", { name: "Stop watching this folder?" });
    expect(within(dialog).getByText(/Photos already imported stay in the library/)).toBeTruthy();
    world.routes["GET /api/watch"] = { body: { folders: [] } };
    fireEvent.click(within(dialog).getByRole("button", { name: "Stop watching" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/watch/remove", method: "POST", body: { dir: "/mnt/phone" } }]));
    expect(await screen.findByText("No folder is watched.")).toBeTruthy();
  });

  it("offers nothing that asks for the password when login is off, and says why", async () => {
    openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } } }, { noLogin: true });
    await screen.findByText("/mnt/phone");
    expect(screen.getByText(/login is off \(--no-login\)/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Watch a folder" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Delete files after import" })).toBeNull();
    expect(screen.getByRole("button", { name: "Stop watching" })).toBeTruthy();
  });

  it("stops reading the list for a change it never shows, and drops the line, after 30 seconds", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout"], shouldAdvanceTime: true });
    const { reads } = openAt(PATH, { "GET /api/watch": { body: { folders: [folder("/mnt/phone")] } }, "POST /api/admin/watch/remove": { status: 204 } });
    await screen.findByText("/mnt/phone");
    fireEvent.click(card("/mnt/phone").getByRole("button", { name: "Stop watching" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Stop watching" }));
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
    expect(await screen.findByText("No folder is watched.")).toBeTruthy();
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

describe("choosing the folder with the system's dialog", () => {
  const watching = { "GET /api/watch": { body: { folders: [] } } };

  it("is offered on the computer fotela runs on: the dialog starts at the folder typed and what is chosen fills the field", async () => {
    const { sent } = openAt(PATH, {
      ...watching,
      "GET /api/admin/server": { body: serverState({ folder_dialog: true }) },
      "POST /api/admin/folder-dialog": { body: { dir: "/Volumes/Photo Drive" } },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", " /Volumes ");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Choose…" }));
    await waitFor(() => expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe("/Volumes/Photo Drive"));
    expect(sent).toEqual([
      { url: "/api/admin/folder-dialog", method: "POST", body: { prompt: "Choose the folder whose photos fotela imports.", start: "/Volumes" } },
    ]);
  });

  it("leaves the field as it was when the dialog is cancelled, and says why when it cannot open", async () => {
    let answer: { status?: number; body: unknown } = { body: { dir: null } };
    openAt(PATH, {
      ...watching,
      "GET /api/admin/server": { body: serverState({ folder_dialog: true }) },
      "POST /api/admin/folder-dialog": () => answer,
    });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/phone");
    const choose = await within(dialog).findByRole("button", { name: "Choose…" });
    fireEvent.click(choose);
    await waitFor(() => expect(choose.hasAttribute("disabled")).toBe(false));
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe("/mnt/phone");
    answer = { status: 409, body: { error: "a folder dialog is open already", code: "conflict" } };
    fireEvent.click(choose);
    expect(await within(dialog).findByText("a folder dialog is open already")).toBeTruthy();
  });

  it("says the dialog waits for a click, and closes it when the form is left", async () => {
    const abort = vi.spyOn(AbortController.prototype, "abort");
    openAt(PATH, {
      ...watching,
      "GET /api/admin/server": { body: serverState({ folder_dialog: true }) },
      "POST /api/admin/folder-dialog": () => new Promise(() => {}),
    });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Choose…" }));
    expect((await within(dialog).findByRole("status")).textContent).toBe("The folder dialog is open on this Mac. Click it to choose a folder.");
    expect(abort).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(abort).toHaveBeenCalledOnce();
    abort.mockRestore();
  });

  it("is not offered to a page reached by another name, whatever the server says", async () => {
    vi.stubGlobal("location", { ...window.location, hostname: "photos.example.org" });
    const { reads } = openAt(PATH, { ...watching, "GET /api/admin/server": { body: serverState({ folder_dialog: true }) } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() => expect(reads["/api/admin/server"]).toBe(1));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(within(dialog).queryByRole("button", { name: "Choose…" })).toBeNull();
  });

  it("is not offered elsewhere: the path is typed", async () => {
    openAt(PATH, { ...watching, "GET /api/admin/server": { body: serverState({ folder_dialog: false }) } });
    fireEvent.click(await screen.findByRole("button", { name: "Watch a folder" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByLabelText("Folder on the server")).toBeTruthy();
    await waitFor(() => expect(within(dialog).queryByRole("button", { name: "Choose…" })).toBeNull());
  });
});
