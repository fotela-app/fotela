import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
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
    const find = await screen.findByRole("checkbox", { name: "Find faces in Name family" });
    expect((find as HTMLInputElement).checked).toBe(false);
    fireEvent.click(find);
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/family/faces", method: "POST", body: { enabled: true } }]));
    await waitFor(() => expect((screen.getByRole("checkbox", { name: "Find faces in Name family" }) as HTMLInputElement).checked).toBe(true));
  });

  it("offers EdgeFace disabled, with why, when this server does not have it, and says it is for personal use only", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn() } });
    const model = (await within(await cardOnceRead("Name family")).findByRole("combobox", { name: "Model" })) as HTMLSelectElement;
    const edgeface = within(model).getByRole("option", { name: "More accurate (EdgeFace)" }) as HTMLOptionElement;
    expect(edgeface.disabled).toBe(true);
    const why = model
      .getAttribute("aria-describedby")!
      .split(" ")
      .map((id) => document.getElementById(id)!.textContent);
    expect(why).toEqual(["More accurate (EdgeFace): For personal, non-commercial use only. Not available on this server: its model file is missing or failed its check."]);
    const standard = within(model).getByRole("option", { name: "Standard (SFace)" }) as HTMLOptionElement;
    expect(model.value).toBe("sface");
    expect(standard.disabled).toBe(false);
  });

  it("shows a model the library records and this server does not offer as itself, not as another", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ model: "arcface", models: both }) } });
    const model = (await within(await cardOnceRead("Name family")).findByRole("combobox", { name: "Model" })) as HTMLSelectElement;
    expect(model.value).toBe("arcface");
    expect((within(model).getByRole("option", { name: "arcface" }) as HTMLOptionElement).disabled).toBe(true);
  });

  it("says before changing the model that faces are found again and names are kept, and sends the model", async () => {
    const { sent } = openAt(PATH, {
      ...server,
      "GET /api/v1/libraries/family/faces": { body: facesOn({ models: both }) },
      "POST /api/admin/libraries/family/faces": (body) => ({ body: facesOn({ models: both, ...(body as object) }) }),
    });
    fireEvent.change(await within(await cardOnceRead("Name family")).findByRole("combobox", { name: "Model" }), { target: { value: "edgeface" } });
    const dialog = await screen.findByRole("dialog", { name: "Change the face model", hidden: true });
    expect(within(dialog).getByText("Faces are found again with More accurate (EdgeFace). Names and answers are kept.")).toBeTruthy();
    expect(sent).toEqual([]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Change model", hidden: true }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/libraries/family/faces", method: "POST", body: { model: "edgeface" } }]));
  });

  it("says why the server refused a change", async () => {
    openAt(PATH, {
      ...server,
      "GET /api/v1/libraries/family/faces": { body: facesOn({ enabled: false }) },
      "POST /api/admin/libraries/family/faces": refusal(400, "the faces helper did not pass its check"),
    });
    fireEvent.click(await screen.findByRole("checkbox", { name: "Find faces in Name family" }));
    expect(await screen.findByText("the faces helper did not pass its check")).toBeTruthy();
  });

  it("shows how far finding faces has got", async () => {
    openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn({ progress: { done: 1200, total: 5300, running: true } }) } });
    expect(await within(await cardOnceRead("Name family")).findByText("Finding faces: 1,200 of 5,300 photos")).toBeTruthy();
  });

  it("shows nothing of faces for a library whose faces route answers 404", async () => {
    const { reads } = openAt(PATH, { ...server, "GET /api/v1/libraries/family/faces": { body: facesOn() } });
    await within(await cardOnceRead("Name family")).findByRole("checkbox", { name: "Find faces in Name family" });
    await waitFor(() => expect(reads["/api/v1/libraries/trips/faces"]).toBeGreaterThan(0));
    expect(within(card("Name trips")).queryByText("Faces")).toBeNull();
    expect(within(card("Name trips")).queryByRole("checkbox", { name: /Find faces/ })).toBeNull();
  });
});
