import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { createAppRouter } from "../router";
import { formatMonth } from "../i18n";
import { monthBounds } from "./zonePreview";

vi.mock("./Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

const lib = (slug: string, level = "owner") => ({ library_id: `L${slug}`, slug, name: `Name ${slug}`, level, uploads: true, dated: 5, undated: 5, trashed: 0 });
const answer = (converted = 3, zone = "Europe/Berlin") => ({ applied: false, zone, zone_data: "2025a", converted, outside_range: 2, changed_since: 1 });

type World = {
  libraries: unknown[];
  flagged: Record<string, unknown>;
  flaggedAfter: unknown;
  posts: { slug: string; body: Record<string, unknown>; release: () => void }[];
  hold: boolean;
  session: unknown;
  reply: (body: Record<string, unknown>) => Response;
};

function open(over: Partial<World> = {}, path = "/settings/time-zones?library=family") {
  const w: World = {
    libraries: [lib("family"), lib("trips")],
    flagged: { family: { months: [{ month: "2024-02", count: 4 }, { month: "2024-03", count: 1 }], other: 2 }, trips: { months: [{ month: "2023-01", count: 1 }], other: 0 } },
    flaggedAfter: undefined,
    posts: [],
    hold: false,
    session: { setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role: "member" } },
    reply: (body) => new Response(JSON.stringify(answer(3, String(body["zone"]))), { status: 200 }),
    ...over,
  };
  let applied = false;
  const sent: { slug: string; body: Record<string, unknown> }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, statusText: "Text" });
      if (url === "/api/v1/session") return json(w.session);
      if (url === "/api/v1/libraries") return json({ libraries: w.libraries });
      if (url === "/api/time-zones") return json({ zones: ["Europe/Berlin", "Asia/Tokyo"] });
      const m = /^\/api\/libraries\/([^/]+)\/time-zone$/.exec(url);
      if (m) {
        const slug = m[1]!;
        if (init?.method === "POST") {
          const body = JSON.parse(String(init.body)) as Record<string, unknown>;
          sent.push({ slug, body });
          if (body["apply"] === true) applied = true;
          if (w.hold) await new Promise<void>((release) => w.posts.push({ slug, body, release }));
          return w.reply(body);
        }
        if (applied && w.flaggedAfter !== undefined) return json(w.flaggedAfter);
        return json(w.flagged[slug]);
      }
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
  return { w, sent, router };
}

const field = (name: string) => screen.getByLabelText(name) as HTMLInputElement;
const type = (name: string, value: string) => fireEvent.change(field(name), { target: { value } });
const apply = () => screen.getByRole("button", { name: "Apply" }) as HTMLButtonElement;
const monthName = (month: string) => formatMonth(`${month}-01T00:00:00`)!;
const radio = (name: string) => screen.getByRole("radio", { name }) as HTMLInputElement;
const otherDates = () => fireEvent.click(radio("Other dates…"));
const posts = (sent: { body: Record<string, unknown> }[], applying: boolean) => sent.filter((p) => p.body["apply"] === applying);

async function ready() {
  await screen.findByRole("heading", { name: "Time zones" });
  await screen.findByLabelText("Zone");
}

async function previewOf(zone: string) {
  type("Zone", zone);
  fireEvent.click(screen.getByRole("button", { name: "Preview" }));
  await waitFor(() => expect(apply().disabled).toBe(false));
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("monthBounds", () => {
  it.each([
    ["2024-01", "2024-01-01", "2024-01-31"],
    ["2024-04", "2024-04-01", "2024-04-30"],
    ["2023-02", "2023-02-01", "2023-02-28"],
    ["2024-02", "2024-02-01", "2024-02-29"],
    ["1900-02", "1900-02-01", "1900-02-28"],
    ["2000-02", "2000-02-01", "2000-02-29"],
  ])("gives the first and last day of %s", (month, first, last) => {
    expect(monthBounds(month)).toEqual([first, last]);
  });
});

describe("the time-zone screen", () => {
  it("writes the months in the catalogue's language with their counts and chooses the first", async () => {
    open();
    await ready();
    expect(radio(monthName("2024-02")).checked).toBe(true);
    expect(radio(monthName("2024-03")).checked).toBe(false);
    expect(radio(monthName("2024-02")).closest("label")!.textContent).toContain("4 photos");
    expect(radio(monthName("2024-03")).closest("label")!.textContent).toContain("1 photo");
    expect(screen.queryByLabelText("From")).toBeNull();
    expect(screen.getByText("2 flagged photos have no usable time and cannot be converted here.")).toBeTruthy();
  });

  it("sends the dates of the chosen month with the preview", async () => {
    const { sent } = open();
    await ready();
    await previewOf("Europe/Berlin");
    expect(sent[0]!.body).toEqual({ zone: "Europe/Berlin", from: "2024-02-01", to: "2024-02-29", apply: false });
    fireEvent.click(radio(monthName("2024-03")));
    expect(apply().disabled).toBe(true);
    await previewOf("Europe/Berlin");
    expect(sent[1]!.body).toEqual({ zone: "Europe/Berlin", from: "2024-03-01", to: "2024-03-31", apply: false });
  });

  it("sends the dates typed under Other dates, which are empty at first", async () => {
    const { sent } = open();
    await ready();
    otherDates();
    expect(field("From").value).toBe("");
    expect(field("To").value).toBe("");
    type("From", "2024-02-10");
    type("To", "2024-03-05");
    await previewOf("Europe/Berlin");
    expect(sent[0]!.body).toEqual({ zone: "Europe/Berlin", from: "2024-02-10", to: "2024-03-05", apply: false });
  });

  it("chooses Other dates when there is no month to choose", async () => {
    open({ flagged: { family: { months: [], other: 2 } } });
    await ready();
    expect(radio("Other dates…").checked).toBe(true);
    expect(field("From").value).toBe("");
  });

  it("chooses the first month left after an apply and still says what was converted", async () => {
    open({ flaggedAfter: { months: [{ month: "2024-03", count: 1 }], other: 0 } });
    await ready();
    await previewOf("Europe/Berlin");
    fireEvent.click(apply());
    await waitFor(() => expect(radio(monthName("2024-03")).checked).toBe(true));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("3 photos converted to Europe/Berlin."));
    expect(apply().disabled).toBe(true);
  });

  it("leads back to the account's settings when somebody is logged in", async () => {
    open();
    await ready();
    const back = within(screen.getByRole("main")).getByRole("link", { name: "Account settings" });
    expect(back.getAttribute("href")).toBe("/settings/account?library=family");
  });

  it("leads back to the library's page when login is off", async () => {
    open({ session: { setup: false, no_login: true } });
    await ready();
    const back = within(screen.getByRole("main")).getByRole("link", { name: "Name family" });
    expect(back.getAttribute("href")).toBe("/admin/libraries/family?library=family");
  });

  it("keeps Apply disabled and sends nothing with apply true before a preview", async () => {
    const { sent } = open();
    await ready();
    expect(apply().disabled).toBe(true);
    type("Zone", "Europe/Berlin");
    fireEvent.click(apply());
    fireEvent.submit(apply().closest("form")!);
    expect(posts(sent, true)).toHaveLength(0);
  });

  it("sends the trimmed zone and null for empty dates, then says what would happen", async () => {
    const { sent } = open();
    await ready();
    otherDates();
    await previewOf("  Europe/Berlin ");
    expect(sent[0]!.body).toEqual({ zone: "Europe/Berlin", from: null, to: null, apply: false });
    expect(screen.getByRole("status").textContent).toBe(
      "3 photos would be converted to Europe/Berlin. 2 are outside these dates. 1 was changed by hand and is left alone.",
    );
  });

  it.each(["Zone", "From", "To"])("disables Apply again when %s changes after a preview", async (name) => {
    open();
    await ready();
    otherDates();
    await previewOf("Europe/Berlin");
    type(name, name === "Zone" ? "Asia/Tokyo" : "2024-02-01");
    expect(apply().disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("drops the answer to an older preview", async () => {
    const { w } = open({ hold: true });
    await ready();
    type("Zone", "Europe/Berlin");
    fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => expect(w.posts).toHaveLength(1));
    type("Zone", "Asia/Tokyo");
    await act(async () => {
      w.posts[0]!.release();
    });
    expect(apply().disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("drops a preview that is on its way when the library changes", async () => {
    const { w, router } = open({ hold: true });
    await ready();
    type("Zone", "Europe/Berlin");
    fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    await waitFor(() => expect(w.posts).toHaveLength(1));
    await act(async () => {
      await router.navigate({ to: "/settings/$section", params: { section: "time-zones" }, search: { library: "trips" } });
    });
    await screen.findByRole("radio", { name: monthName("2023-01") });
    await act(async () => {
      w.posts[0]!.release();
    });
    expect(apply().disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("sends one request when Apply is pressed twice", async () => {
    const { w, sent } = open();
    await ready();
    otherDates();
    await previewOf("Europe/Berlin");
    w.hold = true;
    fireEvent.click(apply());
    fireEvent.click(apply());
    await waitFor(() => expect(posts(sent, true)).toHaveLength(1));
    expect(apply().disabled).toBe(true);
    await act(async () => {
      w.posts[0]!.release();
    });
    expect(posts(sent, true)).toHaveLength(1);
    expect(sent.at(-1)!.body).toEqual({ zone: "Europe/Berlin", from: null, to: null, apply: true });
  });

  it("says how many were converted and reads the months again", async () => {
    const { sent } = open({ flaggedAfter: { months: [{ month: "2024-03", count: 1 }], other: 0 } });
    await ready();
    await previewOf("Europe/Berlin");
    fireEvent.click(apply());
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("3 photos converted to Europe/Berlin."));
    await waitFor(() => expect(screen.queryByText(/2 flagged photos/)).toBeNull());
    expect(posts(sent, true)).toHaveLength(1);
  });

  it("goes to the timeline when nothing is left to convert", async () => {
    const { router } = open({ flaggedAfter: { months: [], other: 0 } });
    await ready();
    await previewOf("Europe/Berlin");
    fireEvent.click(apply());
    await screen.findByText("timeline family");
    expect(router.state.location.pathname).toBe("/photos/family");
    router.history.back();
    expect(router.state.location.pathname).not.toBe("/settings/time-zones");
  });

  it("shows the server's sentence for a zone that does not exist", async () => {
    open({ reply: () => new Response(JSON.stringify({ error: "no such zone: Mars/Base" }), { status: 400, statusText: "Bad" }) });
    await ready();
    type("Zone", "Mars/Base");
    fireEvent.click(screen.getByRole("button", { name: "Preview" }));
    expect((await screen.findByRole("alert")).textContent).toBe("no such zone: Mars/Base");
    expect(apply().disabled).toBe(true);
  });

  it("offers no form when no photo is flagged", async () => {
    open({ flagged: { family: { months: [], other: 0 } } });
    expect(await screen.findByText("Every photo in this library has its time zone")).toBeTruthy();
    expect(screen.queryByLabelText("Zone")).toBeNull();
  });

  it("offers no form to a reader of the library", async () => {
    open({ libraries: [lib("family", "reader")] });
    expect(await screen.findByText("You can look at this library but not change it.")).toBeTruthy();
    expect(screen.queryByLabelText("Zone")).toBeNull();
  });
});
