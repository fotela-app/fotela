import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { createAppRouter } from "../../router";
import { serverState } from "../console/world.test-helper";
import { folderNameOf } from "./steps";

vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

const PASSWORD = "long enough password";

type Sent = { method: string; url: string; body: unknown };

/** A server as the wizard sees it, which remembers what it is sent. */
type Fake = {
  account?: { account_id: string; login: string; name: string; role: string };
  noLogin: boolean;
  libraries: { slug: string; name: string }[];
  /** What whoever runs it has fixed; without it the server's state is not answered. */
  fixed?: string[];
  sent: Sent[];
};

function fake(over: Partial<Fake> = {}): Fake {
  return { noLogin: false, libraries: [], sent: [], ...over };
}

const anna = { account_id: "A1", login: "anna", name: "Anna", role: "administrator" };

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
        const libraries = server.libraries.map(({ slug, name }) => ({ library_id: `L${slug}`, slug, name, level: "owner", uploads: true, dated: 0, undated: 0, trashed: 0 }));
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
      if (url === "/api/admin/watch") {
        if (asked["password"] !== PASSWORD) return json({ error: "the password is wrong" }, 403);
        return json({ dir: asked["dir"], library: asked["library"], delete_after_import: false }, 201);
      }
      // The watcher has not read the new folder yet: the list is still empty.
      if (url === "/api/watch") return json({ folders: [] });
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
});

describe("the first-run wizard", () => {
  it("takes a fresh server from its administrator to a library, a watched folder and the photos", async () => {
    const server = fake();
    const router = open("/photos/elsewhere", server);

    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 3")).toBeTruthy();
    expect(screen.getByText(/From then on everyone logs in, on this computer too\./)).toBeTruthy();
    fill("Login", " anna ");
    fill("Name", " Anna ");
    fill("Password", PASSWORD);
    press("Create administrator");

    await heading("Name your library");
    expect(posted(server, "/api/setup")).toEqual([{ login: "anna", name: "Anna", password: PASSWORD }]);
    expect(screen.getByText("Step 2 of 3")).toBeTruthy();
    fill("Name", "Família Fotos");
    expect((screen.getByLabelText("Folder name") as HTMLInputElement).value).toBe("familia-fotos");
    fill("Folder name", "family");
    fill("Name", "Família Fotos de Casa");
    expect((screen.getByLabelText("Folder name") as HTMLInputElement).value).toBe("family");
    press("Continue");

    await heading("Bring your photos in");
    expect(posted(server, "/api/admin/libraries")).toEqual([{ slug: "family", name: "Família Fotos de Casa" }]);
    expect(screen.getByText("Step 3 of 3")).toBeTruthy();
    expect((screen.getByRole("radio", { name: /Watch a folder/ }) as HTMLInputElement).checked).toBe(true);
    fill("Folder on the server", "/Users/anna/Pictures/Phone");
    fill("Your password", "wrong one");
    press("Continue");
    await screen.findByText("the password is wrong");
    const password = screen.getByLabelText("Your password") as HTMLInputElement;
    expect(password.value).toBe("");
    expect(document.activeElement).toBe(password);
    fill("Your password", PASSWORD);
    press("Continue");

    await heading("fotela is ready");
    expect(posted(server, "/api/admin/watch").at(-1)).toEqual({ dir: "/Users/anna/Pictures/Phone", library: "family", delete_after_import: false, password: PASSWORD });
    expect(screen.getByText("All set")).toBeTruthy();
    expect(summary("Address")).toBe(window.location.origin);
    expect(summary("Library")).toBe("Família Fotos de Casa");
    expect(summary("Photos come from")).toBe("/Users/anna/Pictures/Phone");
    await waitFor(() => expect(summary("Backup")).toBe("Not set up. Set up a backup"));
    expect(screen.getByRole("link", { name: "Set up a backup" }).getAttribute("href")).toBe("/settings/backup?library=family");
    fireEvent.click(screen.getByRole("link", { name: "Open your library" }));

    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
  });

  it("passes the library step over when a library exists, and counts only the steps it takes", async () => {
    const server = fake({ libraries: [{ slug: "home", name: "Home" }] });
    open("/", server);

    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 2")).toBeTruthy();
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");

    await heading("Bring your photos in");
    expect(screen.getByText("Step 2 of 2")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /Not now/ }));
    expect(screen.queryByLabelText("Folder on the server")).toBeNull();
    press("Continue");

    await heading("fotela is ready");
    expect(summary("Library")).toBe("Home");
    expect(summary("Photos come from")).toBe("Nothing yet");
    expect(posted(server, "/api/admin/libraries")).toEqual([]);
    expect(posted(server, "/api/admin/watch")).toEqual([]);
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
    expect(screen.getByText("Step 1 of 2")).toBeTruthy();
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
    const server = fake({ account: anna, libraries: [{ slug: "family", name: "Family" }] });
    open("/welcome?step=account&library=family", server);
    await heading("Bring your photos in");
    expect(screen.getByText("Step 1 of 1")).toBeTruthy();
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
    await heading("Bring your photos in");
    await waitFor(() => expect(screen.getAllByRole("radio").length).toBe(1));
    press("Continue");
    await heading("fotela is ready");
    expect(server.sent).toEqual([]);
  });

  it("sends a person who may not set the server up from the wizard to the start", async () => {
    const server = fake({ account: { ...anna, role: "member" }, libraries: [{ slug: "family", name: "Family" }] });
    const router = open("/welcome?step=photos", server);
    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
    expect(screen.queryByRole("heading", { name: "Bring your photos in" })).toBeNull();
  });

  it("leads from Set up in the top bar to the wizard under --no-login, which asks for no photos then", async () => {
    const server = fake({ noLogin: true, libraries: [{ slug: "family", name: "Family" }] });
    open("/photos/family", server);
    await screen.findByText("timeline family");
    fireEvent.click(screen.getByRole("link", { name: "Set up accounts" }));

    await heading("Create the first administrator");
    expect(screen.getByText("Step 1 of 1")).toBeTruthy();
    expect(screen.getByText(/Login is off for now \(--no-login\)/)).toBeTruthy();
    expect(screen.queryByText(/From then on everyone logs in/)).toBeNull();
    fill("Login", "anna");
    fill("Name", "Anna");
    fill("Password", PASSWORD);
    press("Create administrator");

    await heading("fotela is ready");
    expect(summary("Photos come from")).toBe("Nothing yet");
    expect(within(screen.getByRole("main")).queryByRole("radio")).toBeNull();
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
