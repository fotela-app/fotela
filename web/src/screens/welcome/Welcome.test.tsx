import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { createAppRouter } from "../../router";
import { serverState } from "../console/world.test-helper";
import { photosLater } from "../../shell/later";
import { folderNameOf } from "./steps";

vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

const PASSWORD = "long enough password";

type Sent = { method: string; url: string; body: unknown };

/** A server as the wizard sees it, which remembers what it is sent. */
type Fake = {
  account?: { account_id: string; login: string; name: string; role: string };
  noLogin: boolean;
  libraries: { slug: string; name: string; uploads?: boolean }[];
  devices: { device_id: string; name: string; created: string }[];
  folders: string[];
  /** The move from another service that runs, and how the last one ended. */
  running?: object;
  last?: object;
  /** What whoever runs it has fixed; without it the server's state is not answered. */
  fixed?: string[];
  /** Whether somebody answered the question about duplicates; `unreadable` where the server does not say. */
  duplicates: boolean | "unreadable";
  sent: Sent[];
};

function fake(over: Partial<Fake> = {}): Fake {
  return { noLogin: false, libraries: [], devices: [], folders: [], duplicates: false, sent: [], ...over };
}

const anna = { account_id: "A1", login: "anna", name: "Anna", role: "administrator" };

const move = (over: object = {}) => ({ run: 1, source: "takeout", folder: "/export", library: "family", started: "2026-12-29T10:00:00Z", apply: true, stopping: false, bytes_read: 0, progress: { step: "files", done: 3, total: 10 }, ...over });
const ended = (over: object = {}) => ({ run: 1, source: "takeout", folder: "/export", library: "family", apply: true, started: "2026-12-29T10:00:00Z", finished: "2026-12-29T11:00:00Z", stop_asked: false, ...over });
const family = { slug: "family", name: "Family" };
/** The list of ways, and one of its rows. */
const list = () => heading("Bring your photos in");
const row = (title: string) => screen.findByRole("button", { name: new RegExp(`^${title}`) });
const question = () => heading("Look for duplicates?");
const LATER = "fotela.photos.later";

function open(path: string, server: Fake) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body: unknown = init?.body ? JSON.parse(init.body as string) : null;
      const asked = body as Record<string, string>;
      if (method !== "GET") server.sent.push({ method, url, body });
      const json = (answer: unknown, status = 200) => new Response(JSON.stringify(answer), { status });
      if (url === "/api/v1/session") return json({ setup: server.account === undefined, no_login: server.noLogin, ...(server.account ? { account: server.account } : {}) });
      if (url === "/api/v1/libraries") {
        const libraries = server.libraries.map(({ slug, name, uploads = true }) => ({ library_id: `L${slug}`, slug, name, level: "owner", uploads, dated: 0, undated: 0, trashed: 0 }));
        return json({ libraries });
      }
      if (url === "/api/setup") {
        if (asked["login"] === "taken") return json({ error: "Accounts exist already." }, 409);
        server.account = { ...anna, login: asked["login"] ?? "", name: asked["name"] ?? "" };
        return new Response(null, { status: 204 });
      }
      if (url === "/api/admin/libraries") {
        server.libraries.push({ slug: asked["slug"] ?? "", name: asked["name"] ?? "" });
        return json({ v: 1, library_id: "L1", slug: asked["slug"], name: asked["name"], created_at: "2026-12-11T10:00:00Z" }, 201);
      }
      if (url === "/api/admin/watch") return json({ dir: asked["dir"], library: asked["library"], delete_after_import: false }, 201);
      // The watcher has not read a new folder yet: the list has only those it began with.
      if (url === "/api/watch") {
        const folder = { library: "family", delete_after_import: false, reachable: true, problem: null, imported: 0, duplicates: 0, skipped: [], failed: [], waiting: 0, notifications: null, last_scan: null };
        return json({ folders: server.folders.map((dir) => ({ ...folder, dir })) });
      }
      if (url === "/api/v1/devices") return json({ devices: server.devices });
      if (url === "/api/admin/similar") {
        if (server.duplicates === "unreadable") return json({ error: "no" }, 500);
        if (method === "POST") server.duplicates = true;
        return json({ asked: server.duplicates, on: false, speed: "low", external: false, has_external: false, libraries: [] });
      }
      if (url === "/api/admin/migrate") {
        if (method === "GET") {
          const { running, last } = server;
          return json({ sources: [{ id: "takeout", service: "Google Photos" }], ...(running ? { running } : {}), ...(last ? { last } : {}) });
        }
        server.running = move({ apply: false, progress: { step: "listing", done: 0, total: 0 } });
        return new Response(null, { status: 202 });
      }
      if (url === "/api/backup") return json({ supported: true, settable: true, external_libraries: [] });
      if (url === "/api/admin/server" && server.fixed !== undefined) return json(serverState({ fixed: server.fixed }));
      return json({ error: "unknown" }, 404);
    }),
  );
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return router;
}

const fill = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const heading = (name: string) => screen.findByRole("heading", { level: 1, name });
const posted = (server: Fake, url: string) => server.sent.filter((one) => one.url === url).map((one) => one.body);

/** The value beside a term of the summary at the end. */
function summary(term: string): string {
  const dt = screen.getAllByRole("term").find((one) => one.textContent === term);
  return dt?.nextElementSibling?.textContent ?? "";
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

describe("the first-run wizard", () => {
  it("takes a fresh server from its administrator to a library, the list of ways and the photos", async () => {
    const server = fake();
    const router = open("/photos/elsewhere", server);

    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 4")).toBeTruthy();
    expect(screen.getByText(/From then on everyone logs in, on this computer too\./)).toBeTruthy();
    fill("Login", " anna ");
    fill("Name", " Anna ");
    fill("Password", PASSWORD);
    press("Create administrator");

    await heading("Name your library");
    expect(posted(server, "/api/setup")).toEqual([{ login: "anna", name: "Anna", password: PASSWORD }]);
    expect(screen.getByText("Step 2 of 4")).toBeTruthy();
    fill("Name", "Família Fotos");
    expect((screen.getByLabelText("Folder name") as HTMLInputElement).value).toBe("familia-fotos");
    fill("Folder name", "family");
    fill("Name", "Família Fotos de Casa");
    expect((screen.getByLabelText("Folder name") as HTMLInputElement).value).toBe("family");
    press("Continue");

    const asks = await question();
    expect(document.activeElement).toBe(asks);
    expect(screen.getByText("Step 3 of 4")).toBeTruthy();
    press("Continue");

    const title = await list();
    expect(document.activeElement).toBe(title);
    expect(posted(server, "/api/admin/libraries")).toEqual([{ slug: "family", name: "Família Fotos de Casa" }]);
    expect(posted(server, "/api/admin/similar")).toEqual([{ on: true, speed: "low", external: false }]);
    expect(screen.getByText("Step 4 of 4")).toBeTruthy();
    expect(screen.getByText("Start with one. You can add the others afterwards.")).toBeTruthy();
    await row("Google Photos");
    for (const one of ["From your phone", "From a folder on the server", "Upload from this computer"]) await row(one);
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
    expect(photosLater()).toBe(false);
    expect(window.localStorage.getItem(LATER)).toBeNull();
    press("Not now");

    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
    expect(photosLater()).toBe(true);
    expect(window.localStorage.getItem(LATER)).not.toBeNull();
  });

  it("passes the library step over when a library exists, and counts only the steps it takes", async () => {
    const server = fake({ libraries: [{ slug: "home", name: "Home" }] });
    open("/", server);

    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 3")).toBeTruthy();
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");

    await question();
    expect(screen.getByText("Step 2 of 3")).toBeTruthy();
    press("Continue");

    await list();
    expect(screen.getByText("Step 3 of 3")).toBeTruthy();
    expect(posted(server, "/api/admin/libraries")).toEqual([]);
    expect(posted(server, "/api/admin/watch")).toEqual([]);
  });

  it("sums up at the end where the server is, the library, where photos come from and the backup", async () => {
    const server = fake({ account: anna, libraries: [{ slug: "family", name: "Família" }], folders: ["/Users/anna/Pictures/Phone"] });
    const router = open("/welcome?step=done&library=family", server);

    await heading("fotela is ready");
    expect(screen.getByText("All set")).toBeTruthy();
    expect(summary("Address")).toBe(window.location.origin);
    expect(summary("Library")).toBe("Família");
    await waitFor(() => expect(summary("Photos come from")).toBe("/Users/anna/Pictures/Phone"));
    await waitFor(() => expect(summary("Backup")).toBe("Not set up. Set up a backup"));
    expect(screen.getByRole("link", { name: "Set up a backup" }).getAttribute("href")).toBe("/admin/backup?library=family");
    fireEvent.click(screen.getByRole("link", { name: "Open your library" }));

    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
  });

  it("watches a folder without asking for the password, and comes back to the list with its path", async () => {
    const server = fake({ account: anna, libraries: [family] });
    open("/welcome?step=photos&library=family", server);
    await list();
    fireEvent.click(await row("From a folder on the server"));

    const title = await heading("From a folder on the server");
    expect(document.activeElement).toBe(title);
    expect(screen.queryByText(/^Step /)).toBeNull();
    expect(screen.queryByLabelText("Your password")).toBeNull();
    expect(screen.getByText(/In Docker or on a NAS, give the container the folder first\./)).toBeTruthy();
    press("Watch this folder");
    expect(await screen.findByText("Type the folder.")).toBeTruthy();
    expect(server.sent).toEqual([]);
    fill("Folder on the server", " /Users/anna/Pictures/Phone ");
    press("Watch this folder");

    await list();
    expect(posted(server, "/api/admin/watch")).toEqual([{ dir: "/Users/anna/Pictures/Phone", library: "family", delete_after_import: false }]);
    expect((await row("From a folder on the server")).textContent).toContain("/Users/anna/Pictures/Phone");
    expect(screen.getByText("Add another way, or look at your photos while they arrive.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open your library" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Not now" })).toBeNull();
  });

  it("looks through a Google Takeout export and goes to the page with its report", async () => {
    // The library is the wizard's, not the first.
    const server = fake({ account: anna, libraries: [{ slug: "trips", name: "Trips" }, family] });
    const router = open("/welcome?step=photos&library=family", server);
    await list();
    fireEvent.click(await row("Google Photos"));

    await heading("From Google Photos");
    expect(screen.getByText(/In Docker or on a NAS, give the container the folder first\./)).toBeTruthy();
    await waitFor(() => expect(screen.getByRole("option", { name: "Family" })).toBeTruthy());
    fill("Folder on the server", "/export");
    fireEvent.click(screen.getByRole("button", { name: "Check the export" }));

    await waitFor(() => expect(router.state.location.pathname).toBe("/admin/imports/last"));
    expect(posted(server, "/api/admin/migrate")).toEqual([{ source: "takeout", folder: "/export", library: "family", apply: false }]);
  });

  it("says how far a running import has come, and leads to its page", async () => {
    const server = fake({ account: anna, libraries: [family], running: move() });
    open("/welcome?step=photos&library=family", server);
    await list();

    const link = await screen.findByRole("link", { name: /^Google Photos/ });
    expect(link.textContent).toContain("3 of 10 brought in");
    expect(link.getAttribute("href")).toBe("/admin/imports/last?library=family");
    const bar = within(link).getByRole("progressbar");
    expect(bar.getAttribute("value")).toBe("3");
    expect(bar.getAttribute("max")).toBe("10");
    expect(screen.getByRole("button", { name: "Open your library" })).toBeTruthy();
  });

  it.each([
    ["a look that runs", { running: move({ apply: false }) }, "Looking through it…"],
    ["an import", { last: ended({ report: { stopped: null } }) }, "Brought in"],
    ["a look", { last: ended({ apply: false, report: { stopped: null } }) }, "Looked through, not brought in yet"],
    ["one that failed", { last: ended({ failed: "the disk is full" }) }, "It stopped. See why"],
  ])("says of %s what came of it", async (_, state, line) => {
    const report = {
      applied: true,
      notes: { count: 0, first: [] },
      files: { total: 0, new: 0, new_bytes: 0, already_there: 0, another_copy: 0, in_trash: 0, purged: 0, not_reached: 0, left_out: [], not_a_photo: { count: 0, first: [] }, unreadable: { count: 0, first: [] } },
      decided: Object.fromEntries(["captured", "description", "place", "favorite", "rating", "tags", "names", "in_albums"].map((one) => [one, { recorded: 0, already_had: 0, before: 0, refused: 0 }])),
      albums: { new: { count: 0, first: [] }, stay_deleted: 0 },
      months: [],
    };
    const last = "last" in state && "report" in state.last ? { ...state.last, report: { ...report, ...(state.last.report as object) } } : "last" in state ? state.last : undefined;
    const server = fake({ account: anna, libraries: [family], ...state, ...(last === undefined ? {} : { last }) });
    open("/welcome?step=photos&library=family", server);
    await list();
    expect((await screen.findByRole("link", { name: /^Google Photos/ })).textContent).toContain(line);
  });

  it("names the phone that is logged in, and counts several", async () => {
    const phone = (name: string) => ({ device_id: name, name, created: "2026-12-29T10:00:00Z" });
    const server = fake({ account: anna, libraries: [family], devices: [phone("Anna's phone")] });
    open("/welcome?step=photos&library=family", server);
    await list();
    await waitFor(async () => expect((await row("From your phone")).textContent).toContain("Anna's phone is logged in."));
    cleanup();
    server.devices.push(phone("Tablet"));
    open("/welcome?step=photos&library=family", server);
    await list();
    await waitFor(async () => expect((await row("From your phone")).textContent).toContain("2 phones and programs are logged in"));
  });

  it("brings photos into a library that takes them where the address names an external one", async () => {
    const server = fake({ account: anna, libraries: [{ slug: "nas", name: "NAS", uploads: false }, family] });
    const router = open("/welcome?step=photos&library=nas", server);
    await list();
    press("Not now");
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });

  it("returns from a way to the list with the browser's Back", async () => {
    const server = fake({ account: anna, libraries: [family] });
    const router = open("/welcome?step=photos&library=family", server);
    await list();
    fireEvent.click(await row("From a folder on the server"));
    await heading("From a folder on the server");
    router.history.back();
    await list();
  });

  it("shows the list for a way it does not know", async () => {
    const server = fake({ account: anna, libraries: [family] });
    open("/welcome?step=photos&library=family&of=3&way=nonsense", server);
    await list();
    expect(screen.getByText("Step 3 of 3")).toBeTruthy();
    await row("From your phone");
  });

  it("goes to the photos once files are chosen to upload, and offers none where the library takes none", async () => {
    const server = fake({ account: anna, libraries: [family] });
    const router = open("/welcome?step=photos&library=family", server);
    await list();
    await row("Upload from this computer");
    fireEvent.change(screen.getByTestId("upload-files"), { target: { files: [new File(["x"], "a.jpg", { type: "image/jpeg" })] } });
    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
    expect(window.localStorage.getItem(LATER)).not.toBeNull();
    cleanup();
    open("/welcome?step=photos&library=family", fake({ account: anna, libraries: [{ ...family, uploads: false }] }));
    await list();
    expect(screen.queryByRole("button", { name: /^Upload/ })).toBeNull();
  });

  it("says what is missing before sending anything", async () => {
    const server = fake();
    open("/", server);
    await heading("Create the first administrator");
    press("Create administrator");
    expect(await screen.findByText("Type a login.")).toBeTruthy();
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", "short");
    press("Create administrator");
    expect(await screen.findByText("Use at least 8 characters.")).toBeTruthy();
    expect(server.sent).toEqual([]);
    expect(screen.getByLabelText("Password").getAttribute("autocomplete")).toBe("new-password");
  });

  it("shows the server's sentence and empties the password when making the administrator fails", async () => {
    const server = fake();
    open("/", server);
    await heading("Create the first administrator");
    fill("Login", "taken");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");
    expect(await screen.findByText("Accounts exist already.")).toBeTruthy();
    expect((screen.getByLabelText("Password") as HTMLInputElement).value).toBe("");
    expect(screen.getByRole("heading", { level: 1, name: "Create the first administrator" })).toBeTruthy();
  });

  it("refuses a folder name the server would not take, and suggests none for a name it cannot spell", async () => {
    const server = fake({ account: anna });
    open("/welcome", server);
    await heading("Name your library");
    expect(screen.getByText("Step 1 of 3")).toBeTruthy();
    fill("Name", "家庭照片");
    expect((screen.getByLabelText("Folder name") as HTMLInputElement).value).toBe("");
    press("Continue");
    expect(await screen.findByText("Type a folder name.")).toBeTruthy();
    fill("Folder name", "Our Photos");
    press("Continue");
    expect(await screen.findByText("Use only a to z, 0 to 9 and -, at most 32.")).toBeTruthy();
    expect(server.sent).toEqual([]);
  });

  it("opens at the step the address names, and never at one whose work the server already has", async () => {
    const server = fake({ account: anna, libraries: [{ slug: "family", name: "Family" }], duplicates: true });
    open("/welcome?step=account&library=family", server);
    await list();
    expect(screen.queryByText(/^Step /)).toBeNull();
    cleanup();
    open("/welcome?step=photos", server);
    await list();
    await row("From your phone");
    expect(screen.queryByText(/^Step /)).toBeNull();
    cleanup();
    // A reload of the run that began with three steps: its count is kept.
    open("/welcome?step=photos&library=family&of=3", server);
    await heading("Bring your photos in");
    expect(screen.getByText("Step 3 of 3")).toBeTruthy();
    cleanup();
    open("/welcome?step=done&library=family", server);
    await heading("fotela is ready");
    expect(summary("Library")).toBe("Family");
  });

  it("asks for no library and no folder where whoever runs the server has fixed them", async () => {
    const server = fake({ account: anna, fixed: ["libraries", "folders"] });
    open("/welcome", server);
    await heading("No library yet");
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
    cleanup();
    server.libraries.push({ slug: "family", name: "Family" });
    open("/welcome?step=photos&library=family", server);
    await list();
    await waitFor(() => expect(screen.queryByRole("button", { name: /^From a folder/ })).toBeNull());
    await row("From your phone");
    await row("Upload from this computer");
    expect(screen.queryByRole("button", { name: /^Google Photos/ })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Move from another service" })).toBeNull();
    expect(server.sent).toEqual([]);
  });

  it("sends a person who may not set the server up from the wizard to the start", async () => {
    const server = fake({ account: { ...anna, role: "member" }, libraries: [{ slug: "family", name: "Family" }] });
    const router = open("/welcome?step=photos", server);
    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
    expect(screen.queryByRole("heading", { name: "Bring your photos in" })).toBeNull();
  });

  it("leads from Set up in the sidebar to the wizard under --no-login, which asks for no photos then", async () => {
    const server = fake({ noLogin: true, libraries: [{ slug: "family", name: "Family" }] });
    open("/photos/family", server);
    await screen.findByText("timeline family");
    fireEvent.click(screen.getByRole("link", { name: "Set up accounts" }));

    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 2")).toBeTruthy();
    expect(screen.getByText(/Login is off for now \(--no-login\)/)).toBeTruthy();
    expect(screen.queryByText(/From then on everyone logs in/)).toBeNull();
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");

    await question();
    expect(screen.getByText("Step 2 of 2")).toBeTruthy();
    press("Continue");

    await heading("fotela is ready");
    expect(summary("Photos come from")).toBe("Nothing yet");
    expect(within(screen.getByRole("main")).queryByRole("button", { name: /^From / })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Bring your photos in" })).toBeNull();
  });
});

describe("the question about duplicates among the steps", () => {
  const ready = (over: Partial<Fake> = {}) => fake({ account: anna, libraries: [family], ...over });

  it("a new server is asked about duplicates before its photos", async () => {
    open("/welcome", ready());
    await question();
    expect(screen.getByText("Step 1 of 2")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Bring your photos in" })).toBeNull();
  });

  it("it is asked before a run can leave for an upload", async () => {
    open("/welcome", ready());
    await question();
    expect(screen.queryByRole("button", { name: /^Upload/ })).toBeNull();
    expect(screen.queryByTestId("upload-files")).toBeNull();
    press("Continue");
    await list();
    await row("Upload from this computer");
  });

  it("a link to the photos step opens it though nobody has answered", async () => {
    const server = ready();
    open("/welcome?step=photos&library=family", server);
    await list();
    expect(screen.queryByRole("heading", { name: "Look for duplicates?" })).toBeNull();
    expect(screen.queryByText(/^Step /)).toBeNull();
    expect(server.sent).toEqual([]);
  });

  it.each(["/welcome", "/welcome?step=duplicates"])("an answered question is passed over at %s", async (path) => {
    open(path, ready({ duplicates: true }));
    await list();
    expect(screen.queryByRole("heading", { name: "Look for duplicates?" })).toBeNull();
    expect(screen.queryByText(/^Step /)).toBeNull();
  });

  it("the count of steps is right from the first step and after a reload", async () => {
    const server = fake();
    const router = open("/welcome", server);
    const reload = () => {
      const { href } = router.state.location;
      cleanup();
      return open(href, server);
    };
    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 4")).toBeTruthy();
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");
    await heading("Name your library");
    fill("Name", "Family");
    press("Continue");
    await question();
    const second = reload();
    await question();
    expect(screen.getByText("Step 3 of 4")).toBeTruthy();
    press("Continue");
    await list();
    expect(screen.getByText("Step 4 of 4")).toBeTruthy();
    const { href } = second.state.location;
    cleanup();
    open(href, server);
    await list();
    expect(screen.getByText("Step 4 of 4")).toBeTruthy();
  });

  it("not now is kept and the photos step follows", async () => {
    const server = ready();
    open("/welcome", server);
    await question();
    fireEvent.click(screen.getByRole("radio", { name: "Not now" }));
    press("Continue");
    await list();
    expect(screen.getByText("Step 2 of 2")).toBeTruthy();
    expect(posted(server, "/api/admin/similar")).toEqual([{ on: false }]);
    cleanup();
    open("/welcome?step=duplicates", server);
    await list();
  });

  it("settings that cannot be read do not stop the wizard", async () => {
    open("/welcome", ready({ duplicates: "unreadable" }));
    await list();
    cleanup();
    // Before there is an administrator they cannot be read yet, so the step is counted and then passed over.
    const server = fake({ duplicates: "unreadable" });
    open("/welcome", server);
    await heading("Create the first administrator");
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");
    await heading("Name your library");
    fill("Name", "Family");
    press("Continue");
    await list();
    expect(screen.getByText("Step 4 of 4")).toBeTruthy();
    expect(posted(server, "/api/admin/similar")).toEqual([]);
  });
});

describe("the folder name a library's name suggests", () => {
  it("is lower case, without accents, with one - for each run of anything else, at most 32 long", () => {
    expect(folderNameOf("Family photos")).toBe("family-photos");
    expect(folderNameOf("  Ünïcode — Café!! ")).toBe("unicode-cafe");
    expect(folderNameOf("Photos 2026")).toBe("photos-2026");
    expect(folderNameOf("The very long name of a family photo library")).toBe("the-very-long-name-of-a-family-p");
    expect(folderNameOf("abcdefghijklmnopqrstuvwxyzabcde x")).toBe("abcdefghijklmnopqrstuvwxyzabcde");
  });
  it("is nothing for a name with no letter it can spell, or one the server keeps for itself", () => {
    expect(folderNameOf("家庭照片")).toBe("");
    expect(folderNameOf("!!!")).toBe("");
    expect(folderNameOf("System")).toBe("");
    expect(folderNameOf("Audit")).toBe("");
  });
});
