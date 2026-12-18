import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { createAppRouter } from "../router";

vi.mock("../screens/Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../screens/Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));
vi.mock("../screens/Viewer", () => ({ Viewer: () => <p>viewer</p> }));

const lib = (slug: string) => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level: "owner", uploads: true, dated: 1, undated: 0, trashed: 0 });
const admin = { account_id: "A1", login: "anna", name: "Anna", role: "administrator" };
const member = { ...admin, role: "member" };

type State = Record<string, unknown>;
const base: State = { supported: true, settable: true, external_libraries: [] };
const folderSet: State = { ...base, dir: "/mnt/backup", password: true, external: false };

type Sent = { url: string; method: string; body: unknown };

function open(opts: { state?: State; account?: unknown; folderStatus?: number; folderError?: string } = {}) {
  const sent: Sent[] = [];
  const reads = { backup: 0 };
  const world = { state: opts.state ?? base, readStatus: 200 };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, statusText: "Text" });
      const method = init?.method ?? "GET";
      if (method !== "GET") {
        sent.push({ url, method, body: JSON.parse(String(init?.body)) });
        if (url === "/api/backup/start") return json({}, 202);
        if (opts.folderStatus) return json({ error: opts.folderError ?? "no" }, opts.folderStatus);
        return json({ ...world.state, dir: "/mnt/new", password: false, external: false });
      }
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: opts.account ?? admin });
      if (url === "/api/v1/libraries") return json({ libraries: [lib("family"), lib("trips")] });
      if (url === "/api/backup") {
        reads.backup += 1;
        return world.readStatus === 200 ? json(world.state) : json({ error: "no" }, world.readStatus);
      }
      return json({ error: "unknown" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: ["/settings/backup?library=family"] }));
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { sent, reads, world, client, router };
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** The value of a settings row, found by its label; null when there is no such row. */
const row = (label: string) =>
  within(screen.getByRole("region", { name: "How it is kept" })).queryByText(label, { selector: "span" })?.parentElement?.nextElementSibling?.textContent ?? null;
/** A command, found by what it does. */
const command = (label: string) => screen.queryByText(label, { selector: "dt" })?.nextElementSibling?.textContent ?? null;
const buttons = () => within(screen.getByRole("main")).queryAllByRole("button").map((button) => button.getAttribute("aria-label") ?? button.textContent);
const time = "2026-12-01T10:00:00Z";
const last = { backup_id: "B1", time, complete: true };

const fill = (dialog: HTMLElement, label: string, value: string) => fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });

describe("the backup screen", () => {
  it("says only that this build cannot make backups when it is not supported", async () => {
    open({ state: { supported: false, settable: false, external_libraries: [] } });
    const line = await screen.findByText("This build of fotela cannot make backups.");
    expect(line.closest("main")?.textContent).toBe("BackupThis build of fotela cannot make backups.");
  });

  it.each<[string, State, string, string[]]>([
    ["no folder is set", base, "Not backed up", ["Choose a folder"]],
    ["no folder is set and it cannot be set", { ...base, settable: false }, "Not backed up", []],
    ["no backup was made", folderSet, "No backup yet", ["Back up now", "Change the folder"]],
    ["the last backup is complete", { ...folderSet, last }, "Backed up", ["Back up now", "Change the folder"]],
    ["the last backup is not complete", { ...folderSet, last: { ...last, complete: false } }, "Backup not complete", ["Back up now", "Change the folder"]],
    ["the last attempt failed", { ...folderSet, last, failed: { time, message: "gone" } }, "Last backup failed", ["Back up now", "Change the folder"]],
    ["an attempt failed and no folder is known", { ...base, failed: { time, message: "gone" } }, "Last backup failed", ["Choose a folder"]],
    [
      "a backup runs after a failure",
      { ...folderSet, failed: { time, message: "gone" }, running: { started: time, step: "files", files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 } },
      "Backing up…",
      [],
    ],
  ])("says the one state and offers the one thing to do when %s", async (_, state, title, offered) => {
    open({ state });
    expect(await screen.findByRole("heading", { level: 2, name: title })).toBeTruthy();
    expect(within(screen.getByRole("main")).getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent)).toEqual([title, "How it is kept"]);
    expect(buttons()).toEqual(offered);
  });

  it("says that an administrator must log in when the folder cannot be set", async () => {
    open({ state: { ...base, settable: false } });
    expect(await screen.findByText("Log in as an administrator to set it up.")).toBeTruthy();
  });

  it("says when a complete backup was made, with the exact moment at hand", async () => {
    open({ state: { ...folderSet, last } });
    await screen.findByRole("heading", { name: "Backed up" });
    const when = screen.getByRole("main").querySelector("time");
    expect(when?.getAttribute("datetime")).toBe(time);
    expect(when?.title).toContain("2026");
    expect(when?.textContent).not.toBe(when?.title);
    expect(screen.queryByText("Show files")).toBeNull();
  });

  it.each([
    ["no folder is set", base],
    ["a folder is set", folderSet],
  ])("says that backups are manual, stay on this server and are kept when %s", async (_, state) => {
    open({ state });
    await screen.findByRole("heading", { name: "Backup" });
    expect(row("Schedule")).toBe("Manual only");
    expect(row("Cloud, SFTP")).toBe("Not supported");
    expect(row("Old backups")).toBe("Kept");
  });

  it("says where a backup can go, and nothing of a password or commands, when no folder is set", async () => {
    open({ state: { ...base, external_libraries: ["trips"] } });
    await screen.findByRole("heading", { name: "Backup" });
    expect(row("Folder")).toBe("Local folder or drive");
    expect(row("Password")).toBeNull();
    expect(row("External libraries")).toBeNull();
    expect(screen.queryByText("Restore or clean up")).toBeNull();
  });

  it("shows the folder, its password and whether external libraries are included when a folder is set", async () => {
    open({ state: { ...folderSet, external_libraries: ["trips"] } });
    expect((await screen.findByText("/mnt/backup")).getAttribute("translate")).toBe("no");
    expect(row("Password")).toBe("On");
    expect(row("External libraries")).toBe("Not included");
  });

  it("says that a backup has no password and includes external libraries", async () => {
    open({ state: { ...folderSet, password: false, external_libraries: ["trips"], external: true } });
    await screen.findByText("/mnt/backup");
    expect(row("Password")).toBe("Off");
    expect(row("External libraries")).toBe("Included");
  });

  it("has no row for external libraries when there are none", async () => {
    open({ state: folderSet });
    await screen.findByText("/mnt/backup");
    expect(row("External libraries")).toBeNull();
  });

  it.each<[string, State, string, string]>([
    [
      "no password",
      { ...folderSet, password: false },
      'fotela backup restore --from "/mnt/backup" "<new folder>"',
      'fotela backup prune --from "/mnt/backup" --apply',
    ],
    [
      "a password",
      folderSet,
      'fotela backup restore --from "/mnt/backup" "<new folder>" --password-stdin',
      'fotela backup prune --from "/mnt/backup" --apply --password-stdin',
    ],
    [
      "external libraries included",
      { ...folderSet, password: false, external: true, external_libraries: ["trips"] },
      'fotela backup restore --from "/mnt/backup" "<new folder>" --external-to "<folder>"',
      'fotela backup prune --from "/mnt/backup" --apply',
    ],
    ...['"', "$", "`", "!"].map((sign): [string, State, string, string] => [
      `${sign} in the path`,
      { ...folderSet, password: false, dir: `/mnt/a${sign}b` },
      'fotela backup restore --from "<backup folder>" "<new folder>"',
      'fotela backup prune --from "<backup folder>" --apply',
    ]),
  ])("gives the commands that restore and clean up, closed at first, with %s", async (_, state, restore, prune) => {
    open({ state });
    const details = (await screen.findByText("Restore or clean up")).closest("details")!;
    expect(details.open).toBe(false);
    expect(command("Restore to a new folder")).toBe(restore);
    expect(command("Delete backups over 30 days old")).toBe(prune);
  });

  it("starts a backup and reads the state again at once", async () => {
    const { sent, reads } = open({ state: folderSet });
    fireEvent.click(await screen.findByRole("button", { name: "Back up now" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/backup/start", method: "POST", body: {} }]));
    await waitFor(() => expect(reads.backup).toBe(2));
  });

  it("shows a progress bar with a name and a value while it runs, and no buttons", async () => {
    open({ state: { ...folderSet, running: { started: "2026-12-01T10:00:00Z", step: "files", files_done: 1, files_total: 4, bytes_done: 500, bytes_total: 2000 } } });
    const bar = await screen.findByRole("progressbar", { name: "Progress of the backup" });
    expect(bar.getAttribute("value")).toBe("500");
    expect(bar.getAttribute("max")).toBe("2000");
    const numbers = screen.getByText(/ of 2 kB/);
    expect(numbers.hasAttribute("data-format")).toBe(true);
    expect(numbers.textContent).toContain("500");
    expect(buttons()).toEqual([]);
  });

  it("shows an indeterminate bar while the total is not known", async () => {
    open({ state: { ...folderSet, running: { started: "2026-12-01T10:00:00Z", step: "cut", files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 } } });
    const bar = await screen.findByRole("progressbar", { name: "Progress of the backup" });
    expect(bar.hasAttribute("value")).toBe(false);
  });

  it("reads the state every 2 seconds while it runs and not otherwise", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const running = { started: "2026-12-01T10:00:00Z", step: "files", files_done: 0, files_total: 0, bytes_done: 1, bytes_total: 2 };
    const { reads, world } = open({ state: { ...folderSet, running } });
    await screen.findByRole("progressbar");
    const before = reads.backup;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(reads.backup).toBe(before + 1);
    world.state = folderSet;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    await screen.findByRole("button", { name: "Back up now" });
    const after = reads.backup;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(reads.backup).toBe(after);
  });

  it("shows how many files were not copied, which ones in a closed list, and the libraries left out", async () => {
    const problems = [
      { library: "family", asset_id: "X1", file: "2020/01/a.jpg", wrong: "missing" },
      { library: "gone", file: "b.jpg", wrong: "damaged" },
      { file: "c.jpg", wrong: "unreadable" },
    ];
    const state = { ...folderSet, external: true, external_libraries: ["trips"] };
    open({ state: { ...state, last: { ...last, complete: false, problems, problem_count: 250, not_covered: ["trips", "old"] } } });
    expect(await screen.findByText("250 files could not be copied")).toBeTruthy();
    const details = screen.getByText("Show files").closest("details")!;
    expect(details.open).toBe(false);
    const list = within(details);
    expect(list.getByText("Showing 3 of 250")).toBeTruthy();
    expect(list.getByText("Name family")).toBeTruthy();
    expect(list.getByText("gone")).toBeTruthy();
    expect(list.getByText("2020/01/a.jpg").getAttribute("translate")).toBe("no");
    for (const word of ["missing", "damaged", "could not be read"]) expect(list.getByText(word)).toBeTruthy();
    const trips = within(screen.getByRole("main")).getByText("Name trips");
    expect(trips.getAttribute("translate")).toBe("no");
    expect(trips.closest("p")?.textContent).toBe("Not included: Name trips, old");
  });

  it("counts the files listed when the server gives no count, and says one file as one", async () => {
    open({ state: { ...folderSet, last: { ...last, complete: false, problems: [{ file: "c.jpg", wrong: "missing" }] } } });
    expect(await screen.findByText("1 file could not be copied")).toBeTruthy();
    expect(screen.queryByText(/^Showing/)).toBeNull();
  });

  it("says when an incomplete backup was made when no file is known to be missing", async () => {
    open({ state: { ...folderSet, last: { ...last, complete: false, problem_count: 0 } } });
    await screen.findByRole("heading", { name: "Backup not complete" });
    expect(screen.getByRole("main").querySelector("time")?.getAttribute("datetime")).toBe(time);
  });

  it("leaves the libraries left out to the row when external libraries are not included", async () => {
    open({ state: { ...folderSet, external_libraries: ["trips"], last: { ...last, not_covered: ["trips"] } } });
    await screen.findByRole("heading", { name: "Backed up" });
    expect(row("External libraries")).toBe("Not included");
    expect(within(screen.getByRole("main")).queryByText("Name trips")).toBeNull();
  });

  it("shows when an attempt failed and the server's message", async () => {
    open({ state: { ...folderSet, failed: { time, message: "the folder is not there" } } });
    expect((await screen.findByText("the folder is not there")).getAttribute("lang")).toBe("en");
    expect(screen.getByRole("main").querySelector("time")?.getAttribute("datetime")).toBe(time);
  });

  it("keeps what is shown when a later reading fails", async () => {
    const { client, world } = open({ state: folderSet });
    await screen.findByText("/mnt/backup");
    world.readStatus = 500;
    await act(async () => {
      await client.refetchQueries({ queryKey: ["backup"] });
    });
    expect(screen.getByText("/mnt/backup")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Back up now" })).toBeTruthy();
  });

  it("offers to try again when the first reading fails", async () => {
    const { world } = open({ state: folderSet });
    world.readStatus = 500;
    expect(await screen.findByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = open({ account: member, state: folderSet });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads.backup).toBe(0);
  });

  it("leaves the screen when the server answers 403", async () => {
    const { router, world } = open();
    world.readStatus = 403;
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });
});

describe("the backup folder dialog", () => {
  it("sends the folder, the choice and the person's password, and the backup password only when typed", async () => {
    const { sent } = open({ state: { ...base, external_libraries: ["trips"] } });
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", " /mnt/backup ");
    fireEvent.click(within(dialog).getByLabelText("Include external libraries"));
    fill(dialog, "Your password", "my password");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/backup/folder", method: "POST", body: { dir: "/mnt/backup", external: true, password: "my password" } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("offers the external choice only when there are external libraries, off, and sends false without it", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Include external libraries")).toBeNull();
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect((sent[0]!.body as { external: boolean }).external).toBe(false);
  });

  it("sends the backup password when it is typed twice", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("If you lose it, the backup cannot be opened.")).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Backup password (optional)", "long enough");
    fill(dialog, "Backup password again", "long enough");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.body).toEqual({ dir: "/mnt/b", external: false, password: "pw", backup_password: "long enough" });
  });

  it("checks the form before sending anything", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
    const dialog = await screen.findByRole("dialog");
    const save = () => fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    save();
    expect(await within(dialog).findByText("Type the folder.")).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Backup password (optional)", "long enough");
    fill(dialog, "Backup password again", "different");
    save();
    expect(await within(dialog).findByText("The two backup passwords are not the same.")).toBeTruthy();
    fill(dialog, "Backup password (optional)", "short");
    fill(dialog, "Backup password again", "short");
    save();
    expect(await within(dialog).findByText("A backup password needs at least 8 characters.")).toBeTruthy();
    fill(dialog, "Backup password (optional)", "");
    fill(dialog, "Backup password again", "");
    save();
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("is filled from the folder that is set, with the passwords empty, and says the backup password can be left empty", async () => {
    open({ state: { ...folderSet, external_libraries: ["trips"], external: true } });
    fireEvent.click(await screen.findByRole("button", { name: "Change the folder" }));
    const dialog = await screen.findByRole("dialog");
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe("/mnt/backup");
    expect((within(dialog).getByLabelText("Include external libraries") as HTMLInputElement).checked).toBe(true);
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("");
    expect(within(dialog).getByText(/Leave empty to keep the current one\./)).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/other");
    expect(within(dialog).queryByText(/Leave empty to keep/)).toBeNull();
  });

  it("shows the server's words for a wrong password, empties and focuses that field and keeps the rest", async () => {
    open({ folderStatus: 403, folderError: "the password is wrong" });
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Backup password (optional)", "long enough");
    fill(dialog, "Backup password again", "long enough");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    fill(dialog, "Your password", "wrong one");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe("/mnt/b");
    expect((within(dialog).getByLabelText("Backup password (optional)") as HTMLInputElement).value).toBe("long enough");
    expect((within(dialog).getByLabelText("Backup password again") as HTMLInputElement).value).toBe("long enough");
  });

  it("keeps the password typed when the server refuses for another reason", async () => {
    open({ folderStatus: 409, folderError: "a backup is running" });
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a backup is running");
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("pw");
  });
});
