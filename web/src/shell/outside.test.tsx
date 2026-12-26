import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { Login } from "../screens/Login";
import { admin, openAt, type Route } from "../screens/console/world.test-helper";
import { loadedAgain, takeOutcome } from "./outside";

const NAME = "Example sign-in";
const anna = { ...admin, outside: true };
const session = (more: Record<string, unknown> = {}) => ({ setup: false, no_login: false, sign_in: { name: NAME }, account: anna, ...more });
const plan = { older_than_s: 2_592_000, libraries: [{ slug: "family", assets: 3, bytes: 4_100_000, leftovers: 0 }] };

/** The page has been loaded at this address. */
function loadedAt(address: string) {
  window.history.replaceState(null, "", address);
  loadedAgain();
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  loadedAt("/");
});

describe("how coming back from the sign-in service ended", () => {
  it("is read once from the address and taken out of it, and the rest of the address stays", () => {
    loadedAt("/welcome?step=photos#sign-in=refused");
    expect(takeOutcome()).toBe("refused");
    expect(window.location.href.endsWith("/welcome?step=photos")).toBe(true);
    expect(takeOutcome()).toBe("refused");
  });

  it("is one of the server's words, or nothing", () => {
    loadedAt("/login#sign-in=<b>you have won</b>");
    expect(takeOutcome()).toBeNull();
    expect(window.location.hash).toBe("");
    loadedAt("/reset#fr1_abc");
    expect(takeOutcome()).toBeNull();
    expect(window.location.hash).toBe("#fr1_abc");
  });
});

describe("the login form of a server that names a sign-in service", () => {
  const show = (service?: string) =>
    render(
      <QueryClientProvider client={createQueryClient()}>
        <Login service={service} />
      </QueryClientProvider>,
    );

  it("offers the service beside the form, and only then", () => {
    show(NAME);
    expect(screen.getByRole("link", { name: `Sign in with ${NAME}` }).getAttribute("href")).toBe("/sign-in/start");
    expect(screen.getByLabelText("Password")).toBeTruthy();
    cleanup();
    show();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("says why the person was not signed in, each time in the page's own words", () => {
    for (const [word, said] of [
      ["stale", /had ended/],
      ["cancelled", `You did not sign in with ${NAME}.`],
      ["refused", /could not sign you in here/],
      ["wait", /Too many tries/],
      ["insecure", /only at an https address/],
    ] as const) {
      loadedAt(`/login#sign-in=${word}`);
      show(NAME);
      expect(within(screen.getByRole("alert")).getByText(said)).toBeTruthy();
      cleanup();
    }
  });

  it("says it once: a form shown later on the same page is an ordinary one", () => {
    loadedAt("/login#sign-in=refused");
    show(NAME);
    cleanup();
    show(NAME);
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("when a session ends on the page", () => {
  const loggedOut = { status: 401, body: { error: "not logged in", code: "not_logged_in" } };
  const offered = async () => {
    expect((await screen.findByRole("link", { name: `Sign in with ${NAME}` })).getAttribute("href")).toBe("/sign-in/start");
    expect(screen.queryByText("Anna")).toBeNull();
  };

  it("the login form still offers the service after logging out", async () => {
    openAt("/settings/account", { "GET /api/v1/session": { body: session() }, "DELETE /api/v1/session": { status: 204, body: null } });
    fireEvent.click(await screen.findByRole("button", { name: "Log out" }));
    await offered();
  });

  it("and when the server says that nobody is logged in any more", async () => {
    openAt("/settings/maintenance", { "GET /api/v1/session": { body: session() }, "GET /api/admin/trash": loggedOut });
    await offered();
  });
});

describe("the password asked again, of a person who has none", () => {
  const PATH = "/settings/maintenance";
  const openTrash = async (routes: Record<string, Route>) => {
    // The memory router holds the address; the screen's name is read from the browser's.
    loadedAt(PATH);
    const opened = openAt(PATH, { "GET /api/admin/trash": { body: plan }, "POST /api/admin/trash/empty": { status: 202, body: {} }, ...routes });
    fireEvent.click(await screen.findByRole("button", { name: "Empty the trash now" }));
    return { ...opened, dialog: await screen.findByRole("dialog") };
  };
  const send = (dialog: HTMLElement) => fireEvent.submit(dialog.querySelector("form")!);

  it("is a way to sign in again that comes back to this screen, and nothing is sent before", async () => {
    const { dialog, sent } = await openTrash({ "GET /api/v1/session": { body: session() } });
    expect(within(dialog).queryByLabelText("Your password")).toBeNull();
    const link = within(dialog).getByRole("link", { name: `Sign in again with ${NAME}` });
    expect(link.getAttribute("href")).toBe("/sign-in/start?again=1&to=maintenance");
    send(dialog);
    expect(await within(dialog).findByText(`Sign in again with ${NAME} first.`)).toBeTruthy();
    expect(sent).toEqual([]);
  });

  it("is not in the way once they have signed in again", async () => {
    const { dialog, sent } = await openTrash({ "GET /api/v1/session": { body: session({ confirmed_s: 280 }) } });
    expect(within(dialog).getByText(`You have just signed in again with ${NAME}. Go on.`)).toBeTruthy();
    expect(within(dialog).queryByRole("link")).toBeNull();
    send(dialog);
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/trash/empty", method: "POST", body: { password: "" } }]));
  });

  it("is asked for again when the server says it has ended", async () => {
    const ended = { status: 403, body: { error: "sign in again with the sign-in service first", code: "sign_in_again" } };
    const { dialog, world } = await openTrash({ "GET /api/v1/session": { body: session({ confirmed_s: 280 }) }, "POST /api/admin/trash/empty": ended });
    world.routes["GET /api/v1/session"] = { body: session() };
    send(dialog);
    expect(await within(dialog).findByText(/more than 5 minutes since you signed in again/)).toBeTruthy();
    expect(await within(dialog).findByRole("link", { name: `Sign in again with ${NAME}` })).toBeTruthy();
  });

  it("ends on the page when it ends on the server", async () => {
    const { dialog, world } = await openTrash({ "GET /api/v1/session": { body: session({ confirmed_s: 0.2 }) } });
    world.routes["GET /api/v1/session"] = { body: session() };
    expect(await within(dialog).findByRole("link", { name: `Sign in again with ${NAME}` })).toBeTruthy();
  });

  it("stays a password for a person who has one, whatever the server names", async () => {
    const { dialog } = await openTrash({ "GET /api/v1/session": { body: session({ account: admin }) } });
    expect(within(dialog).getByLabelText("Your password")).toBeTruthy();
    expect(within(dialog).queryByRole("link")).toBeNull();
  });

  it("says above the screen when it did not work, until that is closed", async () => {
    loadedAt(`${PATH}#sign-in=refused`);
    openAt(PATH, { "GET /api/admin/trash": { body: plan }, "GET /api/v1/session": { body: session() } });
    const said = await screen.findByRole("alert");
    expect(within(said).getByText(/did not say that it was you/)).toBeTruthy();
    fireEvent.click(within(said).getByRole("button", { name: "Close" }));
    expect(screen.queryByText(/did not say that it was you/)).toBeNull();
  });
});
