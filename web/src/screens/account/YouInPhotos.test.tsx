import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../api/queries";
import { YouInPhotos } from "./YouInPhotos";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const member = (more: Record<string, unknown> = {}) => ({ member_id: "M1", name: "Wei", has_account: true, memorial: false, rename_self: true, has_picture: false, ...more });
const cover = { asset: "A1", box: [1, 2, 3, 4] };

type Sent = { url: string; body: Record<string, unknown> };

function world({ me = true, linked = true, picture = false }: { me?: boolean; linked?: boolean; picture?: boolean } = {}) {
  const sent: Sent[] = [];
  const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 });
  const mine = member({ has_picture: picture });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if ((init?.method ?? "GET") === "POST") sent.push({ url, body: JSON.parse(String(init?.body)) });
      if (url === "/api/v1/session") return json({ account: { account_id: "A", login: "wei", name: "Wei", role: "member" } });
      if (url === "/api/v1/libraries") return json({ libraries: [{ library_id: "L1", slug: "family", name: "Family", level: "owner", uploads: false, dated: 1, undated: 0, trashed: 0 }] });
      if (url === "/api/v1/family") return json({ ...(me ? { me: "M1" } : {}), members: me ? [mine] : [], relations: [] });
      if (url === "/api/v1/family/me") return json({ me: "M1", members: [mine], relations: [] });
      if (url === "/api/v1/family/members/M1") return json({ member: mine });
      if (url.endsWith("/faces")) return json({ enabled: true, model: "m", progress: { running: false, done: 1, total: 1 }, queue: 0, people: 1 });
      if (url.endsWith("/people")) return json({ people: linked ? [{ person_id: "P1", name: "Jun", faces: 5, cover, member: { member_id: "M1" } }] : [] });
      if (url.includes("/assets?")) return json({ items: [{ id: "A2", mime: "image/jpeg", version: "v", thumb: true }], more: false });
      if (url === "/api/v1/assets/A2") {
        return json({ id: "A2", mime: "image/jpeg", version: "v", thumb: true, faces: [{ box: [5, 6, 7, 8], state: "assigned", person_id: "P1", name: "Jun" }], sort_ts: 0, imported_at: "x", favorite: false, tags: [], albums: [], files: [] });
      }
      return new Response(null, { status: 404 });
    }),
  );
  return sent;
}

function show() {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <YouInPhotos />
    </QueryClientProvider>,
  );
}

describe("you in photos", () => {
  it("chooses a picture from the viewer's own faces", async () => {
    const sent = world();
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Choose your picture" }));
    const faces = await screen.findAllByRole("button", { name: "Use this face of Jun" });
    await waitFor(() => expect(screen.getAllByRole("button", { name: "Use this face of Jun" })).toHaveLength(2));
    fireEvent.click(faces[0]!);
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.url).toBe("/api/v1/family/members/M1");
    expect(sent[0]!.body).toEqual({ picture: { library_id: "L1", asset_id: "A1", box: [1, 2, 3, 4] } });
  });

  it("says who may rename the viewer and changes it", async () => {
    const sent = world();
    show();
    expect(await screen.findByRole("heading", { name: "In photos" })).toBeTruthy();
    const only = (await screen.findByRole("radio", { name: "Only me" })) as HTMLInputElement;
    await waitFor(() => expect(only.checked).toBe(true));
    fireEvent.click(screen.getByRole("radio", { name: "Anyone who can organise the library" }));
    await screen.findByText("Saved.");
    expect(sent).toEqual([{ url: "/api/v1/family/members/M1", body: { rename_self: false } }]);
  });

  it("starts at anyone may rename without a member of one's own, and makes the member before saying only me", async () => {
    const sent = world({ me: false });
    show();
    const anyone = (await screen.findByRole("radio", { name: "Anyone who can organise the library" })) as HTMLInputElement;
    expect(anyone.checked).toBe(true);
    fireEvent.click(screen.getByRole("radio", { name: "Only me" }));
    await screen.findByText("Saved.");
    expect(sent).toEqual([
      { url: "/api/v1/family/me", body: {} },
      { url: "/api/v1/family/members/M1", body: { rename_self: true } },
    ]);
  });

  it("offers Is one of these you when the viewer is in no photo", async () => {
    world({ me: false, linked: false });
    show();
    await screen.findByText("You are not linked to anyone in photos yet.");
    expect(screen.queryByRole("button", { name: "Choose your picture" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Is one of these you?" }));
    await waitFor(() => expect(screen.queryByText("You are not linked to anyone in photos yet.")).not.toBeNull());
  });
});
