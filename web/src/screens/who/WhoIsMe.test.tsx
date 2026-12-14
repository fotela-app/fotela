import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { WhoIsMe } from "./WhoIsMe";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const member = (id: string) => ({ member_id: id, name: "Wei", has_account: true, memorial: false, rename_self: true, has_picture: false });
const library = (slug: string, level: string) => ({ library_id: `L-${slug}`, slug, name: slug === "family" ? "Family" : "Work", level, uploads: false, dated: 1, undated: 0, trashed: 0 });
const cover = { asset: "A1", box: [1, 2, 3, 4] };

type Sent = { url: string; body: Record<string, unknown> };

function world(levels: Record<string, string>, withMe: boolean) {
  const sent: Sent[] = [];
  const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if ((init?.method ?? "GET") === "POST") sent.push({ url, body: JSON.parse(String(init?.body)) });
      if (url === "/api/v1/libraries") return json({ libraries: Object.entries(levels).map(([slug, level]) => library(slug, level)) });
      if (url === "/api/v1/family") return json({ ...(withMe ? { me: "M1" } : {}), members: withMe ? [member("M1")] : [], relations: [] });
      if (url === "/api/v1/family/me") return json({ me: "M1", members: [member("M1")], relations: [] });
      if (url === "/api/v1/family/members/M1") return json({ member: member("M1") });
      if (url.endsWith("/faces")) return json({ enabled: true, model: "m", progress: { running: false, done: 1, total: 1 }, queue: 0, people: 1 });
      if (url.endsWith("/people")) return json({ people: [{ person_id: `P-${url.split("/")[4]}`, name: "Jun", faces: 5, cover }, { person_id: "P-linked", name: "Taken", faces: 9, member: { member_id: "M7" } }] });
      if (url.endsWith("/ops")) return json({ seq: 1, op_id: "x", duplicate: false });
      return new Response(null, { status: 404 });
    }),
  );
  return sent;
}

function show(onDone: () => void) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <WhoIsMe onDone={onDone} />
    </QueryClientProvider>,
  );
}

describe("the question of which person in photos is the viewer", () => {
  it("links the chosen person to the viewer's own member and takes its face as the picture", async () => {
    const sent = world({ family: "owner" }, false);
    const done = vi.fn();
    show(done);
    fireEvent.click(await screen.findByRole("button", { name: /Jun/ }));
    await waitFor(() => expect(done).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("Taken")).toBeNull();
    expect(sent.map((one) => one.url)).toEqual(["/api/v1/family/me", "/api/v1/libraries/family/ops", "/api/v1/family/members/M1"]);
    expect(sent[1]!.body).toMatchObject({ op: "person.link", args: { person_id: "P-family", member_id: "M1" } });
    expect(sent[2]!.body).toEqual({ picture: { library_id: "L-family", asset_id: "A1", box: [1, 2, 3, 4] } });
  });

  it("leaves out libraries the viewer only reads, and is skipped when nothing is left", async () => {
    const sent = world({ family: "reader" }, true);
    const done = vi.fn();
    show(done);
    await waitFor(() => expect(done).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("Is one of these you?")).toBeNull();
    expect(sent).toEqual([]);
  });

  it("ends with None of these and links nothing", async () => {
    const sent = world({ family: "owner", work: "writer" }, true);
    const done = vi.fn();
    show(done);
    await screen.findByText("Is one of these you?");
    expect(screen.getAllByRole("button", { name: /Jun/ })).toHaveLength(2);
    fireEvent.click(screen.getByRole("button", { name: "None of these" }));
    expect(done).toHaveBeenCalledTimes(1);
    expect(sent).toEqual([]);
  });
});
