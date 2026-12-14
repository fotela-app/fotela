import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { CollectPanel } from "./CollectPanel";

type Link = { link_id: string; album_id: string; ends?: string; on: boolean; review: boolean; guests_see: boolean; changed: string; files: number };

let client: QueryClient;
let link: Link | null;
let shareOrigin: string | undefined;
let refuse: string | null;
let calls: { method: string; path: string; body: Record<string, unknown> | null }[];
const TOKEN = "k7Qm2xVdTn9p";
const DAY = 86_400_000;

const made = (): Link => ({ link_id: "L1", album_id: "A1", on: true, review: true, guests_see: false, changed: new Date().toISOString(), files: 0 });

beforeEach(() => {
  calls = [];
  link = null;
  shareOrigin = undefined;
  refuse = null;
  client = createQueryClient();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : null;
      calls.push({ method, path, body });
      const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
      const answer = () => json({ link, token: TOKEN, ...(shareOrigin ? { share_origin: shareOrigin } : {}) });
      if (method === "GET") return link ? answer() : json({ error: "no link" }, 404);
      if (refuse) return json({ error: refuse }, 400);
      if (path.endsWith("/remove")) {
        link = null;
        return new Response(null, { status: 204 });
      }
      if (path.endsWith("/collect")) {
        link = { ...made(), ...(body?.["ends"] ? { ends: String(body["ends"]) } : {}), review: body?.["review"] === true, guests_see: body?.["guests_see"] === true };
        return new Response(JSON.stringify({ link, token: TOKEN, ...(shareOrigin ? { share_origin: shareOrigin } : {}) }), { status: 201 });
      }
      const { linkId: _ignored, ...fields } = body ?? {};
      link = { ...link!, ...fields } as Link;
      if (body && "ends" in body && body["ends"] === null) delete link.ends;
      return json({ link });
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function open() {
  render(
    <QueryClientProvider client={client}>
      <CollectPanel albumId="A1" />
    </QueryClientProvider>,
  );
}

const posts = () => calls.filter((call) => call.method === "POST");

describe("the collect panel", () => {
  it("makes a link that ends in 30 days and makes guests' photos wait, by default", async () => {
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Make the link" }));
    await waitFor(() => expect(posts()).toHaveLength(1));
    const body = posts()[0]!.body as { ends: string; review: boolean; guests_see: boolean };
    expect(body.review).toBe(true);
    expect(body.guests_see).toBe(false);
    expect(Math.abs(Date.parse(body.ends) - (Date.now() + 30 * DAY))).toBeLessThan(2 * DAY);
    expect(((await screen.findByLabelText("The link")) as HTMLInputElement).value).toBe(`${window.location.origin}/c#${TOKEN}`);
    expect(screen.getByRole("img", { name: "QR code of the link" })).toBeTruthy();
    for (const call of calls) expect(call.path).not.toContain(TOKEN);
  });

  it("builds the address from the share origin when there is one", async () => {
    link = made();
    shareOrigin = "https://share.example";
    open();
    expect(((await screen.findByLabelText("The link")) as HTMLInputElement).value).toBe(`https://share.example/c#${TOKEN}`);
  });

  it("switches the link off and shows why it takes nothing", async () => {
    link = made();
    open();
    fireEvent.click(await screen.findByRole("switch", { name: "Taking photos" }));
    await waitFor(() => expect(posts()[0]?.body).toEqual({ on: false }));
    expect(await screen.findByText(/The link takes no photos/)).toBeTruthy();
    expect(screen.queryByLabelText("The link")).toBeNull();
    expect(screen.queryByRole("img", { name: "QR code of the link" })).toBeNull();
    fireEvent.click(screen.getByRole("switch", { name: "Taking photos" }));
    await waitFor(() => expect(posts()[1]?.body).toEqual({ on: true }));
  });

  it("says a link past its end has ended and offers a new end", async () => {
    link = { ...made(), ends: "2020-01-01T00:00:00Z" };
    open();
    expect(await screen.findByText("Ended")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "In a week" }));
    await waitFor(() => expect(typeof posts()[0]?.body?.["ends"]).toBe("string"));
    expect(Date.parse(String(posts()[0]?.body?.["ends"]))).toBeGreaterThan(Date.now());
  });

  it("changes the end and the two options", async () => {
    link = made();
    open();
    const ends = await screen.findByRole("group", { name: "Link ends" });
    fireEvent.click(within(ends).getByRole("radio", { name: "Never" }));
    await waitFor(() => expect(posts()[0]?.body).toEqual({ ends: null }));
    fireEvent.click(screen.getByRole("checkbox", { name: /Look before they appear/ }));
    await waitFor(() => expect(posts()[1]?.body).toEqual({ review: false }));
    fireEvent.click(screen.getByRole("checkbox", { name: /Guests see the album/ }));
    await waitFor(() => expect(posts()[2]?.body).toEqual({ guests_see: true }));
    fireEvent.click(within(ends).getByRole("radio", { name: "In a week" }));
    await waitFor(() => expect(typeof posts()[3]?.body?.["ends"]).toBe("string"));
  });

  it("asks before removing the link, then shows the way to make a new one", async () => {
    link = { ...made(), files: 3 };
    open();
    expect(await screen.findByText("3 photos added by guests so far.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove the link" }));
    expect(posts()).toHaveLength(0);
    expect(screen.getByText(/It never works again/)).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Remove the link" })[0]!);
    await waitFor(() => expect(posts()).toHaveLength(1));
    expect(posts()[0]!.path).toContain("/collect/L1/remove");
    expect(await screen.findByRole("button", { name: "Make the link" })).toBeTruthy();
  });

  it("shows the server's refusal", async () => {
    link = made();
    refuse = "the end is not in the future";
    open();
    const ends = await screen.findByRole("group", { name: "Link ends" });
    fireEvent.click(within(ends).getByRole("radio", { name: "Tomorrow" }));
    expect((await screen.findByRole("alert")).textContent).toContain("the end is not in the future");
  });
});
