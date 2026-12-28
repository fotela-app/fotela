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

const PATH = "/admin/maintenance?library=family";
const MONTH_S = 2_592_000;

const plan = (more: Record<string, unknown> = {}) => ({
  older_than_s: MONTH_S,
  libraries: [
    { slug: "family", assets: 3, bytes: 4_100_000, leftovers: 0 },
    { slug: "trips", assets: 0, bytes: 0, leftovers: 0 },
  ],
  ...more,
});

const section = async (name: string) => within((await screen.findByRole("heading", { name, level: 2 })).closest("section")!);

const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const QUICK = "Quick check: check now";
const FULL = "Full check: check now";

describe("checking", () => {
  it("starts a quick check or a full one, and reads the jobs again", async () => {
    const { sent, reads } = openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "POST /api/admin/verify": { status: 202, body: {} } });
    fireEvent.click(await screen.findByRole("button", { name: QUICK }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/verify", method: "POST", body: { full: false } }]));
    await waitFor(() => expect(reads["/api/admin/jobs"]).toBe(2));
    await waitFor(() => expect(button(FULL).disabled).toBe(false));
    fireEvent.click(button(FULL));
    await waitFor(() => expect(sent[1]).toEqual({ url: "/api/admin/verify", method: "POST", body: { full: true } }));
  });

  it("shows a check that runs, reads it every 2 seconds, and stops reading once it has ended, showing what it found", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const running = { kind: "verify", started: "2026-12-04T10:00:00Z", progress: { done: 0, total: 0 } };
    const { world, reads } = openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/jobs": { body: { running, last: {} } } });
    const bar = await screen.findByRole("progressbar", { name: "Progress of the check" });
    expect(bar.hasAttribute("value")).toBe(false);
    expect(button(QUICK).disabled).toBe(true);
    expect(button(FULL).disabled).toBe(true);
    expect(screen.getByText("A check is running. Another job can start once it ends.")).toBeTruthy();
    const findings = [
      { library: "family", kind: "missing-blob", subject: "2020/01/a.jpg", detail: "the original is not there", level: "error" },
      { library: "trips", kind: "orphan-blob", subject: "b.jpg", detail: "no sidecar names it", level: "warning" },
    ];
    const last = { started: "2026-12-04T10:00:00Z", finished: "2026-12-04T10:00:04Z", ok: false, summary: "917 sidecars: 1 errors, 1 warnings", findings };
    const before = reads["/api/admin/jobs"]!;
    world.routes["GET /api/admin/jobs"] = { body: { last: { verify: last } } };
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(reads["/api/admin/jobs"]).toBe(before + 1);
    expect(await screen.findByRole("heading", { name: "Last check" })).toBeTruthy();
    const verify = await section("Last check");
    expect(await verify.findByText("The last check found errors")).toBeTruthy();
    expect(await verify.findByText("917 sidecars: 1 errors, 1 warnings")).toBeTruthy();
    expect(verify.getByText("Did not complete cleanly")).toBeTruthy();
    expect(verify.getByText("Error")).toBeTruthy();
    expect(verify.getByText("Warning")).toBeTruthy();
    expect(verify.getByText("2020/01/a.jpg").getAttribute("translate")).toBe("no");
    expect(verify.getByText("Name trips")).toBeTruthy();
    expect(button(QUICK).disabled).toBe(false);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(reads["/api/admin/jobs"]).toBe(before + 1);
  });

  it("says nothing is wrong only when the last check found nothing, and names warnings without errors", async () => {
    const ended = (more: Record<string, unknown>) => ({ started: "2026-12-04T10:00:00Z", finished: "2026-12-04T10:00:04Z", ok: true, summary: "s", ...more });
    const { world, client } = openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/jobs": { body: { last: {} } } });
    expect(await screen.findByText("Not checked since the server started")).toBeTruthy();
    world.routes["GET /api/admin/jobs"] = { body: { last: { verify: ended({}) } } };
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "jobs"] });
    });
    expect(await screen.findByText("Nothing wrong")).toBeTruthy();
    const warning = { library: "family", kind: "orphan-blob", subject: "b.jpg", detail: "no sidecar names it", level: "warning" };
    world.routes["GET /api/admin/jobs"] = { body: { last: { verify: ended({ findings: [warning] }) } } };
    await act(async () => {
      await client.refetchQueries({ queryKey: ["admin", "jobs"] });
    });
    expect(await screen.findByText("No errors, and some warnings")).toBeTruthy();
  });

  it("shows the sentence of a 409 and still offers both checks", async () => {
    openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "POST /api/admin/verify": refusal(409, "a scan of trips is running") });
    fireEvent.click(await screen.findByRole("button", { name: FULL }));
    expect((await screen.findByRole("alert")).textContent).toBe("a scan of trips is running");
    expect(button(QUICK).disabled).toBe(false);
    expect(button(FULL).disabled).toBe(false);
  });

  it.each([
    ["backup", "A backup is running. Another job can start once it ends."],
    ["scan", "A scan of trips is running. Another job can start once it ends."],
  ])("starts neither check while another job runs (%s), and says why", async (kind, why) => {
    const job = { kind, library: "trips", started: "t", progress: { done: 1, total: 2 } };
    openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/jobs": { body: { running: job, last: {} } } });
    expect(await screen.findByText(why)).toBeTruthy();
    expect(button(QUICK).disabled).toBe(true);
    expect(button(FULL).disabled).toBe(true);
    expect(((await screen.findByRole("button", { name: "Empty…" })) as HTMLButtonElement).disabled).toBe(true);
  });

  it.each(["copy", "put_back"])("keeps nothing waiting for a job beside the desk (%s)", async (kind) => {
    const beside = { kind, started: "t", progress: { done: 1, total: 2 } };
    openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/jobs": { body: { beside, last: {} } } });
    expect(((await screen.findByRole("button", { name: "Empty…" })) as HTMLButtonElement).disabled).toBe(false);
    expect(button(QUICK).disabled).toBe(false);
    expect(button(FULL).disabled).toBe(false);
    expect(screen.queryByText(/Another job can start/)).toBeNull();
  });
});

describe("emptying the trash", () => {
  it("says what would be removed, per library, and after how many days", async () => {
    openAt(PATH, { "GET /api/admin/trash": { body: plan({ libraries: [{ slug: "family", assets: 3, bytes: 4_100_000, leftovers: 2 }] }) } });
    const trash = await section("Trash");
    expect(await trash.findByText(/^Emptying removes these for good, with their thumbnails\./)).toBeTruthy();
    const line = trash.getByText("Name family").closest("li")!;
    expect(line.textContent).toBe("Name family3 photos · 4.1 MB have been there for 30 days or more · 2 files left from an earlier emptying");
    expect(trash.getByRole("button", { name: "Empty…" })).toBeTruthy();
  });

  it("says when nothing has been in the trash long enough, and offers nothing", async () => {
    openAt(PATH, { "GET /api/admin/trash": { body: plan({ libraries: [{ slug: "family", assets: 0, bytes: 0, leftovers: 0 }] }) } });
    expect(await screen.findByText("Nothing has been in the trash that long.")).toBeTruthy();
    expect(button("Empty…").disabled).toBe(true);
  });

  it.each([
    [false, "It is only emptied from here."],
    [true, "Every day, what has been there for 30 days is removed for good."],
  ])("says when the trash is emptied (every day: %s)", async (empty_trash, sentence) => {
    openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/server": { body: serverState({ empty_trash }) } });
    const trash = await section("Trash");
    expect(await trash.findByText(sentence, { exact: false })).toBeTruthy();
  });

  it("shows why a backup holds emptying back, with the button disabled", async () => {
    openAt(PATH, { "GET /api/admin/trash": { body: plan({ refused: "the newest backup is not complete" }) } });
    const reason = await screen.findByText("the newest backup is not complete");
    expect(reason.getAttribute("translate")).toBe("no");
    expect(screen.getByText("Emptying is held back:")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Empty…" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("empties it with the password, after saying how many photos go for good", async () => {
    const { sent, reads } = openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "POST /api/admin/trash/empty": { status: 202, body: {} } });
    fireEvent.click(await screen.findByRole("button", { name: "Empty…" }));
    const dialog = await screen.findByRole("dialog", { name: "Empty the trash" });
    expect(within(dialog).getByText("3 photos are removed for good. They cannot be restored.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove for good" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove for good" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/trash/empty", method: "POST", body: { password: "pw" } }]));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(reads["/api/admin/jobs"]).toBe(2));
  });

  it("empties and focuses a wrong password; shows a 409 and keeps the password", async () => {
    const { world } = openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "POST /api/admin/trash/empty": refusal(403, "the password is wrong") });
    fireEvent.click(await screen.findByRole("button", { name: "Empty…" }));
    const dialog = await screen.findByRole("dialog", { name: "Empty the trash" });
    fill(dialog, "Your password", "wrong");
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove for good" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    world.routes["POST /api/admin/trash/empty"] = refusal(409, "a backup is running");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove for good" }));
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toBe("a backup is running"));
    expect(own.value).toBe("pw");
  });

  it("shows the last emptying and the files it could not remove", async () => {
    const last = {
      started: "2026-12-04T10:00:00Z",
      finished: "2026-12-04T10:00:01Z",
      ok: false,
      summary: "3 purged (4100000 bytes), 0 kept; 1 files could not be removed",
      findings: [{ library: "family", locator: "2020/01/a.jpg", content_hash: "b3:abc" }],
    };
    openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/jobs": { body: { last: { trash: last } } } });
    const trash = await section("Trash");
    expect(await trash.findByText("3 purged (4100000 bytes), 0 kept; 1 files could not be removed")).toBeTruthy();
    expect(trash.getByText("2020/01/a.jpg")).toBeTruthy();
    expect(trash.getByText("b3:abc")).toBeTruthy();
  });

  it("offers no emptying when login is off, and says why", async () => {
    openAt(PATH, { "GET /api/admin/trash": { body: plan() } }, { noLogin: true });
    expect(await screen.findByText(/login is off \(--no-login\)/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Empty…" })).toBeNull();
  });
});

describe("the checks and trash section", () => {
  it("gives a member the not-found page and asks the server for nothing", async () => {
    const { reads } = openAt(PATH, { "GET /api/admin/trash": { body: plan() } }, { account: member });
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(reads["/api/admin/jobs"]).toBeUndefined();
    expect(reads["/api/admin/trash"]).toBeUndefined();
  });

  it("leaves the section when the server answers 403", async () => {
    const { router } = openAt(PATH, { "GET /api/admin/jobs": refusal(403, "no"), "GET /api/admin/trash": refusal(403, "no") });
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });

  it("says it is loading until the jobs have been read", async () => {
    let answer: (value: { body: unknown }) => void = () => {};
    const { reads } = openAt(PATH, { "GET /api/admin/trash": { body: plan() }, "GET /api/admin/jobs": () => new Promise((resolve) => (answer = resolve)) });
    await waitFor(() => expect(reads["/api/admin/jobs"]).toBe(1));
    expect(screen.getByText("Loading")).toBeTruthy();
    await act(async () => answer({ body: { last: {} } }));
    expect(await screen.findByRole("heading", { name: "Checks and trash", level: 1 })).toBeTruthy();
  });
});
