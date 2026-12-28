import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { facesOn } from "../faces/world.test-helper";
import { formatNumber } from "../i18n";
import { selection } from "../organise/selection";
import { createAppRouter } from "../router";
import { showSidebar } from "../ui";

const boom = vi.hoisted(() => ({ on: false }));

vi.mock("../screens/Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../screens/Account", () => ({ Account: () => <main>account screen</main> }));
vi.mock("../screens/Timeline", async () => {
  const { Outlet } = await import("@tanstack/react-router");
  // The toolbar above the photos holds the library's pill.
  const { LibraryPill } = await import("./LibraryPicker");
  return {
    Timeline: ({ slug, undated }: { slug: string; undated: boolean }) => {
      if (boom.on) throw new Error("boom");
      return (
        <main>
          <LibraryPill slug={slug} />
          timeline {slug} {undated ? "undated" : "dated"}
          <Outlet />
        </main>
      );
    },
  };
});
vi.mock("../screens/Viewer", () => ({ Viewer: ({ assetId }: { assetId: string }) => <p>viewer {assetId}</p> }));

const lib = (slug: string, level = "owner") => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level, uploads: true, dated: 1234, undated: 5, trashed: 0 });
const member = { account_id: "A1", login: "anna", name: "Anna", role: "member" };
const admin = { ...member, role: "administrator" };

type World = {
  session: unknown;
  libraries: unknown[];
  flagged: unknown;
  libraryStatus: number;
  shared: unknown[];
  /** The libraries shared with the account, in `GET /api/v1/shared`. */
  sharedLibraries?: unknown[];
  /** `GET …/faces`; none is a 404, faces off. */
  faces?: unknown;
  /** `GET /api/backup`; none is a 404. */
  backup?: unknown;
};

function world(over: Partial<World> = {}): World {
  return {
    session: { setup: false, no_login: false, account: member },
    libraries: [lib("family")],
    flagged: { months: [], other: 0 },
    libraryStatus: 200,
    shared: [],
    ...over,
  };
}

function open(path: string, w: World) {
  const calls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      calls.push(url);
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, statusText: "Text" });
      if (url === "/api/v1/session") return json(w.session);
      if (url === "/api/v1/libraries") return w.libraryStatus === 200 ? json({ libraries: w.libraries }) : json({ error: "no" }, w.libraryStatus);
      if (url.endsWith("/time-zone")) return json(w.flagged);
      if (url === "/api/v1/shared") return json({ albums: w.shared, libraries: w.sharedLibraries ?? [] });
      if (url.endsWith("/faces") && w.faces !== undefined) return json(w.faces);
      if (url === "/api/backup" && w.backup !== undefined) return json(w.backup);
      return json({ error: "unknown" }, 404);
    }),
  );
  const client = createQueryClient();
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { calls, client, router };
}

afterEach(() => {
  boom.on = false;
  vi.unstubAllGlobals();
});

describe("who is asked for what", () => {
  it("shows only the login form and asks for no library when accounts exist and nobody is logged in", async () => {
    const { calls } = open("/photos/family", world({ session: { setup: false, no_login: false } }));
    await screen.findByText("login form");
    expect(calls).toEqual(["/api/v1/session"]);
    expect(screen.queryByRole("link", { name: "Library" })).toBeNull();
  });

  it("keeps the address of the login form for after the login", async () => {
    const { router } = open("/no-date/family", world({ session: { setup: false, no_login: false } }));
    await screen.findByText("login form");
    expect(router.state.location.pathname).toBe("/no-date/family");
  });

  it("shows only the first-run wizard, whatever the address, on a new server: no account, login on, no photos", async () => {
    const empty = { ...lib("family"), dated: 0, undated: 0 };
    const { router } = open("/photos/family", world({ session: { setup: true, no_login: false }, libraries: [empty] }));
    await screen.findByRole("heading", { name: "Create the first administrator" });
    expect(router.state.location.pathname).toBe("/welcome");
    expect(screen.queryByText(/timeline family/)).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Views" })).toBeNull();
  });

  it("shows the photos as before, and a way to the wizard, on a server with photos and no account yet", async () => {
    open("/photos/family", world({ session: { setup: true, no_login: false } }));
    await screen.findByText(/timeline family dated/);
    expect(screen.getByRole("link", { name: "Set up accounts" }).getAttribute("href")).toBe("/welcome");
  });

  it("shows the timeline and a way to the wizard while no account exists and login is off", async () => {
    open("/photos/family", world({ session: { setup: true, no_login: true } }));
    await screen.findByText(/timeline family dated/);
    expect(screen.getByRole("link", { name: "Set up accounts" }).getAttribute("href")).toBe("/welcome");
  });

  it("says that login is off and offers the console's sections when there is no login", async () => {
    open("/more", world({ session: { setup: false, no_login: true } }));
    await screen.findByText("Login is off");
    expect(screen.getByRole("link", { name: "Server" })).toBeTruthy();
  });

  it("does not offer the Server section to a member, and offers it to an administrator", async () => {
    open("/more", world());
    await screen.findByRole("link", { name: "Your account" });
    expect(screen.queryByRole("link", { name: "Server" })).toBeNull();
    expect(screen.getByRole("link", { name: "Devices" })).toBeTruthy();
    cleanup();
    open("/more", world({ session: { setup: false, no_login: false, account: admin } }));
    expect(await screen.findByRole("link", { name: "Server" })).toBeTruthy();
  });

  it("offers Backup after Watched folders to an administrator and not to a member", async () => {
    open("/more", world());
    await screen.findByRole("link", { name: "Your account" });
    expect(screen.queryByRole("link", { name: "Backup" })).toBeNull();
    cleanup();
    open("/more", world({ session: { setup: false, no_login: false, account: admin } }));
    const accounts = await screen.findByRole("link", { name: "Watched folders" });
    const backup = screen.getByRole("link", { name: "Backup" });
    expect(backup.getAttribute("href")).toContain("/admin/backup");
    expect(accounts.compareDocumentPosition(backup) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("offers the console's sections to an administrator, under This server, and none to a member", async () => {
    const names = ["Server", "Libraries", "Watched folders", "From another service", "Backup", "Maintenance"];
    open("/more", world());
    await screen.findByRole("link", { name: "Your account" });
    for (const name of names) expect(screen.queryByRole("link", { name })).toBeNull();
    cleanup();
    open("/more", world({ session: { setup: false, no_login: false, account: admin } }));
    const heading = await screen.findByRole("heading", { name: "This server" });
    const links = names.map((name) => screen.getByRole("link", { name }));
    expect(heading.compareDocumentPosition(links[0]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    for (let i = 1; i < links.length; i++) expect(links[i - 1]!.compareDocumentPosition(links[i]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(links[0]!.getAttribute("href")).toContain("/admin/address");
  });

  it("does not offer Time zones to a reader, nor when no photo is flagged", async () => {
    const flagged = { months: [{ month: "2020-01", count: 3 }], other: 2 };
    open("/more", world({ libraries: [lib("family", "reader")], flagged }));
    await screen.findByRole("link", { name: "Your account" });
    expect(screen.queryByRole("link", { name: /Time zones/ })).toBeNull();
    cleanup();
    open("/more", world());
    await screen.findByRole("link", { name: "Your account" });
    expect(screen.queryByRole("link", { name: /Time zones/ })).toBeNull();
  });

  it("offers Time zones with the number of flagged photos", async () => {
    open("/more", world({ flagged: { months: [{ month: "2020-01", count: 3 }], other: 2 } }));
    const link = await screen.findByRole("link", { name: /Time zones/ });
    expect(link.textContent).toContain("5");
  });

  it("offers the trash after No date with the number in it, to a reader too, and in More", async () => {
    const trashed = { ...lib("family", "reader"), trashed: 7 };
    open("/photos/family", world({ libraries: [trashed] }));
    const link = await screen.findByRole("link", { name: "Trash" });
    expect(link.getAttribute("href")).toBe("/trash/family");
    expect(link.textContent).toContain("7");
    const names = within(screen.getAllByRole("navigation", { name: "Views" })[0]!).getAllByRole("link").map((one) => one.getAttribute("aria-label"));
    expect(names.indexOf("Trash")).toBe(names.indexOf("No date") + 1);
    cleanup();
    open("/more", world({ libraries: [trashed] }));
    await screen.findAllByRole("link", { name: /Trash/ });
    const more = screen.getAllByRole("link", { name: /Trash/ }).at(-1)!;
    expect(more.getAttribute("href")).toBe("/trash/family");
  });

  it("names the library above the photos, offering no choice for one library and the list of them for two", async () => {
    open("/photos/family", world());
    await screen.findByText(/timeline family/);
    // One library: no choice of library, only what its owner can do with it.
    expect(screen.queryByRole("button", { name: /Change library/ })).toBeNull();
    const one = await screen.findByRole("button", { name: "Library: Name family. Share or leave" });
    const actions = document.getElementById(one.getAttribute("aria-controls")!)!;
    expect(within(actions).queryAllByRole("link")).toEqual([]);
    expect(within(actions).getByRole("button", { hidden: true, name: "Share this library" })).toBeTruthy();
    // The sidebar lists no libraries: the pill is where one is chosen.
    expect(screen.queryByRole("heading", { name: "Libraries" })).toBeNull();
    cleanup();
    const { router } = open("/photos/family", world({ libraries: [lib("family"), lib("trips")] }));
    const pill = await screen.findByRole("button", { name: "Library: Name family. Change library" });
    expect(pill.getAttribute("aria-expanded")).toBe("false");
    const list = document.getElementById(pill.getAttribute("aria-controls")!)!;
    expect(list.hidden).toBe(true);
    fireEvent.click(pill);
    expect(pill.getAttribute("aria-expanded")).toBe("true");
    expect(within(list).getAllByRole("link").map((one) => one.getAttribute("href"))).toEqual(["/photos/family", "/photos/trips"]);
    // Escape closes it, the focus back on the pill; a selection, which Escape clears elsewhere, stays.
    act(() => {
      selection.setScope({ key: "photos:family", slug: "family", writer: true });
      selection.toggle("a");
    });
    fireEvent.keyDown(pill, { key: "Escape" });
    expect(list.hidden).toBe(true);
    expect(document.activeElement).toBe(pill);
    expect(selection.count()).toBe(1);
    act(() => selection.setScope(null));
    // A press elsewhere closes it too; a library chosen goes there.
    fireEvent.click(pill);
    fireEvent.pointerDown(document.body);
    expect(list.hidden).toBe(true);
    fireEvent.click(pill);
    fireEvent.click(within(list).getByRole("link", { name: /Name trips/ }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/trips"));
    const again = await screen.findByRole("button", { name: "Library: Name trips. Change library" });
    const listed = document.getElementById(again.getAttribute("aria-controls")!)!;
    expect(listed.hidden).toBe(true);
    // And back: the library last shown is the page's, and the next test starts from the first.
    fireEvent.click(again);
    fireEvent.click(within(listed).getByRole("link", { name: /Name family/ }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
  });
});

describe("the states", () => {
  it("shows the not-found state inside the frame for a library that does not exist", async () => {
    open("/photos/nowhere", world());
    await screen.findByText("There is nothing at this address.");
    expect(screen.getAllByRole("link", { name: "Library" }).length).toBeGreaterThan(0);
  });

  it("shows the not-found state for an address and for a settings section that do not exist", async () => {
    open("/nothing/here", world());
    await screen.findByText("There is nothing at this address.");
    cleanup();
    open("/settings/nothing", world());
    await screen.findByText("There is nothing at this address.");
  });

  it("goes from the root to the first library", async () => {
    const { router } = open("/", world({ libraries: [lib("family"), lib("trips")] }));
    await screen.findByText(/timeline family dated/);
    expect(router.state.location.pathname).toBe("/photos/family");
  });

  it("leads an administrator with no library to the first-run wizard", async () => {
    open("/", world({ session: { setup: false, no_login: false, account: admin }, libraries: [] }));
    await screen.findByText("There is no library yet.");
    expect(screen.getByRole("link", { name: "Set up a library" }).getAttribute("href")).toBe("/welcome");
  });

  it("tells a member with no library that an administrator can give them one, and offers no set-up", async () => {
    open("/", world({ libraries: [] }));
    await screen.findByText("There is no library yet.");
    screen.getByText("An administrator can give you one.");
    expect(screen.queryByRole("link", { name: "Set up a library" })).toBeNull();
  });

  it("brings the login form back after a 401 from a later request, at the same address", async () => {
    const w = world();
    const { client, router } = open("/photos/family", w);
    await screen.findByText(/timeline family/);
    w.session = { setup: false, no_login: false };
    w.libraryStatus = 401;
    await act(async () => {
      await client.refetchQueries({ queryKey: ["libraries"] }).catch(() => undefined);
    });
    await screen.findByText("login form");
    expect(router.state.location.pathname).toBe("/photos/family");
  });

  it("shows our text, not the library's, when a screen throws", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    boom.on = true;
    open("/photos/family", world());
    await screen.findByText("This page could not be shown.");
    expect(screen.getByText("Something went wrong on this page.")).toBeTruthy();
    expect(screen.queryByText(/Something went wrong!/)).toBeNull();
  });

  it("says that nothing can be changed for now while the server is look only, and not otherwise", async () => {
    const line = "This library can be looked at and downloaded. Nothing can be changed for now.";
    const now = world();
    const { client } = open("/photos/family", now);
    await screen.findByText(/timeline family/);
    expect(screen.queryByText(line)).toBeNull();
    now.session = { setup: false, no_login: false, look_only: true, account: member };
    await act(async () => client.refetchQueries({ queryKey: ["session"] }));
    expect(await screen.findByText(line)).toBeTruthy();
    expect(screen.getByText(/timeline family/)).toBeTruthy();
  });

  it("says that videos and full-size photos cannot be opened while their storage is away, and what is wrong to an administrator", async () => {
    const line = /can’t be opened or downloaded right now/;
    const now = world();
    const { client } = open("/photos/family", now);
    await screen.findByText(/timeline family/);
    expect(screen.queryByText(line)).toBeNull();
    const asks = async (account: unknown) => {
      now.session = { setup: false, no_login: false, storage_away: true, account };
      await act(async () => client.refetchQueries({ queryKey: ["session"] }));
      return within(await screen.findByText(line)).queryByRole("link", { name: "See what is wrong" });
    };
    expect(await asks(member)).toBeNull();
    expect((await asks({ ...member, role: "administrator" }))?.getAttribute("href")).toContain("/admin/address");
  });

  it("shows the unreachable bar when the server cannot be reached, and reads again from its button", async () => {
    const { client } = open("/photos/family", world());
    await screen.findByText(/timeline family/);
    expect(screen.queryByRole("status")).toBeNull();
    const up = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async () => { throw new TypeError("down"); }));
    await act(async () => {
      await client.refetchQueries({ queryKey: ["libraries"] }).catch(() => undefined);
    });
    const bar = await screen.findByRole("status");
    expect(bar.textContent).toContain("Can't reach the server.");
    // What was loaded stays, also when asking who is here fails.
    await act(async () => {
      await client.refetchQueries({ queryKey: ["session"] }).catch(() => undefined);
    });
    expect(screen.getByText(/timeline family/)).toBeTruthy();
    vi.stubGlobal("fetch", up);
    fireEvent.click(within(bar).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
  });
});

describe("the frame", () => {
  it("marks the current link and names every link of the sidebar", async () => {
    open("/no-date/family", world());
    await screen.findByText(/timeline family undated/);
    const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
    const current = within(nav).getByRole("link", { name: "No date" });
    expect(current.getAttribute("aria-current")).toBe("page");
    expect(within(nav).getByRole("link", { name: "Library" }).getAttribute("aria-current")).toBeNull();
    for (const link of within(nav).getAllByRole("link")) {
      expect(link.getAttribute("aria-label")).toBeTruthy();
      expect(link.getAttribute("title")).toBe(link.getAttribute("aria-label"));
    }
  });

  it("leads to the settings from More in the sidebar when there is no account, and from the account at its foot when there is one", async () => {
    for (const session of [{ setup: true, no_login: true }, { setup: false, no_login: true }]) {
      open("/photos/family", world({ session, flagged: { months: [{ month: "2020-01", count: 1 }], other: 0 } }));
      await screen.findByText(/timeline family/);
      const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
      fireEvent.click(within(nav).getByRole("link", { name: "More" }));
      await screen.findByRole("link", { name: /Time zones/ });
      cleanup();
    }
    open("/photos/family", world());
    await screen.findByText(/timeline family/);
    expect(within(screen.getAllByRole("navigation", { name: "Views" })[0]!).queryByRole("link", { name: "More" })).toBeNull();
    expect(screen.getByRole("link", { name: "Account: Anna" }).getAttribute("href")).toContain("/settings/account");
  });

  it("moves the focus to the content from the skip link", async () => {
    open("/photos/family", world());
    await screen.findByText(/timeline family/);
    fireEvent.click(screen.getByRole("link", { name: "Skip to the content" }));
    expect(document.activeElement?.id).toBe("content");
  });

  it("sets the language and the title of the document", async () => {
    open("/photos/family", world());
    await screen.findByText(/timeline family/);
    expect(document.title).toBe("fotela");
    expect(document.documentElement.lang).toBe("en-GB");
  });

  it("keeps the library when moving between settings sections", async () => {
    const flagged = { months: [{ month: "2020-01", count: 1 }], other: 0 };
    const { router } = open("/settings/account?library=trips", world({ libraries: [lib("family"), lib("trips")], flagged }));
    await screen.findByText("account screen");
    await waitFor(() => expect(screen.getAllByRole("link", { name: /Time zones/ })[0]!.getAttribute("href")).toContain("library=trips"));
    fireEvent.click(screen.getAllByRole("link", { name: /Time zones/ })[0]!);
    await waitFor(() => expect(router.state.location.pathname).toBe("/settings/time-zones"));
    expect(router.state.location.search).toEqual({ library: "trips" });
  });

  it("marks the settings section that is open, whether or not the address names a library", async () => {
    open("/settings/account", world());
    await screen.findByText("account screen");
    expect((await screen.findByRole("link", { name: "Your account" })).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("link", { name: "Devices" }).getAttribute("aria-current")).toBeNull();
  });
});

describe("the sidebar", () => {
  /** The labels and the links of the sidebar, in the order they are in the document: a label as "# Label". */
  const outline = (nav: HTMLElement) =>
    Array.from(nav.querySelectorAll("h2, a")).map((one) => (one.tagName === "H2" ? `# ${one.textContent}` : one.getAttribute("aria-label")));

  it("is in four sections under their labels, Photos, Collections, Albums and Sharing, with the counts of the library, no date and the trash", async () => {
    const trashed = { ...lib("family"), trashed: 7 };
    open("/photos/family", world({ libraries: [trashed], shared: [{ album_id: "A", title: "Holiday", count: 2, new: false }], faces: facesOn() }));
    await screen.findByText(/timeline family/);
    const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
    await within(nav).findByRole("link", { name: "Shared with me" });
    await within(nav).findByRole("link", { name: "People" });
    expect(outline(nav)).toEqual(["# Photos", "Library", "Favourites", "# Collections", "People", "Tags", "No date", "Trash", "# Albums", "All albums", "# Sharing", "Family & friends", "Shared with me"]);
    expect(within(nav).getByRole("link", { name: "Library" }).textContent).toContain(formatNumber(1234));
    expect(within(nav).getByRole("link", { name: "No date" }).textContent).toContain("5");
    expect(within(nav).getByRole("link", { name: "Trash" }).textContent).toContain("7");
    expect(within(nav).getByRole("link", { name: "Shared with me" }).getAttribute("href")).toBe("/shared");
  });

  it("has no Shared with me row when nothing is shared, and no People where faces are off", async () => {
    const { calls } = open("/photos/family", world());
    await screen.findByText(/timeline family/);
    await waitFor(() => expect(calls).toContain("/api/v1/shared"));
    await waitFor(() => expect(calls).toContain("/api/v1/libraries/family/faces"));
    const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
    expect(outline(nav)).toEqual(["# Photos", "Library", "Favourites", "# Collections", "Tags", "No date", "Trash", "# Albums", "All albums", "# Sharing", "Family & friends"]);
  });

  it("offers Shared with me when only a library is shared", async () => {
    open("/photos/family", world({ sharedLibraries: [{ slug: "aunt", name: "Aunt", level: "reader", new: false }] }));
    await screen.findByText(/timeline family/);
    const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
    expect((await within(nav).findByRole("link", { name: "Shared with me" })).getAttribute("href")).toBe("/shared");
  });

  it("marks Shared with me when something is new, and not otherwise", async () => {
    open("/photos/family", world({ sharedLibraries: [{ slug: "aunt", name: "Aunt", level: "reader", new: true }] }));
    await screen.findByText(/timeline family/);
    const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
    // Its name stays the same; what is new is its description.
    const link = await within(nav).findByRole("link", { name: "Shared with me", description: "Something new" });
    expect(link.getAttribute("href")).toBe("/shared");
    cleanup();
    open("/photos/family", world({ sharedLibraries: [{ slug: "aunt", name: "Aunt", level: "reader", new: false }], shared: [{ album_id: "A", title: "Holiday", count: 2, new: false }] }));
    await screen.findByText(/timeline family/);
    const again = await within(screen.getAllByRole("navigation", { name: "Views" })[0]!).findByRole("link", { name: "Shared with me" });
    expect(again.getAttribute("aria-describedby")).toBeNull();
    expect(again.textContent).not.toContain("Something new");
  });

  it("offers Family & friends to an account in the side navigation and More", async () => {
    open("/photos/family", world());
    await screen.findByText(/timeline family/);
    const nav = screen.getAllByRole("navigation", { name: "Views" })[0]!;
    expect(within(nav).getByRole("link", { name: "Family & friends" }).getAttribute("href")).toBe("/family");
    cleanup();
    open("/more", world());
    const more = await screen.findByRole("heading", { name: "More" });
    expect(within(more.closest("main")!).getByRole("link", { name: "Family & friends" }).getAttribute("href")).toBe("/family");
  });
});

describe("hiding the sidebar", () => {
  /** A window `width` px wide, for the queries the page asks. */
  const windowOf = (width: number) =>
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: width >= Number(/min-width: (\d+)px/.exec(query)?.[1] ?? 0),
      media: query,
      addEventListener() {},
      removeEventListener() {},
    }));
  const sidebar = () => document.querySelector<HTMLElement>("[data-sidebar]")!;
  const hidden = () => sidebar().classList.contains("invisible");

  afterEach(() => act(() => showSidebar(true, true)));

  it("is by a button in it, which leaves the focus on the one in the page's toolbar that shows it again, and is kept in the browser", async () => {
    windowOf(1440);
    open("/more", world());
    fireEvent.click(await screen.findByRole("button", { name: "Hide sidebar" }));
    expect(hidden()).toBe(true);
    expect(window.localStorage.getItem("fotela.sidebar")).toBe("hidden");
    const show = screen.getByRole("button", { name: "Show sidebar" });
    await waitFor(() => expect(document.activeElement).toBe(show));
    fireEvent.click(show);
    expect(hidden()).toBe(false);
    expect(window.localStorage.getItem("fotela.sidebar")).toBe("shown");
    expect(screen.queryByRole("button", { name: "Show sidebar" })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Hide sidebar" })));
  });

  it("is how a window narrower than 900 px starts; it opens over the page until Escape, a press outside or a link followed, and that is not kept", async () => {
    windowOf(820);
    const { router } = open("/more", world());
    const show = await screen.findByRole("button", { name: "Show sidebar" });
    expect(hidden()).toBe(true);
    fireEvent.click(show);
    expect(hidden()).toBe(false);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(hidden()).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Show sidebar" }));
    fireEvent.pointerDown(sidebar().previousElementSibling!);
    expect(hidden()).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Show sidebar" }));
    fireEvent.click(within(sidebar()).getByRole("link", { name: "Library" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
    await waitFor(() => expect(hidden()).toBe(true));
    expect(window.localStorage.getItem("fotela.sidebar")).not.toBe("hidden");
  });

  it("can be shown on a page that has no toolbar", async () => {
    windowOf(820);
    open("/nothing-here", world());
    fireEvent.click(await screen.findByRole("button", { name: "Show sidebar" }));
    expect(hidden()).toBe(false);
  });

  it("stays open over the page while the address's search changes, closes on a link to the page shown, and leaves Escape to an open dialog", async () => {
    windowOf(820);
    const { router } = open("/more", world());
    fireEvent.click(await screen.findByRole("button", { name: "Show sidebar" }));
    await act(() => router.navigate({ to: "/more", search: { library: "family" }, replace: true }));
    expect(hidden()).toBe(false);
    const dialog = document.body.appendChild(document.createElement("dialog"));
    dialog.setAttribute("open", "");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(hidden()).toBe(false);
    dialog.remove();
    fireEvent.click(within(sidebar()).getByRole("link", { name: "Library" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/photos/family"));
    fireEvent.click(screen.getByRole("button", { name: "Show sidebar" }));
    fireEvent.click(within(sidebar()).getByRole("link", { name: "Library" }));
    expect(hidden()).toBe(true);
  });

  it("is of the settings' own sidebar too, with the way back to the photos in it", async () => {
    windowOf(1440);
    open("/settings/account", world());
    await screen.findByText("account screen");
    const settings = within(sidebar()).getByRole("navigation", { name: "Settings" });
    expect(within(settings).getByRole("link", { name: "Photos" }).getAttribute("href")).toBe("/photos/family");
    expect(within(sidebar()).queryByRole("navigation", { name: "Views" })).toBeNull();
    expect(within(sidebar()).getByRole("button", { name: "Hide sidebar" })).toBeTruthy();
  });
});

describe("the old accounts settings address", () => {
  it("sends the old accounts settings address to Family & friends", async () => {
    const { router } = open("/settings/accounts", world());
    await screen.findByRole("heading", { name: "Family & friends" });
    expect(router.state.location.pathname).toBe("/family");
  });

  it("shows the join page without a session and without the frame", async () => {
    // With no token in the address the join page says the link does not work, without asking anything.
    open("/join", world({ session: { setup: false, no_login: false } }));
    expect(await screen.findByRole("heading", { name: "This link doesn't work" })).toBeTruthy();
    expect(screen.queryByText("login form")).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Views" })).toBeNull();
  });
});

describe("the backup line", () => {
  const backup = (over: Record<string, unknown> = {}) => ({ supported: true, settable: true, external_libraries: [], ...over });
  const last = (complete: boolean, time = "2026-12-01T10:00:00Z") => ({ backup_id: "b1", time, complete });
  const administrator = (over: Partial<World>) => world({ session: { setup: false, no_login: false, account: admin }, ...over });
  const line = () => screen.queryByRole("link", { name: /^This server/ });

  it("is not shown to a member, who does not ask for the backup at all", async () => {
    const { calls } = open("/photos/family", world({ backup: backup({ dir: "/backups", last: last(true) }) }));
    await screen.findByText(/timeline family/);
    // The sidebar has asked for what it shows: an administrator's line would have asked by now (the tests below).
    await waitFor(() => expect(calls).toContain("/api/v1/shared"));
    await new Promise((done) => setTimeout(done, 50));
    expect(calls).not.toContain("/api/backup");
    expect(line()).toBeNull();
  });

  it("tells an administrator how long ago the server was backed up, and leads to Settings › Backup", async () => {
    const time = new Date(Date.now() - 2 * 3600_000 - 60_000).toISOString();
    const { calls } = open("/photos/family", administrator({ backup: backup({ dir: "/backups", last: last(true, time) }) }));
    const link = await screen.findByRole("link", { name: /^This server/ });
    expect(calls).toContain("/api/backup");
    expect(link.textContent).toBe("This serverBacked up 2 hours ago");
    expect(link.querySelector("time")?.getAttribute("datetime")).toBe(time);
    expect(link.getAttribute("href")).toContain("/admin/backup");
  });

  it("tells an administrator when the last backup is not complete, or an attempt failed after a complete one", async () => {
    open("/photos/family", administrator({ backup: backup({ dir: "/backups", last: last(false) }) }));
    expect((await screen.findByRole("link", { name: /^This server/ })).textContent).toBe("This serverLast backup not complete");
    cleanup();
    open("/photos/family", administrator({ backup: backup({ dir: "/backups", last: last(true), failed: { time: "2026-12-02T10:00:00Z", message: "disk full" } }) }));
    expect((await screen.findByRole("link", { name: /^This server/ })).textContent).toBe("This serverLast backup not complete");
  });

  it("tells an administrator when no backup is set up, or none made yet, and leads to Settings › Backup", async () => {
    open("/photos/family", administrator({ backup: backup() }));
    const none = await screen.findByRole("link", { name: /^This server/ });
    expect(none.textContent).toBe("This serverNo backup set up");
    expect(none.getAttribute("href")).toContain("/admin/backup");
    cleanup();
    open("/photos/family", administrator({ backup: backup({ dir: "/backups" }) }));
    expect((await screen.findByRole("link", { name: /^This server/ })).textContent).toBe("This serverNot backed up yet");
  });
});
