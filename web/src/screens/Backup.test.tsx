import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, test, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { createAppRouter } from "../router";
import { resources, serverState, openAt, type Route } from "./console/world.test-helper";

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
type Answer = { status: number; body?: unknown };

function open(opts: { state?: State; account?: unknown; folderStatus?: number; folderError?: string; list?: State; look?: State; jobs?: State; encrypted?: boolean; server?: State; copy?: () => Answer | Promise<Answer> } = {}) {
  const sent: Sent[] = [];
  const reads = { backup: 0 };
  const world = { state: opts.state ?? base, readStatus: 200, list: opts.list ?? { looking: false, backups: [] }, look: opts.look ?? {}, jobs: opts.jobs ?? { last: {} }, free: 900e9 };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, statusText: "Text" });
      const method = init?.method ?? "GET";
      if (method !== "GET") {
        sent.push({ url, method, body: JSON.parse(String(init?.body)) });
        if (url === "/api/backup/copy" && opts.copy) {
          const answer = await opts.copy();
          return json(answer.body ?? {}, answer.status);
        }
        if (url === "/api/backup/start") return json({}, 202);
        if (url !== "/api/backup/folder" && !opts.folderStatus) return json({}, 202);
        if (opts.folderStatus) return json({ error: opts.folderError ?? "no" }, opts.folderStatus);
        return json({ ...world.state, dir: "/mnt/new", password: false, external: false });
      }
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: opts.account ?? admin });
      if (url === "/api/v1/libraries") return json({ libraries: [lib("family"), lib("trips")] });
      if (url === "/api/admin/server" && (opts.encrypted || opts.server)) return json(serverState({ mode: "encrypted", ...opts.server }));
      if (url === "/api/backup/backups") return json(world.list);
      if (url === "/api/backup/look") return json(world.look);
      if (url === "/api/admin/jobs") return json(world.jobs);
      if (url.startsWith("/api/admin/folders?path=")) return json({ path: "/mnt", parent: "/", folders: [], roots: ["/"], truncated: false, free: world.free, problem: null });
      if (url === "/api/backup") {
        reads.backup += 1;
        return world.readStatus === 200 ? json(world.state) : json({ error: "no" }, world.readStatus);
      }
      return json({ error: "unknown" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: ["/admin/backup?library=family"] }));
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

/** The value of a row of "Where it goes", found by its label; null when there is no such row. */
const row = (label: string) =>
  within(screen.getByRole("region", { name: "Where it goes" })).queryByText(label, { selector: "span" })?.parentElement?.nextElementSibling?.textContent ?? null;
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

  it.each<[string, State, string | RegExp, string[]]>([
    ["no folder is set", base, "Nothing is backed up", ["Choose a folder…"]],
    ["no folder is set and it cannot be set", { ...base, settable: false }, "Nothing is backed up", []],
    ["no backup was made", folderSet, "No backup has been made yet", ["Back up now", "Change the folder"]],
    ["the last backup is complete", { ...folderSet, last }, /^Backed up .+/, ["Back up now", "Change the folder"]],
    ["the last backup is not complete", { ...folderSet, last: { ...last, complete: false } }, "The last backup is not complete", ["Put back missing files…", "Back up now", "Change the folder"]],
    ["the last attempt failed", { ...folderSet, last, failed: { time, message: "gone" } }, "The last backup failed", ["Back up now", "Change the folder"]],
    ["an attempt failed and no folder is known", { ...base, failed: { time, message: "gone" } }, "The last backup failed", ["Choose a folder…"]],
    [
      "a backup runs after a failure",
      { ...folderSet, failed: { time, message: "gone" }, running: { started: time, step: "files", files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 } },
      "Backing up…",
      [],
    ],
  ])("says the one state and offers the one thing to do when %s", async (_, state, title, offered) => {
    open({ state });
    expect(await screen.findByRole("heading", { level: 2, name: title })).toBeTruthy();
    const [, ...groups] = within(screen.getByRole("main")).getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent);
    expect(groups).toEqual(state["dir"] === undefined ? ["What a backup has", "Where it goes"] : ["Backups", "Where it goes"]);
    expect(buttons()).toEqual(offered);
  });

  it("says that an administrator must log in when the folder cannot be set", async () => {
    open({ state: { ...base, settable: false } });
    expect(await screen.findByText("Log in as an administrator to set it up.")).toBeTruthy();
  });

  it("says when a complete backup was made, with the exact moment at hand", async () => {
    open({ state: { ...folderSet, last } });
    await screen.findByRole("heading", { name: /^Backed up / });
    const when = screen.getByRole("main").querySelector("time");
    expect(when?.getAttribute("datetime")).toBe(time);
    expect(when?.parentElement?.title).toContain("2026");
    expect(when?.textContent).not.toBe(when?.parentElement?.title);
    expect(screen.queryByRole("region", { name: "Could not be copied" })).toBeNull();
  });

  it.each([
    ["no folder is set", base],
    ["a folder is set", folderSet],
  ])("says that a backup is made by hand and that old ones are kept when %s", async (_, state) => {
    open({ state });
    expect(await screen.findByText("A backup is made when you press the button. Old ones are kept until you delete them.")).toBeTruthy();
  });

  it("says what a backup has only before the first folder is chosen", async () => {
    open({ state: base });
    const group = await screen.findByRole("region", { name: "What a backup has" });
    for (const words of ["Every photo and video, with albums, tags and names", "Accounts, and who can see what", "Only what is new is copied each time"]) {
      expect(within(group).getByText(words)).toBeTruthy();
    }
    cleanup();
    open({ state: folderSet });
    await screen.findByText("/mnt/backup");
    expect(screen.queryByRole("region", { name: "What a backup has" })).toBeNull();
  });

  it.each<[string, State, string]>([
    ["no library was left out", { ...folderSet, last }, "Everything on this server, into /mnt/backup"],
    ["the backup left libraries out", { ...folderSet, external: true, external_libraries: ["trips"], last: { ...last, not_covered: ["trips"] } }, "Into /mnt/backup"],
    ["external libraries are not included", { ...folderSet, external_libraries: ["trips"], last }, "Into /mnt/backup"],
  ])("says where a complete backup went, and that it has everything only when %s", async (_, state, said) => {
    open({ state });
    const heading = await screen.findByRole("heading", { name: /^Backed up / });
    expect(heading.nextElementSibling?.textContent).toBe(said);
  });

  it("says where a backup can go, and nothing of a password or commands, when no folder is set", async () => {
    open({ state: { ...base, external_libraries: ["trips"] } });
    await screen.findByRole("heading", { name: "Backup" });
    expect(row("Folder")).toBe("Local folder or drive");
    expect(row("Backup password")).toBeNull();
    expect(row("External libraries")).toBeNull();
    expect(screen.queryByText("Delete old backups")).toBeNull();
  });

  it("shows the folder, its password and whether external libraries are included when a folder is set", async () => {
    open({ state: { ...folderSet, external_libraries: ["trips"] } });
    expect((await screen.findByText("/mnt/backup")).getAttribute("translate")).toBe("no");
    expect(row("Backup password")).toBe("On");
    expect(row("External libraries")).toBe("Not included");
  });

  it("says that a backup has no password and includes external libraries", async () => {
    open({ state: { ...folderSet, password: false, external_libraries: ["trips"], external: true } });
    await screen.findByText("/mnt/backup");
    expect(row("Backup password")).toBe("Off");
    expect(row("External libraries")).toBe("Included");
  });

  it("says on an encrypted library what opens a backup without a password", async () => {
    open({ encrypted: true, state: { ...folderSet, password: false, external_libraries: ["trips"] } });
    expect(await screen.findByText("The backup is encrypted. It opens with this library's passphrase.")).toBeTruthy();
    expect(screen.queryByText("Their photos are encrypted only by the backup password.")).toBeNull();
  });

  it("says on an encrypted library what protects the photos of external ones", async () => {
    open({ encrypted: true, state: { ...folderSet, external_libraries: ["trips"], external: true } });
    expect(await screen.findByText("Their photos are encrypted only by the backup password.")).toBeTruthy();
    expect(screen.queryByText(/It opens with this library's passphrase/)).toBeNull();
  });

  it("has no row for external libraries when there are none", async () => {
    open({ state: folderSet });
    await screen.findByText("/mnt/backup");
    expect(row("External libraries")).toBeNull();
  });

  it.each<[string, State, string]>([
    ["no password", { ...folderSet, password: false }, 'fotela backup prune --from "/mnt/backup" --apply'],
    ["a password", folderSet, 'fotela backup prune --from "/mnt/backup" --apply --password-stdin'],
    ...['"', "$", "`", "!"].map((sign): [string, State, string] => [
      `${sign} in the path`,
      { ...folderSet, password: false, dir: `/mnt/a${sign}b` },
      'fotela backup prune --from "<backup folder>" --apply',
    ]),
  ])("gives the command that cleans up, closed at first, with %s", async (_, state, prune) => {
    open({ state });
    const details = (await screen.findByText("Delete old backups")).closest("details")!;
    expect(details.open).toBe(false);
    expect(details.querySelector("code")?.textContent).toBe(prune);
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

  it("shows no longer, after a while, a backup that was pruned elsewhere", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const one = (id: string, at: string) => ({ backup_id: id, time: at, complete: true });
    const { world } = open({ state: { ...folderSet, last }, list: { looking: false, backups: [one("B1", time), one("B0", "2026-10-01T10:00:00Z")] } });
    const group = await screen.findByRole("region", { name: "Backups" });
    await waitFor(() => expect(within(group).getAllByRole("listitem")).toHaveLength(2));
    world.list = { looking: false, backups: [one("B1", time)] };
    await act(async () => {
      await vi.advanceTimersByTimeAsync(46_000);
    });
    await waitFor(() => expect(within(group).getAllByRole("listitem")).toHaveLength(1));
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

  it("shows five of six files that could not be copied, and the rest once all are asked for", async () => {
    const problems = [1, 2, 3, 4, 5, 6].map((n) => ({ file: `${n}.jpg`, wrong: "missing" }));
    open({ state: { ...folderSet, last: { ...last, complete: false, problems, problem_count: 6 } } });
    const group = await screen.findByRole("region", { name: "Could not be copied" });
    const details = within(group).getByText("Show all 6").closest("details")!;
    expect(details.open).toBe(false);
    expect(within(details).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["6.jpgmissing"]);
    expect(within(group).getAllByRole("listitem").filter((item) => !details.contains(item))).toHaveLength(5);
    expect(screen.queryByText(/^Showing/)).toBeNull();
  });

  it("shows how many files were not copied, which ones, and the libraries left out", async () => {
    const problems = [
      { library: "family", asset_id: "X1", file: "2020/01/a.jpg", wrong: "missing" },
      { library: "gone", file: "b.jpg", wrong: "damaged" },
      { file: "c.jpg", wrong: "unreadable" },
    ];
    const state = { ...folderSet, external: true, external_libraries: ["trips"] };
    open({ state: { ...state, last: { ...last, complete: false, problems, problem_count: 250, not_covered: ["trips", "old"] } } });
    expect(await screen.findByText("250 files could not be copied")).toBeTruthy();
    const list = within(screen.getByRole("region", { name: "Could not be copied" }));
    expect(screen.queryByText(/^Show all/)).toBeNull();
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
    await screen.findByRole("heading", { name: "The last backup is not complete" });
    expect(screen.getByRole("main").querySelector("time")?.getAttribute("datetime")).toBe(time);
  });

  it("leaves the libraries left out to the row when external libraries are not included", async () => {
    open({ state: { ...folderSet, external_libraries: ["trips"], last: { ...last, not_covered: ["trips"] } } });
    await screen.findByRole("heading", { name: /^Backed up / });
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
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", " /mnt/backup ");
    fireEvent.click(within(dialog).getByLabelText("Include external libraries"));
    fill(dialog, "Your password", "my password");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/backup/folder", method: "POST", body: { dir: "/mnt/backup", external: true, password: "my password" } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("asks on an encrypted library for a backup password before external libraries are included", async () => {
    const { sent } = open({ encrypted: true, state: { ...base, external_libraries: ["trips"] } });
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/b");
    fireEvent.click(within(dialog).getByLabelText("Include external libraries"));
    expect(await within(dialog).findByText("Their photos are encrypted only by the backup password.")).toBeTruthy();
    fill(dialog, "Your password", "pw");
    const save = () => fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    save();
    expect(await within(dialog).findByText("Set a backup password to include external libraries.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fill(dialog, "Backup password (optional)", "long enough");
    fill(dialog, "Backup password again", "long enough");
    save();
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.body).toEqual({ dir: "/mnt/b", external: true, password: "pw", backup_password: "long enough" });
  });

  it("includes external libraries on an encrypted library in the folder that has a password already", async () => {
    const { sent } = open({ encrypted: true, state: { ...folderSet, external_libraries: ["trips"] } });
    fireEvent.click(await screen.findByRole("button", { name: "Change the folder" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByLabelText("Include external libraries"));
    await within(dialog).findByText("Their photos are encrypted only by the backup password.");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
  });

  it("offers the external choice only when there are external libraries, off, and sends false without it", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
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
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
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
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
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
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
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
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a backup is running");
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("pw");
  });
});

const oneBackup = (n: number, more: State = {}): State => ({
  backup_id: `B${n}`,
  time: `2026-12-0${n}T10:00:00Z`,
  complete: true,
  figures: { files: 10, bytes: 118.4e9, added: n * 1e6, seconds: 41 },
  ...more,
});
const listed = (backups: State[], more: State = {}): State => ({ looking: false, backups, bytes: 121e9, disk: { total: 2e12, free: 1.2e12 }, ...more });
const group = () => within(screen.getByRole("region", { name: "Backups" }));
const ended = { started: time, finished: "2026-12-01T10:05:00Z", ok: true, summary: "said by the server" };

describe("the list of backups", () => {
  it("shows the room they take and what each one added, never its whole size", async () => {
    open({ state: folderSet, list: listed([oneBackup(2), oneBackup(1, { complete: false })]) });
    expect(await screen.findByText("2 MB added")).toBeTruthy();
    expect(group().getByText(/121 GB used by all 2 backups · 1.2 TB free of 2 TB/)).toBeTruthy();
    expect(group().getAllByText("Took 0:41")).toHaveLength(2);
    expect(group().getAllByText("Not complete")).toHaveLength(1);
    expect(screen.queryByText(/118/)).toBeNull();
  });

  it("shows the newest five until all are asked for", async () => {
    open({ state: folderSet, list: listed([7, 6, 5, 4, 3, 2, 1].map((n) => oneBackup(n))) });
    fireEvent.click(await screen.findByRole("button", { name: "Show all 7" }));
    expect(group().getAllByText(/added$/)).toHaveLength(7);
    expect(screen.queryByRole("button", { name: /^Show all/ })).toBeNull();
  });

  it("says that it is being read, that there is none, and why it cannot be read", async () => {
    const { world, client } = open({ state: folderSet, list: { looking: true } });
    expect(await screen.findByText("Reading the backups…")).toBeTruthy();
    world.list = { looking: false, backups: [] };
    await act(() => client.refetchQueries({ queryKey: ["backup", "list"] }));
    expect(await screen.findByText("Backups are listed here once the first is made.")).toBeTruthy();
    world.list = { looking: false, backups: [], problem: "the drive is gone" };
    await act(() => client.refetchQueries({ queryKey: ["backup", "list"] }));
    expect((await screen.findByText("the drive is gone")).getAttribute("lang")).toBe("en");
  });
});

describe("restoring", () => {
  const openDialog = async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
    return screen.findByRole("dialog", { name: "Restore" });
  };

  it("looks for missing files first, and reads every file only when asked", async () => {
    const { sent } = open({ state: folderSet, list: listed([oneBackup(1)]) });
    const dialog = await openDialog();
    expect((within(dialog).getByLabelText("Put back missing files") as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(dialog).getByLabelText("Read every file"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Look for missing files" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/backup/look", method: "POST", body: { full: true } }]));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("copies the newest complete backup unless another is chosen, with the second folder only when it is typed", async () => {
    const external = { libraries: ["trips"], bytes: 18.2e9 };
    const { sent } = open({ state: folderSet, list: listed([oneBackup(3, { complete: false }), oneBackup(2, { external }), oneBackup(1)]) });
    const dialog = await openDialog();
    fireEvent.click(within(dialog).getByLabelText("Copy to a new folder"));
    expect((within(dialog).getByLabelText("Backup") as HTMLSelectElement).value).toBe("B2");
    expect(within(dialog).getByText("This backup holds files of Name trips, 18.2 GB. Left empty, they are not restored.")).toBeTruthy();
    fill(dialog, "New folder on the server", "/mnt/copy");
    expect(await within(dialog).findByText("Needs 100.2 GB · 900 GB free")).toBeTruthy();
    fill(dialog, "Your password", "pw");
    fill(dialog, "Backup", "B1");
    expect(within(dialog).queryByLabelText("Folder for external libraries (optional)")).toBeNull();
    fill(dialog, "Backup", "B2");
    fireEvent.click(within(dialog).getByRole("button", { name: "Make the copy" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/backup/copy", method: "POST", body: { backup_id: "B2", dir: "/mnt/copy", password: "pw" } }]));
  });

  it("sends nothing without a folder, a password or the room for it", async () => {
    const { sent, world } = open({ state: folderSet, list: listed([oneBackup(1)]) });
    world.free = 1e9;
    const dialog = await openDialog();
    fireEvent.click(within(dialog).getByLabelText("Copy to a new folder"));
    const make = () => fireEvent.click(within(dialog).getByRole("button", { name: "Make the copy" }));
    make();
    expect(await within(dialog).findByText("Type the folder.")).toBeTruthy();
    fill(dialog, "New folder on the server", "/mnt/copy");
    make();
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    await within(dialog).findByText(/ · 1 GB free$/);
    make();
    expect(await within(dialog).findByText("There is not enough room in that folder.")).toBeTruthy();
    expect(sent).toEqual([]);
  });

  it("empties and focuses a wrong password, and keeps the folder", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), folderStatus: 403, folderError: "the password is wrong" });
    const dialog = await openDialog();
    fireEvent.click(within(dialog).getByLabelText("Copy to a new folder"));
    fill(dialog, "New folder on the server", "/mnt/copy");
    fill(dialog, "Your password", "no");
    fireEvent.click(within(dialog).getByRole("button", { name: "Make the copy" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("New folder on the server") as HTMLInputElement).value).toBe("/mnt/copy");
  });

  it("offers only putting back where no password can be asked", async () => {
    open({ state: { ...folderSet, settable: false }, list: listed([oneBackup(1)]) });
    const dialog = await openDialog();
    expect((within(dialog).getByLabelText("Copy to a new folder") as HTMLInputElement).disabled).toBe(true);
  });

  it("shows how far a job is, in bytes while it copies, and starts nothing else meanwhile", async () => {
    const running = { kind: "copy", started: time, step: "copy", progress: { done: 41.2e9, total: 118.4e9 } };
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { running, last: {} } });
    expect((await screen.findByRole("progressbar", { name: "Copying a backup" })).getAttribute("max")).toBe("118400000000");
    expect(screen.getByText("41.2 GB of 118.4 GB")).toBeTruthy();
    for (const name of ["Restore…", "Back up now"]) expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows a putting back with its progress and holds back restoring and the folder, not a backup", async () => {
    const beside = { kind: "put_back", started: time, progress: { done: 3, total: 12 } };
    const { sent } = open({ state: { ...folderSet, last: { ...last, complete: false } }, list: listed([oneBackup(1)]), jobs: { beside, last: {} } });
    expect((await screen.findByRole("progressbar", { name: "Putting back missing files" })).getAttribute("max")).toBe("12");
    expect(screen.getByText("3 of 12")).toBeTruthy();
    const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
    for (const name of ["Restore…", "Put back missing files…", "Change the folder"]) expect(button(name).disabled).toBe(true);
    expect(button("Back up now").disabled).toBe(false);
    fireEvent.click(button("Back up now"));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/backup/start", method: "POST", body: {} }]));
  });

  it("shows a backup that runs beside a putting back, both of them", async () => {
    const state = { ...folderSet, running: { started: time, step: "files", files_done: 1, files_total: 4, bytes_done: 500, bytes_total: 2000 } };
    const running = { kind: "backup", started: time, progress: { done: 500, total: 2000 } };
    const beside = { kind: "put_back", started: time, progress: { done: 3, total: 12 } };
    open({ state, list: listed([oneBackup(1)]), jobs: { running, beside, last: {} } });
    expect(await screen.findByRole("progressbar", { name: "Putting back missing files" })).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "Progress of the backup" })).toBeTruthy();
  });

  it("shows what a look found, then puts back what is in a backup", async () => {
    const files = [
      { library: "family", file: "originals/family/a.mov", wrong: "missing" },
      { library: "family", file: "originals/family/b.jpg", wrong: "damaged", backup: time },
    ];
    const look = { look_id: "L1", time, full: false, count: 13, damaged: 1, held: 12, files };
    const { sent } = open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { look: ended } }, look });
    expect(await screen.findByRole("heading", { name: "13 files are missing or damaged" })).toBeTruthy();
    expect(screen.getByText("12 in a backup · 1 not in any")).toBeTruthy();
    expect(screen.getByText("Showing 2 of 13")).toBeTruthy();
    expect(screen.getByText("not in any backup")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Put back 12 files" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/backup/put-back", method: "POST", body: { look_id: "L1" } }]));
  });

  it("says which photos come back without their albums, tags and names, before and after", async () => {
    const files = [{ library: "family", file: "originals/family/c.jpg", wrong: "unlisted", remade: "bare" }];
    const look = { look_id: "L1", time, full: false, count: 4, damaged: 0, held: 1, remade: 2, bare: 1, again: 1, files };
    const { sent } = open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { look: ended } }, look });
    expect(await screen.findByText("1 in a backup · 2 to be made again from the photo · 1 not in any")).toBeTruthy();
    expect(screen.getByText("1 photo comes back without its albums, tags and names: no backup has them.")).toBeTruthy();
    expect(screen.getByText(/^1 photo in a backup is in the library again/)).toBeTruthy();
    expect(screen.getByText(/its metadata is gone · made again from the photo/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Put back 3 files" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    cleanup();
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { put_back: { ...ended, findings: { done: 3, bare: 1, left: [], left_count: 0 } } } } });
    expect(await screen.findByText("1 photo came back without its albums, tags and names.")).toBeTruthy();
  });

  it("puts the end of a job away when it was read", async () => {
    const findings = { done: 12, left: [{ library: "family", file: "originals/family/a.mov", why: "in no backup" }], left_count: 1 };
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { look: { ...ended, finished: time }, put_back: { ...ended, ok: false, findings } } } });
    expect(await screen.findByRole("heading", { name: "12 files put back" })).toBeTruthy();
    expect(screen.getByText("1 file is still missing or damaged")).toBeTruthy();
    expect(screen.getByText("in no backup")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: "12 files put back" })).toBeNull());
  });

  it("says where a copy is, what is off in it and how to open it", async () => {
    const findings = { dir: "/mnt/copy", external_dir: null, time, complete: true, made: true, not_checked: null, errors: 0, watched: 1, listening_set_aside: true, external_not_restored: ["trips"] };
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { copy: { ...ended, findings } } } });
    expect(await screen.findByRole("heading", { name: "The copy is ready" })).toBeTruthy();
    expect(screen.getByText("Every file was checked. Its watched folders and network address are switched off. Files not restored, from external libraries: Name trips.")).toBeTruthy();
    expect(screen.getByText('fotela --data "/mnt/copy" serve')).toBeTruthy();
  });

  it("says that a copy uses neither the search helper nor the photo workers of the original", async () => {
    const findings = { dir: "/mnt/copy", time, complete: true, made: true, errors: 0, search_helper_set_aside: true, workers_set_aside: true };
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { copy: { ...ended, findings } } } });
    expect(await screen.findByText("Every file was checked. It does not use the shared search helper of the original. It does not use the photo workers of the original.")).toBeTruthy();
  });

  it("gives the server's words when a copy was not finished", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { last: { copy: { ...ended, ok: false, findings: { dir: "/mnt/copy", time } } } } });
    expect(await screen.findByRole("heading", { name: "The copy was not finished" })).toBeTruthy();
    expect(screen.getByText("said by the server")).toBeTruthy();
  });
});

const secret = "s3cr3t-KEY/value";
const into = (more: State = {}) => listed([oneBackup(1, { originals_bytes: 100e9, ...more })], { into_storage: true });
const field = (dialog: HTMLElement, label: string) => within(dialog).getByLabelText(label) as HTMLInputElement;
const press = (dialog: HTMLElement, name: string) => fireEvent.click(within(dialog).getByRole("button", { name }));

/** The dialog on its first step, the storage chosen and the folder typed. */
async function toStorage() {
  fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(within(dialog).getByLabelText("Copy to a new folder"));
  fireEvent.click(within(dialog).getByLabelText("In an S3 storage"));
  fill(dialog, "New folder on the server", "/mnt/copy");
  return dialog;
}

function fillStorage(dialog: HTMLElement) {
  fill(dialog, "Address", " https://s3.example.com ");
  fill(dialog, "Bucket", "family-photos");
  fill(dialog, "Folder", "fotela-copy");
  fill(dialog, "Key ID", "FOTELA-COPY");
  fill(dialog, "Secret key", secret);
  fill(dialog, "Your password", "pw");
}

const cached = (client: ReturnType<typeof open>["client"]) => JSON.stringify([client.getMutationCache().getAll().map((one) => one.state), client.getQueryCache().getAll().map((one) => one.state.data)]);

describe("copying into a storage", () => {
  it("is not asked about where the server cannot do it, and a copy into a folder sends no storage", async () => {
    const { sent } = open({ state: folderSet, list: listed([oneBackup(1, { originals_bytes: 100e9 })]) });
    fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByLabelText("Copy to a new folder"));
    expect(within(dialog).queryByText("Keep its photos")).toBeNull();
    fill(dialog, "New folder on the server", "/mnt/copy");
    fill(dialog, "Your password", "pw");
    press(dialog, "Make the copy");
    await waitFor(() => expect(sent.map((one) => one.body)).toEqual([{ backup_id: "B1", dir: "/mnt/copy", password: "pw" }]));
  });

  it("begins with the new folder, and with a storage says what lands on this disk and what is sent", async () => {
    const { world } = open({ state: folderSet, list: into() });
    fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByLabelText("Copy to a new folder"));
    expect(field(dialog, "In the new folder").checked).toBe(true);
    expect(within(dialog).getByText("The storage this library uses is not touched.")).toBeTruthy();
    world.free = 20e9;
    fill(dialog, "New folder on the server", "/mnt/copy");
    fireEvent.click(within(dialog).getByLabelText("In an S3 storage"));
    expect(await within(dialog).findByText("Needs 18.4 GB · 20 GB free")).toBeTruthy();
    expect(within(dialog).getByText("100 GB are sent from the backup to a storage you name next. The new folder has the albums, tags and names.")).toBeTruthy();
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    press(dialog, "Next");
    expect(await screen.findByRole("dialog", { name: "Storage for the photos" })).toBeTruthy();
    expect(within(dialog).getByText("Any S3-compatible storage. 100 GB are sent there, which can take hours.")).toBeTruthy();
  });

  it("leaves the sizes out when the size of the originals is not known", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)], { into_storage: true }) });
    const dialog = await toStorage();
    expect(within(dialog).getByText("Its photos are sent from the backup to a storage you name next. The new folder has the albums, tags and names.")).toBeTruthy();
    expect(within(dialog).queryByText(/^Needs/)).toBeNull();
    press(dialog, "Next");
    expect(within(dialog).getByText("Any S3-compatible storage. Sending the photos there can take hours.")).toBeTruthy();
  });

  it("goes on only with a folder that has the room", async () => {
    const { world } = open({ state: folderSet, list: into() });
    world.free = 1e9;
    const dialog = await toStorage();
    fill(dialog, "New folder on the server", "");
    press(dialog, "Next");
    expect(within(dialog).getByText("Type the folder.")).toBeTruthy();
    fill(dialog, "New folder on the server", "/mnt/copy");
    await within(dialog).findByText(/ · 1 GB free$/);
    press(dialog, "Next");
    expect(within(dialog).getByText("There is not enough room in that folder.")).toBeTruthy();
    expect(within(dialog).queryByLabelText("Address")).toBeNull();
  });

  it("says each empty field at the field, with the cursor in the first, and sends nothing", async () => {
    const { sent } = open({ state: folderSet, list: into() });
    const dialog = await toStorage();
    press(dialog, "Next");
    expect(field(dialog, "Region").value).toBe("auto");
    for (const label of ["Address", "Bucket", "Folder"]) expect(field(dialog, label).value).toBe("");
    fill(dialog, "Region", " ");
    press(dialog, "Make the copy");
    for (const words of ["Type the address.", "Type the region.", "Type the bucket.", "Type the folder.", "Type the key ID.", "Type the secret key.", "Type your own password."]) {
      expect(within(dialog).getByText(words)).toBeTruthy();
    }
    await waitFor(() => expect(document.activeElement).toBe(field(dialog, "Address")));
    expect(sent).toEqual([]);
  });

  it("sends the six fields, and keeps what was typed on both steps going back and forth", async () => {
    const { sent } = open({ state: folderSet, list: into() });
    const dialog = await toStorage();
    press(dialog, "Next");
    fillStorage(dialog);
    press(dialog, "Back");
    expect(field(dialog, "New folder on the server").value).toBe("/mnt/copy");
    expect(field(dialog, "In an S3 storage").checked).toBe(true);
    press(dialog, "Next");
    expect(field(dialog, "Secret key").value).toBe(secret);
    expect(field(dialog, "Secret key").type).toBe("password");
    expect(field(dialog, "Secret key").autocomplete).toBe("off");
    press(dialog, "Make the copy");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toEqual([
      {
        url: "/api/backup/copy",
        method: "POST",
        body: {
          backup_id: "B1",
          dir: "/mnt/copy",
          password: "pw",
          storage: { endpoint: "https://s3.example.com", region: "auto", bucket: "family-photos", folder: "fotela-copy", key_id: "FOTELA-COPY", secret },
        },
      },
    ]);
  });

  it("holds the fields while the storage is tried, and forgets the secret key once it is answered", async () => {
    let answer: (answer: Answer) => void = () => {};
    const { client } = open({ state: folderSet, list: into(), copy: () => new Promise<Answer>((resolve) => (answer = resolve)) });
    const dialog = await toStorage();
    press(dialog, "Next");
    fillStorage(dialog);
    press(dialog, "Make the copy");
    expect(await within(dialog).findByText("Trying the storage…")).toBeTruthy();
    expect(field(dialog, "Address").closest("fieldset")?.disabled).toBe(true);
    expect(cached(client)).toContain(secret);
    for (const name of ["Back", "Make the copy"]) expect((within(dialog).getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(true);
    await act(async () => answer({ status: 202 }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(cached(client)).not.toContain(secret));
  });

  it("goes back a step with Escape, and closes with it while the storage is tried, keeping no secret key", async () => {
    let answer: (answer: Answer) => void = () => {};
    const { client } = open({ state: folderSet, list: into(), copy: () => new Promise<Answer>((resolve) => (answer = resolve)) });
    const dialog = await toStorage();
    const escape = () => fireEvent(dialog, new Event("cancel", { cancelable: true }));
    press(dialog, "Next");
    fillStorage(dialog);
    escape();
    expect(field(dialog, "New folder on the server").value).toBe("/mnt/copy");
    press(dialog, "Next");
    expect(field(dialog, "Secret key").value).toBe(secret);
    press(dialog, "Make the copy");
    await within(dialog).findByText("Trying the storage…");
    escape();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await act(async () => answer({ status: 202 }));
    await waitFor(() => expect(cached(client)).not.toContain(secret));
  });

  it.each<[string, string, string]>([
    ["storage_silent", "Address", "No storage answers at this address."],
    ["storage_address", "Address", "the server said so"],
    ["storage_region", "Region", "the server said so"],
    ["storage_bucket", "Bucket", "the server said so"],
    ["storage_used", "Folder", "A fotela library uses this folder. Name an empty one."],
    ["storage_folder", "Folder", "the server said so"],
    ["storage_key", "Key ID", "The storage refuses this key."],
  ])("says a refusal with the code %s at its field, with the cursor, and keeps what was typed", async (code, label, words) => {
    const { client } = open({ state: folderSet, list: into(), copy: () => ({ status: 400, body: { error: "the server said so", code } }) });
    const dialog = await toStorage();
    press(dialog, "Next");
    fillStorage(dialog);
    press(dialog, "Make the copy");
    expect(await within(dialog).findByText(words)).toBeTruthy();
    const at = field(dialog, label);
    expect(at.getAttribute("aria-invalid")).toBe("true");
    expect(at.getAttribute("aria-describedby")).toBeTruthy();
    expect(document.getElementById(at.getAttribute("aria-describedby")!)?.textContent).toBe(words);
    await waitFor(() => expect(document.activeElement).toBe(at));
    expect(within(dialog).queryByRole("alert")).toBeNull();
    expect(field(dialog, "Secret key").value).toBe(secret);
    expect(field(dialog, "Your password").value).toBe("pw");
    await waitFor(() => expect(cached(client)).not.toContain(secret));
  });

  it.each<[string, string]>([
    ["storage_replaces", "This storage writes over files it already has, so photos would not be safe there. Use another storage."],
    ["something_else", "the server said so"],
  ])("says a refusal with the code %s above the buttons", async (code, words) => {
    open({ state: folderSet, list: into(), copy: () => ({ status: 400, body: { error: "the server said so", code } }) });
    const dialog = await toStorage();
    press(dialog, "Next");
    fillStorage(dialog);
    press(dialog, "Make the copy");
    expect((await within(dialog).findByRole("alert")).textContent).toBe(words);
    expect(field(dialog, "Secret key").value).toBe(secret);
  });

  it("empties and focuses a wrong own password, and keeps the storage", async () => {
    open({ state: folderSet, list: into(), copy: () => ({ status: 403, body: { error: "the password is wrong" } }) });
    const dialog = await toStorage();
    press(dialog, "Next");
    fillStorage(dialog);
    press(dialog, "Make the copy");
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    await waitFor(() => expect(document.activeElement).toBe(field(dialog, "Your password")));
    expect(field(dialog, "Your password").value).toBe("");
    expect(field(dialog, "Secret key").value).toBe(secret);
  });
});

const storage = { endpoint: "https://s3.example.com", region: "auto", bucket: "family-photos", folder: "fotela-copy" };
const where = "folder fotela-copy in bucket family-photos";
const copyEnded = (findings: State, more: State = {}): State => ({ last: { copy: { ...ended, ...more, findings: { dir: "/mnt/copy", time, ...findings } } } });
const made = (more: State = {}): State => ({ complete: true, made: true, not_checked: null, errors: 0, storage, not_sent: [], not_sent_count: 0, originals_set_aside: true, ...more });
const stopped = (more: State = {}): State => ({ backup_id: "7fdff819", storage, sent: true, silent: true, done: 41.2e9, total: 118.4e9, ...more });

describe("a copy into a storage, in the list", () => {
  it("shows that the storage is tried, with an empty bar", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { beside: { kind: "copy", started: time, step: "try", progress: { done: 0, total: 0 }, storage: { bucket: "family-photos", folder: "fotela-copy" } }, last: {} } });
    expect((await screen.findByRole("progressbar", { name: "Trying the storage" })).hasAttribute("value")).toBe(false);
    expect(screen.queryByText(/^To folder/)).toBeNull();
  });

  it("shows the bytes sent and where to, beside a running backup, and holds back restoring alone", async () => {
    const state = { ...folderSet, running: { started: time, step: "files", files_done: 1, files_total: 4, bytes_done: 500, bytes_total: 2000 } };
    const running = { kind: "backup", started: time, progress: { done: 500, total: 2000 } };
    const beside = { kind: "copy", started: time, step: "send", progress: { done: 41.2e9, total: 118.4e9 }, storage: { bucket: "family-photos", folder: "fotela-copy" } };
    open({ state, list: listed([oneBackup(1)]), jobs: { running, beside, last: {} } });
    expect((await screen.findByRole("progressbar", { name: "Sending photos to the storage" })).getAttribute("max")).toBe("118400000000");
    expect(screen.getByText("41.2 GB of 118.4 GB")).toBeTruthy();
    expect(screen.getByText(`To ${where}. You can go on using fotela, but keep the server running.`)).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "Progress of the backup" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Restore…" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("leaves a backup to be started while only a copy goes on", async () => {
    const beside = { kind: "copy", started: time, step: "send", progress: { done: 1, total: 2 }, storage: { bucket: "family-photos", folder: "fotela-copy" } };
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: { beside, last: {} } });
    await screen.findByRole("progressbar", { name: "Sending photos to the storage" });
    const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
    expect(button("Back up now").disabled).toBe(false);
    for (const name of ["Restore…", "Change the folder"]) expect(button(name).disabled).toBe(true);
  });

  it("says where the photos of a ready copy are", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: copyEnded(made({ watched: 1 })) });
    expect(await screen.findByRole("heading", { name: "The copy is ready" })).toBeTruthy();
    expect(screen.getByText(`Its photos are in ${where}. Each is there at its right size. Its watched folders and network address are switched off.`)).toBeTruthy();
    expect(screen.queryByText("Show files")).toBeNull();
    expect(screen.getByText('fotela --data "/mnt/copy" serve')).toBeTruthy();
  });

  const not_sent = [
    { library: "family", file: "2019/06/a.heic", wrong: "damaged" },
    { library: "family", file: "2024/01/b.mov", wrong: "missing" },
  ];

  it("says which photos were not sent, and why", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: copyEnded(made({ not_sent, not_sent_count: 2 }), { ok: false }) });
    expect(await screen.findByRole("heading", { name: "The copy is ready, but 2 photos were not sent" })).toBeTruthy();
    expect(screen.getByText(`Its photos are in ${where}. The rest are there at their right size.`)).toBeTruthy();
    const files = within(screen.getByText("Show files").closest("details")!);
    expect(files.getAllByText("Name family")).toHaveLength(2);
    for (const words of ["2019/06/a.heic", "damaged in the backup", "2024/01/b.mov", "missing in the backup"]) expect(files.getByText(words)).toBeTruthy();
  });

  it("puts what the check found first, and still tells the photos not sent", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: copyEnded(made({ errors: 1, not_sent, not_sent_count: 2 }), { ok: false }) });
    expect(await screen.findByRole("heading", { name: "The copy is made, but the check found 1 problem" })).toBeTruthy();
    expect(screen.getByText(`Run fotela verify on the copy to see what is wrong. Its photos are in ${where}. The rest are there at their right size.`)).toBeTruthy();
    expect(screen.getByText("Show files")).toBeTruthy();
  });

  it("says how far a copy came before the storage stopped answering, and how to go on with it", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: copyEnded(stopped(), { ok: false }) });
    expect(await screen.findByRole("heading", { name: "The copy was not finished" })).toBeTruthy();
    expect(screen.getByText("The storage stopped answering after 41.2 GB of 118.4 GB.")).toBeTruthy();
    expect(screen.queryByText("said by the server")).toBeNull();
    expect(screen.getByText(`What was sent stays in ${where}; fotela removes nothing there. To begin again from here, name two other empty folders.`)).toBeTruthy();
    const details = screen.getByText("Go on with what was sent").closest("details")!;
    expect(details.open).toBe(false);
    // Neither the key ID nor the secret key is in it: the key is a file the person writes.
    expect(details.querySelector("code")?.textContent).toBe(
      'fotela backup restore "<new folder>" --from "/mnt/backup" --at 7fdff819 --originals storage --endpoint https://s3.example.com --bucket family-photos --folder fotela-copy --key-file <file with the key> --take-over',
    );
  });

  it("names the region that is not auto, and no backup folder a shell would read into", async () => {
    const findings = stopped({ silent: false, storage: { ...storage, region: "eu-1" } });
    open({ state: { ...folderSet, dir: "/mnt/a$b" }, list: listed([oneBackup(1)]), jobs: copyEnded(findings, { ok: false }) });
    expect(await screen.findByText("said by the server")).toBeTruthy();
    expect(screen.getByText("Go on with what was sent").closest("details")!.querySelector("code")?.textContent).toContain(
      '--from "<backup folder>" --at 7fdff819 --originals storage --endpoint https://s3.example.com --bucket family-photos --folder fotela-copy --region eu-1 --key-file',
    );
  });

  it("says that nothing was sent, with no command", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), jobs: copyEnded(stopped({ sent: false, silent: false, done: 0 }), { ok: false }) });
    expect(await screen.findByText("Nothing was sent. To begin again, name another empty folder.")).toBeTruthy();
    expect(screen.getByText("said by the server")).toBeTruthy();
    expect(screen.queryByText("Go on with what was sent")).toBeNull();
    expect(screen.queryByText(/^What was sent stays/)).toBeNull();
  });
});

describe("what is fetched from the storage of the originals", () => {
  const originals = { waiting: 0, waiting_bytes: 0, late: false, to_delete: 0, away: false, damaged: 0 };
  const stored = { originals, resources: resources({ originals_bytes: 118.4e9 }) };
  const first = "The first backup fetches about 118.4 GB of photos from the storage of the originals. Some storages charge for that.";
  const every = "Fetches about 118.4 GB of photos from the storage of the originals. Some storages charge for that.";

  it("is said before the first backup and when every file is to be read", async () => {
    open({ state: folderSet, list: listed([oneBackup(1)]), server: stored });
    expect(await screen.findByText(first)).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByText(every)).toBeNull();
    fireEvent.click(within(dialog).getByLabelText("Read every file"));
    expect(within(dialog).getByText(every)).toBeTruthy();
  });

  it.each<[string, State]>([
    ["the originals are on the disk", { resources: resources({ originals_bytes: 118.4e9 }) }],
    ["there are none yet", { originals, resources: resources({ originals_bytes: 0 }) }],
  ])("is not said when %s", async (_, server) => {
    const { client } = open({ state: folderSet, list: listed([oneBackup(1)]), server });
    await screen.findByRole("heading", { name: "No backup has been made yet" });
    await waitFor(() => expect(client.getQueryData(["admin", "server"])).toBeTruthy());
    expect(screen.queryByText(/storage of the originals/)).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Restore…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByLabelText("Read every file"));
    expect(within(dialog).queryByText(/storage of the originals/)).toBeNull();
  });
});

// What whoever runs the server has fixed: the screen shows it and says so, and offers no way to change it.
describe("with every setting fixed", () => {
  const NOTE = "Set by whoever runs this server.";
  const NAMES = ["listen", "backup", "search", "folders", "libraries"];
  const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });
  /** The buttons whose names say they change something fixed. */
  const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

  test("the backup folder is shown and not changed, a backup can be made, and none is copied into a folder", async () => {
    const backups = { looking: false, backups: [{ backup_id: "B1", time: "2026-12-01T10:00:00Z", complete: true }] };
    openAt(
      "/admin/backup",
      world({
        "GET /api/backup": { body: { supported: true, settable: true, external_libraries: [], dir: "/mnt/backup", password: false, external: false, last: { backup_id: "B1", time: "2026-12-01T10:00:00Z", complete: true } } },
        "GET /api/backup/backups": { body: backups },
      }),
    );
    expect(await screen.findByText(NOTE)).toBeTruthy();
    // Said twice: in the heading's line and where it goes.
    expect(screen.getAllByText("/mnt/backup")).toHaveLength(2);
    expect(buttons(/change/i)).toEqual([]);
    expect(buttons(/back up now/i).length).toBe(1);
    fireEvent.click(await screen.findByRole("button", { name: /restore/i }));
    const [back, copy] = within(await screen.findByRole("dialog")).getAllByRole("radio") as HTMLInputElement[];
    expect([back?.disabled, copy?.disabled]).toEqual([false, true]);
  });
});
