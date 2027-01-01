import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { facesState, mismatch } from "../../api/shapes";
import { facesOn } from "../../faces/world.test-helper";
import { counts, openAt, refusal, serverState } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin/libraries/family?library=family";
const server = { "GET /api/admin/server": { body: serverState({ libraries: [counts("family"), counts("trips")] }) } };
const both = [
  { name: "sface", available: true },
  { name: "edgeface", available: true, personal_use_only: true },
];

const page = () => within(screen.getByRole("main"));
/** The page of a library, once it has the library's name. */
const pageOnceRead = async () => {
  await screen.findByRole("heading", { name: "Name family", level: 1 });
  return page();
};

describe("faces on a library's page", () => {
  it("turns faces on for a library with its one switch", async () => {
    let now = facesOn({ enabled: false });
    const { sent } = openAt(PATH, {
      ...server,
      "GET /api/v1/libraries/family/faces": () => ({ body: now }),
      "POST /api/admin/libraries/family/faces": (body) => {
        now = { ...now, ...(body as object) };
        return { body: now };
      },
    });
    const find = await screen.findByRole("switch", { name: "Find faces in Name family" });
    expect((find as HTMLInputElement).checked).toBe(false);
    fireEvent.click(find);
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/family/faces", method: "POST", body: { enabled: true } }]));
    await waitFor(() => expect((screen.getByRole("switch", { name: "Find faces in Name family" }) as HTMLInputElement).checked).toBe(true));
  });

  it("names the server's model and leads to the page where it is chosen", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn() } });
    const link = await (await pageOnceRead()).findByRole("link", { name: /^Face model/ });
    expect(link.textContent).toBe("Face modelStandard (SFace)");
    expect(link.getAttribute("href")).toBe("/admin/faces?library=family");
    expect(page().queryByRole("radio")).toBeNull();
  });

  it("says why the model cannot be used, and shows one this page does not know as itself", async () => {
    const reason = "Its model file is not on this server.";
    const models = [{ name: "sface", available: true }, { name: "edgeface", available: false, personal_use_only: true, reason }];
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ model: "edgeface", models }) } });
    expect((await (await pageOnceRead()).findByRole("link", { name: /^Face model/ })).textContent).toBe(`Face model${reason}More accurate (EdgeFace)`);
    cleanup();
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ model: "arcface", models: both }) } });
    expect((await (await pageOnceRead()).findByRole("link", { name: /^Face model/ })).textContent).toContain("arcface");
  });

  it("says why the server refused a change", async () => {
    openAt(PATH, {
      ...server,
      "GET /api/v1/libraries/family/faces": { body: facesOn({ enabled: false }) },
      "POST /api/admin/libraries/family/faces": refusal(400, "the faces helper did not pass its check"),
    });
    fireEvent.click(await screen.findByRole("switch", { name: "Find faces in Name family" }));
    expect(await screen.findByText("the faces helper did not pass its check")).toBeTruthy();
  });

  it("shows how far finding faces has got", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ progress: { done: 1200, total: 5300, running: true } }) } });
    expect(await (await pageOnceRead()).findByText("Finding faces: 1,200 of 5,300 photos")).toBeTruthy();
  });

  it("says why photos wait while no photo worker can be used", async () => {
    const waiting = { reason: "The photo worker is busy with another household's photos.", since: "2026-12-24T10:00:00Z" };
    const state = facesOn({ progress: { done: 1, total: 3, running: true }, waiting });
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: state } });
    const card = await pageOnceRead();
    expect(await card.findByText(waiting.reason)).toBeTruthy();
    expect(card.getByText(/Photos wait since/)).toBeTruthy();
  });

  it("says that no photo worker has the model without a date", async () => {
    const waiting = { reason: "No photo worker has this version of the face model." };
    const state = facesOn({ progress: { done: 1, total: 3, running: true }, waiting });
    expect(mismatch(facesState, state)).toBeNull();
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: state } });
    const card = await pageOnceRead();
    expect(await card.findByText(waiting.reason)).toBeTruthy();
    expect(card.queryByText(/Photos wait since/)).toBeNull();
  });

  it("shows nothing of faces for a library whose faces route answers 404", async () => {
    const { reads } = openAt("/admin/libraries/trips", server);
    await screen.findByRole("heading", { name: "Name trips", level: 1 });
    await waitFor(() => expect(reads["/api/v1/libraries/trips/faces"]).toBeGreaterThan(0));
    await waitFor(() => expect(screen.getByRole("heading", { name: "Details" })).toBeTruthy());
    expect(screen.queryByRole("heading", { name: "Faces" })).toBeNull();
    expect(screen.queryByRole("switch", { name: /Find faces/ })).toBeNull();
  });
});
