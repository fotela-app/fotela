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

const PATH = "/settings/libraries?library=family";
const server = { "GET /api/admin/server": { body: serverState({ libraries: [counts("family"), counts("trips")] }) } };
const both = [
  { name: "sface", available: true },
  { name: "edgeface", available: true, personal_use_only: true },
];

const card = (name: string) => within(screen.getByRole("main")).getByText(name).closest("li")!;
/** The card of a library, once the section has its libraries and their faces. */
const cardOnceRead = async (name: string) => {
  await screen.findByText(name);
  return card(name);
};

describe("faces in the libraries section", () => {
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

  it("offers EdgeFace disabled, with why, when this server does not have it, and says it is for personal use only", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn() } });
    const model = await within(await cardOnceRead("Name family")).findByRole("radiogroup", { name: "Face model of Name family" });
    const edgeface = within(model).getByRole("radio", { name: "More accurate (EdgeFace)" }) as HTMLInputElement;
    expect(edgeface.disabled).toBe(true);
    const why = model
      .getAttribute("aria-describedby")!
      .split(" ")
      .map((id) => document.getElementById(id)!.textContent);
    expect(why).toEqual(["More accurate (EdgeFace): For personal, non-commercial use only. Not available on this server: its model file is missing or failed its check."]);
    const standard = within(model).getByRole("radio", { name: "Standard (SFace)" }) as HTMLInputElement;
    expect(standard.checked).toBe(true);
    expect(standard.disabled).toBe(false);
  });

  it("shows a model the library records and this server does not offer as itself, not as another", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ model: "arcface", models: both }) } });
    const model = await within(await cardOnceRead("Name family")).findByRole("radiogroup", { name: "Face model of Name family" });
    const arcface = within(model).getByRole("radio", { name: "arcface" }) as HTMLInputElement;
    expect(arcface.checked).toBe(true);
    expect(arcface.disabled).toBe(true);
  });

  it("says before changing the model that faces are found again and names are kept, and sends the model", async () => {
    const { sent } = openAt(PATH, {
      ...server,
      "GET /api/v1/libraries/family/faces": { body: facesOn({ models: both, fetch_bytes: 52_000_000_000 }) },
      "POST /api/admin/libraries/family/faces": (body) => ({ body: facesOn({ models: both, ...(body as object) }) }),
    });
    const model = await within(await cardOnceRead("Name family")).findByRole("radiogroup", { name: "Face model of Name family" });
    fireEvent.click(within(model).getByRole("radio", { name: "More accurate (EdgeFace)" }));
    // Cancelled, the choice shows the model the library has.
    fireEvent.click(within(await screen.findByRole("dialog", { name: "Change to More accurate (EdgeFace)?", hidden: true })).getByRole("button", { name: "Cancel", hidden: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { hidden: true })).toBeNull());
    expect((within(model).getByRole("radio", { name: "Standard (SFace)" }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(model).getByRole("radio", { name: "More accurate (EdgeFace)" }));
    const dialog = await screen.findByRole("dialog", { name: "Change to More accurate (EdgeFace)?", hidden: true });
    expect(within(dialog).getByText(/look for faces again in every photo in Name family\. This runs in the background/)).toBeTruthy();
    expect(within(dialog).getByText("Your photos, the names you gave and your answers are kept. An answer that fits no face the new model finds is listed in Review.")).toBeTruthy();
    expect(within(dialog).getByText("For this, about 52 GB of photos is fetched from the storage of the originals.")).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Change and look again", hidden: true }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/family/faces", method: "POST", body: { model: "edgeface" } }]));
  });

  it("says that no photo is looked at now when the model is changed while finding faces is off", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ enabled: false, models: both, fetch_bytes: 52_000_000_000 }) } });
    const model = await within(await cardOnceRead("Name family")).findByRole("radiogroup", { name: "Face model of Name family" });
    fireEvent.click(within(model).getByRole("radio", { name: "More accurate (EdgeFace)" }));
    const dialog = await screen.findByRole("dialog", { name: "Change to More accurate (EdgeFace)?", hidden: true });
    expect(within(dialog).getByText(/Finding faces is off in Name family, so no photo is looked at now\./)).toBeTruthy();
    expect(within(dialog).queryByText(/52 GB/)).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Change model", hidden: true })).toBeTruthy();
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
    expect(await within(await cardOnceRead("Name family")).findByText("Finding faces: 1,200 of 5,300 photos")).toBeTruthy();
  });

  it("says why photos wait while no photo worker can be used", async () => {
    const waiting = { reason: "The photo worker is busy with another household's photos.", since: "2026-12-24T10:00:00Z" };
    const state = facesOn({ progress: { done: 1, total: 3, running: true }, waiting });
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: state } });
    const card = await cardOnceRead("Name family");
    expect(await within(card).findByText(waiting.reason)).toBeTruthy();
    expect(within(card).getByText(/Photos wait since/)).toBeTruthy();
  });

  it("says that no photo worker has the model without a date", async () => {
    const waiting = { reason: "No photo worker has this version of the face model." };
    const state = facesOn({ progress: { done: 1, total: 3, running: true }, waiting });
    expect(mismatch(facesState, state)).toBeNull();
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: state } });
    const card = await cardOnceRead("Name family");
    expect(await within(card).findByText(waiting.reason)).toBeTruthy();
    expect(within(card).queryByText(/Photos wait since/)).toBeNull();
  });

  it("shows nothing of faces for a library whose faces route answers 404", async () => {
    const { reads } = openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn() } });
    await within(await cardOnceRead("Name family")).findByRole("switch", { name: "Find faces in Name family" });
    await waitFor(() => expect(reads["/api/v1/libraries/trips/faces"]).toBeGreaterThan(0));
    expect(within(card("Name trips")).queryByText("Faces")).toBeNull();
    expect(within(card("Name trips")).queryByRole("switch", { name: /Find faces/ })).toBeNull();
  });
});
