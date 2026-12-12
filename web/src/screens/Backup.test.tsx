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

const fill = (dialog: HTMLElement, label: string, value: string) => fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });

describe("the backup screen", () => {
  it("says only that this build came without restic when it is not supported", async () => {
    open({ state: { supported: false, settable: false, external_libraries: [] } });
    expect(await screen.findByText("This build of fotela came without restic, so it cannot make backups.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Set the folder|Back up now|Change the folder/ })).toBeNull();
    expect(screen.queryByText(/A backup is a second copy/)).toBeNull();
    expect(screen.queryByRole("heading", { name: "How backups work" })).toBeNull();
  });

  it("shows a failure also when no folder is known", async () => {
    open({ state: { ...base, failed: { time: "2026-12-01T10:00:00Z", message: "backup.json cannot be read" } } });
    expect(await screen.findByText("backup.json cannot be read")).toBeTruthy();
  });

  it("says that setting the folder takes a login when it is not settable", async () => {
    open({ state: { ...base, settable: false } });
    expect(await screen.findByText(/takes a login/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Set the folder" })).toBeNull();
  });

  it("explains what a backup is and offers to set the folder when none is set", async () => {
    open();
    expect(await screen.findByRole("button", { name: "Set the folder" })).toBeTruthy();
    const lead = screen.getByText(/A backup is a second copy/).textContent ?? "";
    expect(lead).toContain("fotela or restic, not with a file manager");
    expect(screen.queryByRole("button", { name: "Back up now" })).toBeNull();
  });

  it.each([
    ["no folder is set", base],
    ["a folder is set", folderSet],
  ])("says when a backup is made, where it cannot go, how long it is kept and how to restore it when %s", async (_, state) => {
    open({ state });
    const section = (await screen.findByRole("heading", { name: "How backups work" })).closest("section")!;
    const answer = (term: string) => within(section).getByText(term, { selector: "dt" }).nextElementSibling?.textContent ?? "";
    expect(answer("When")).toContain("There is no schedule");
    expect(answer("Network and cloud")).toContain("cannot send a backup to SFTP, S3 or cloud storage");
    expect(answer("How long backups are kept")).toContain("more than 30 days older than the newest");
    expect(answer("How long backups are kept")).toContain("fotela backup prune --from <backup folder> --apply");
    expect(answer("Getting photos back")).toContain("fotela backup restore --from <backup folder> <new folder>");
  });

  it("shows the folder, its password and the two buttons when a folder is set", async () => {
    open({ state: { ...folderSet, external_libraries: ["trips"] } });
    expect((await screen.findByText("/mnt/backup")).getAttribute("translate")).toBe("no");
    expect(screen.getByText("The backup has a password.")).toBeTruthy();
    expect(screen.getByText("The files of external libraries are not included.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Back up now" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Change the folder" })).toBeTruthy();
  });

  it("starts a backup and reads the state again at once", async () => {
    const { sent, reads } = open({ state: folderSet });
    fireEvent.click(await screen.findByRole("button", { name: "Back up now" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/backup/start", method: "POST", body: {} }]));
    await waitFor(() => expect(reads.backup).toBe(2));
  });

  it("shows the step and a progress bar with a name and a value while it runs, and no buttons", async () => {
    open({ state: { ...folderSet, running: { started: "2026-12-01T10:00:00Z", step: "files", files_done: 1, files_total: 4, bytes_done: 500, bytes_total: 2000 } } });
    const bar = await screen.findByRole("progressbar", { name: "Progress of the backup" });
    expect(bar.getAttribute("value")).toBe("500");
    expect(bar.getAttribute("max")).toBe("2000");
    expect(screen.getByText("Copying the files")).toBeTruthy();
    const numbers = screen.getByText(/ of 2 kB/);
    expect(numbers.hasAttribute("data-format")).toBe(true);
    expect(numbers.textContent).toContain("500");
    expect(screen.queryByRole("button", { name: "Back up now" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Change the folder" })).toBeNull();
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

  it("shows an incomplete backup with its problems, how many there are in all, and the libraries left out", async () => {
    const problems = [
      { library: "family", asset_id: "X1", file: "2020/01/a.jpg", wrong: "missing" },
      { library: "gone", file: "b.jpg", wrong: "damaged" },
      { file: "c.jpg", wrong: "unreadable" },
    ];
    open({ state: { ...folderSet, last: { backup_id: "B1", time: "2026-12-01T10:00:00Z", complete: false, problems, problem_count: 250, not_covered: ["trips"] } } });
    expect(await screen.findByText(/Some photos could not be backed up whole\. Earlier backups are kept until one is complete\./)).toBeTruthy();
    expect(screen.getByText("Showing 3 of 250 problems.")).toBeTruthy();
    expect(screen.getByText("The originals of these libraries are not in the backup:")).toBeTruthy();
    const page = within(screen.getByRole("main"));
    const trips = page.getByText("Name trips");
    expect(trips.getAttribute("translate")).toBe("no");
    expect(page.getByText("Name family")).toBeTruthy();
    expect(page.getByText("gone")).toBeTruthy();
    expect(screen.getByText("2020/01/a.jpg").getAttribute("translate")).toBe("no");
    for (const word of ["missing", "damaged", "could not be read"]) expect(screen.getByText(word)).toBeTruthy();
    const time = document.querySelector("time");
    expect(time?.getAttribute("datetime")).toBe("2026-12-01T10:00:00Z");
  });

  it("says a complete backup is complete and shows no problems", async () => {
    open({ state: { ...folderSet, last: { backup_id: "B1", time: "2026-12-01T10:00:00Z", complete: true } } });
    expect(await screen.findByText("Complete.")).toBeTruthy();
    expect(screen.queryByText("Problems")).toBeNull();
  });

  it("shows a failure and its message", async () => {
    open({ state: { ...folderSet, failed: { time: "2026-12-01T10:00:00Z", message: "the folder is not there" } } });
    expect(await screen.findByText("The last attempt failed")).toBeTruthy();
    expect(screen.getByText("the folder is not there")).toBeTruthy();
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
    fireEvent.click(await screen.findByRole("button", { name: "Set the folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", " /mnt/backup ");
    fireEvent.click(within(dialog).getByLabelText("Include the files of external libraries"));
    fill(dialog, "Your password", "my password");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save the folder" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ url: "/api/backup/folder", method: "POST", body: { dir: "/mnt/backup", external: true, password: "my password" } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("offers the external choice only when there are external libraries, off, and sends false without it", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Set the folder" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Include the files of external libraries")).toBeNull();
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save the folder" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect((sent[0]!.body as { external: boolean }).external).toBe(false);
  });

  it("sends the backup password when it is typed twice", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Set the folder" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/If it is lost, the backup cannot be opened\. Keep it somewhere other than this server\./)).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Backup password (optional)", "long enough");
    fill(dialog, "Backup password again", "long enough");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save the folder" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.body).toEqual({ dir: "/mnt/b", external: false, password: "pw", backup_password: "long enough" });
  });

  it("checks the form before sending anything", async () => {
    const { sent } = open();
    fireEvent.click(await screen.findByRole("button", { name: "Set the folder" }));
    const dialog = await screen.findByRole("dialog");
    const save = () => fireEvent.click(within(dialog).getByRole("button", { name: "Save the folder" }));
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
    expect((within(dialog).getByLabelText("Include the files of external libraries") as HTMLInputElement).checked).toBe(true);
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("");
    expect(within(dialog).getByText(/Leave it empty to keep the password this backup has\./)).toBeTruthy();
    fill(dialog, "Folder on the server", "/mnt/other");
    expect(within(dialog).queryByText(/Leave it empty to keep/)).toBeNull();
  });

  it("shows the server's words for a wrong password, empties and focuses that field and keeps the rest", async () => {
    open({ folderStatus: 403, folderError: "the password is wrong" });
    fireEvent.click(await screen.findByRole("button", { name: "Set the folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Backup password (optional)", "long enough");
    fill(dialog, "Backup password again", "long enough");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    fill(dialog, "Your password", "wrong one");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save the folder" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Folder on the server") as HTMLInputElement).value).toBe("/mnt/b");
    expect((within(dialog).getByLabelText("Backup password (optional)") as HTMLInputElement).value).toBe("long enough");
    expect((within(dialog).getByLabelText("Backup password again") as HTMLInputElement).value).toBe("long enough");
  });

  it("keeps the password typed when the server refuses for another reason", async () => {
    open({ folderStatus: 409, folderError: "a backup is running" });
    fireEvent.click(await screen.findByRole("button", { name: "Set the folder" }));
    const dialog = await screen.findByRole("dialog");
    fill(dialog, "Folder on the server", "/mnt/b");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save the folder" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a backup is running");
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("pw");
  });
});
