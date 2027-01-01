import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { faceModels, mismatch } from "../../api/shapes";
import { member, openAt, refusal, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin/faces?library=family";
const MISSING = "Its model file is not on this server.";

type More = Record<string, unknown>;
const sface = (more: More = {}) => ({ name: "sface", available: true, licence: "Apache-2.0", ships: true, ...more });
const offer = { download: 67_692_913, size: 73_084_324 };
/** EdgeFace as a server has it that never downloaded it. */
const absent = (more: More = {}) => ({ name: "edgeface", available: false, licence: "CC BY-NC-SA 4.0", personal_use_only: true, reason: MISSING, ships: false, offer, ...more });
const downloaded = (more: More = {}) => ({ name: "edgeface", available: true, licence: "CC BY-NC-SA 4.0", personal_use_only: true, ships: false, downloaded: 73_084_324, removable: true, ...more });
const library = (slug: string, more: More = {}) => ({ slug, name: `Name ${slug}`, enabled: true, model: "sface", progress: { done: 12, total: 12, running: false }, ...more });
const state = (more: More = {}) => ({
  model: "sface",
  models: [sface(), absent()],
  libraries: [library("family"), library("trips", { enabled: false, progress: { done: 0, total: 0, running: false } })],
  workers: false,
  checking: false,
  ...more,
});

const routes = (answer: () => unknown): Record<string, Route> => ({ "GET /api/admin/faces": () => ({ body: answer() }) });
const main = () => within(screen.getByRole("main"));
const buttons = () => main().queryAllByRole("button").map((button) => button.textContent);
/** The rows of the libraries; the way back to Overview is a link too. */
const rows = () => main().getAllByRole("link").filter((link) => link.getAttribute("href")!.startsWith("/admin/libraries/"));
const heading = (name: string) => screen.findByRole("heading", { name });

describe("the face models page", () => {
  it("is held to the shape the server answers", () => {
    const all = state({ models: [sface(), downloaded({ offer })], download: { model: "edgeface", done: 1, total: 2, checking: false }, failed: { model: "edgeface", reason: "x" }, fetch_bytes: 1 });
    expect(mismatch(faceModels, all)).toBeNull();
    const { model: _, ...differ } = state({ workers: true });
    expect(mismatch(faceModels, differ)).toBeNull();
  });

  it("says which model is used and where, and that EdgeFace is for personal use only and not here", async () => {
    openAt(PATH, routes(() => state()));
    await heading("Standard (SFace) finds faces");
    expect(screen.getByText("On in 1 of 2 libraries. Every photo has been looked at.")).toBeTruthy();
    expect(screen.getByText("For personal, non-commercial use only.")).toBeTruthy();
    expect(screen.getByText("Not downloaded")).toBeTruthy();
    expect(screen.getByText("In use")).toBeTruthy();
    expect(buttons()).toEqual(["Download and use (67.7 MB)"]);
    const libraries = rows().map((link) => [link.textContent, link.getAttribute("href")]);
    expect(libraries).toEqual([
      ["Name familyOn", "/admin/libraries/family?library=family"],
      ["Name tripsOff", "/admin/libraries/trips?library=family"],
    ]);
  });

  it("asks before a download with its size, where it comes from, whose use it is for and what it costs, and sends nothing before", async () => {
    let now: unknown = state({ fetch_bytes: 52_000_000_000 });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/faces/model": () => {
        now = state({ download: { model: "edgeface", done: 0, total: 67_692_913, checking: false } });
        return { body: now };
      },
    });
    const press = async () => fireEvent.click(await screen.findByRole("button", { name: "Download and use More accurate (EdgeFace) (67.7 MB)" }));
    await press();
    let dialog = within(await screen.findByRole("dialog", { name: "Download More accurate (EdgeFace)?" }));
    expect(dialog.getByText("fotela downloads 67.7 MB from its releases on GitHub. It takes 73.1 MB on the disk, and is used once it has passed a check.")).toBeTruthy();
    expect(dialog.getByText("For personal, non-commercial use only.")).toBeTruthy();
    expect(dialog.getByText(/look for faces again in every photo of the libraries with faces on/)).toBeTruthy();
    expect(dialog.getByText(/the names you gave and your answers are kept/)).toBeTruthy();
    expect(dialog.getByText("For this, about 52 GB of photos is fetched from the storage of the originals.")).toBeTruthy();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(sent).toEqual([]);
    await press();
    dialog = within(await screen.findByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Download and use" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/faces/model", method: "POST", body: { model: "edgeface" } }]));
    expect(await screen.findByRole("progressbar", { name: /^Downloading/ })).toBeTruthy();
  });

  it("shows how far a download is, then that it is checked, and cancels it", async () => {
    let now: unknown = state({ download: { model: "edgeface", done: 20_000_000, total: 80_000_000, checking: false } });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/faces/download/cancel": () => {
        now = state();
        return { body: now };
      },
    });
    const bar = await screen.findByRole("progressbar", { name: "Downloading: 20 MB of 80 MB" });
    expect(bar.getAttribute("value")).toBe("20000000");
    expect(buttons()).toEqual(["Cancel"]);
    fireEvent.click(main().getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/faces/download/cancel", method: "POST", body: {} }]));
    await waitFor(() => expect(buttons()).toEqual(["Download and use (67.7 MB)"]));
    cleanup();
    openAt(PATH, routes(() => state({ download: { model: "edgeface", done: 80, total: 80, checking: true } })));
    expect(await screen.findByText("Downloaded. Checking it…")).toBeTruthy();
  });

  it("says why a download failed, and offers it again", async () => {
    const reason = "the download failed: the server answered 404";
    openAt(PATH, routes(() => state({ failed: { model: "edgeface", reason } })));
    expect(await screen.findByText(reason)).toBeTruthy();
    expect(buttons()).toEqual(["Download and use (67.7 MB)"]);
  });

  it("uses a model that is here without a download, and deletes it after asking", async () => {
    let now: unknown = state({ models: [sface(), downloaded()] });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/faces/models/remove": () => {
        now = state();
        return { body: now };
      },
      "POST /api/admin/faces/model": () => {
        now = state({ model: "edgeface", models: [sface(), downloaded({ removable: false })], libraries: [library("family", { model: "edgeface", progress: { done: 2, total: 12, running: true } })] });
        return { body: now };
      },
    });
    await heading("Standard (SFace) finds faces");
    expect(screen.getByText("73.1 MB on the disk", { exact: false })).toBeTruthy();
    expect(buttons()).toEqual(["Use", "Delete"]);
    fireEvent.click(screen.getByRole("button", { name: "Use More accurate (EdgeFace)" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Change to More accurate (EdgeFace)?" }));
    expect(dialog.queryByText(/GitHub/)).toBeNull();
    fireEvent.click(dialog.getByRole("button", { name: "Change model" }));
    await heading("More accurate (EdgeFace) finds faces");
    expect(screen.getByText("On in 1 of 1 libraries. 10 photos are still to be looked at.")).toBeTruthy();
    expect(screen.getByText("Finding faces: 2 of 12 photos")).toBeTruthy();
    expect(buttons()).toEqual(["Use"]);

    cleanup();
    now = state({ models: [sface(), downloaded()] });
    const again = openAt(PATH, { ...routes(() => now), "POST /api/admin/faces/models/remove": () => ({ body: (now = state()) }) });
    fireEvent.click(await screen.findByRole("button", { name: "Delete More accurate (EdgeFace)" }));
    const asked = within(await screen.findByRole("dialog", { name: "Delete More accurate (EdgeFace)?" }));
    expect(asked.getByText(/which frees at least 73\.1 MB\. Your photos, the names you gave and your answers are kept/)).toBeTruthy();
    expect(again.sent).toEqual([]);
    fireEvent.click(asked.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(again.sent).toEqual([{ url: "/api/admin/faces/models/remove", method: "POST", body: { model: "edgeface" } }]));
    await waitFor(() => expect(buttons()).toEqual(["Download and use (67.7 MB)"]));
    expect(sent.map((one) => one.url)).toEqual(["/api/admin/faces/model"]);
  });

  it("gives no count while the photos are not counted yet", async () => {
    openAt(PATH, routes(() => state({ libraries: [library("family", { progress: { done: 0, total: 0, running: true } })] })));
    expect(await screen.findByText("On in 1 of 1 libraries. Faces are being looked for.")).toBeTruthy();
    expect(screen.queryByText(/0 of 0/)).toBeNull();
  });

  it("calls nothing missing while the models are checked as the server starts", async () => {
    const libraries = [library("family", { model: "edgeface", progress: { done: 0, total: 0, running: false } })];
    openAt(PATH, routes(() => state({ model: "edgeface", checking: true, models: [sface(), downloaded({ removable: false })], libraries })));
    await heading("More accurate (EdgeFace) finds faces");
    expect(screen.getByText("On in 1 of 1 libraries.")).toBeTruthy();
    expect(screen.queryByText("Missing")).toBeNull();
  });

  it("says when the chosen model is missing, and offers it again or the standard one", async () => {
    openAt(PATH, routes(() => state({ model: "edgeface", libraries: [library("family", { model: "edgeface", progress: { done: 0, total: 0, running: false } })] })));
    await heading("More accurate (EdgeFace) cannot be used");
    expect(screen.getByText(/No new faces are found until it is downloaded again or you choose another model/)).toBeTruthy();
    expect(screen.getByText("Missing")).toBeTruthy();
    expect(buttons()).toEqual(["Download again", "Use"]);
  });

  it("says when libraries use different models, which is whose, and lets one be chosen for all", async () => {
    const { model: _, ...differ } = state({ models: [sface(), downloaded({ removable: false })], libraries: [library("family"), library("trips", { model: "edgeface" })] });
    openAt(PATH, routes(() => differ));
    await heading("Libraries use different face models");
    expect(rows().map((link) => link.textContent)).toEqual(["Name familyStandard (SFace)On", "Name tripsMore accurate (EdgeFace)On"]);
    expect(buttons()).toEqual(["Use", "Use"]);
  });

  it("neither downloads nor deletes where photo workers look at the photos", async () => {
    const worker = { name: "edgeface", available: false, licence: "CC BY-NC-SA 4.0", personal_use_only: true, reason: "No photo worker has this face model." };
    openAt(PATH, routes(() => state({ workers: true, models: [{ name: "sface", available: true, licence: "Apache-2.0" }, worker] })));
    expect(await screen.findByText("No photo worker has this face model.")).toBeTruthy();
    expect(screen.getByText("Photo workers look at the photos, with the models on their computers.")).toBeTruthy();
    expect(buttons()).toEqual([]);
  });

  it.each([
    ["offered", state()],
    ["here", state({ models: [sface(), downloaded()] })],
    ["downloading", state({ download: { model: "edgeface", done: 1, total: 2, checking: false } })],
    ["missing", state({ model: "edgeface" })],
  ])("has no button and says who set it where it is fixed: %s", async (_, now) => {
    openAt(PATH, { ...routes(() => now), "GET /api/admin/server": { body: serverState({ fixed: ["faces"] }) } });
    expect(await screen.findByText("Set by whoever runs this server.")).toBeTruthy();
    expect(buttons()).toEqual([]);
  });

  it("says why a change was refused", async () => {
    openAt(PATH, { ...routes(() => state({ models: [sface(), downloaded()] })), "POST /api/admin/faces/models/remove": refusal(400, "this model is in use; choose another one first") });
    fireEvent.click(await screen.findByRole("button", { name: "Delete More accurate (EdgeFace)" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("this model is in use; choose another one first")).toBeTruthy();
  });

  it("is not shown to a member", async () => {
    const { reads } = openAt(PATH, routes(() => state()), { account: member });
    await screen.findByText("There is nothing at this address.");
    expect(reads["/api/admin/faces"]).toBeUndefined();
  });
});
