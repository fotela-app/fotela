// Faces in a real browser, on the four public-domain photographs the face helper is checked on: the administrator's
// switch, finding them to the end, a face named in the viewer, the other photo of that person answered from the
// keyboard with one answer lost and resent, undone and answered again, skipped and answered in the Skipped tab after a
// reload, the status while the questions are made again (still under reduced motion), what a reader sees, and the switch
// turned off.
// It needs the face helper and SFace beside the binary (`scripts/fetch-face-models.sh <its folder>`), and fails when
// they are not there rather than passing without them.
import { copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import * as shapes from "../../src/api/shapes.ts";
import { mismatch } from "../../src/api/shapes.ts";
import { admin as adminWords } from "../../src/i18n/en/admin.ts";
import { common as commonWords } from "../../src/i18n/en/common.ts";
import { faces as facesWords } from "../../src/i18n/en/faces.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { repoRoot } from "../server.ts";
import {
  addMember,
  addressOf,
  browse,
  byDesign,
  type Client,
  type Ctx,
  freshData,
  fotela,
  itemNamed,
  logIn,
  pageOf,
  PASSWORD,
  quiet,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  succeeded,
  ulid,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

/** Draws the boxes over the faces of the photo in the viewer, from its menu of more actions. */
async function showFaces(page: RecordingPage): Promise<void> {
  const viewer = page.getByRole("dialog", { name: viewerWords.photo });
  await viewer.getByRole("button", { name: viewerWords.more, exact: true }).click();
  await viewer.getByRole("menuitemcheckbox", { name: facesWords.showFaces, exact: true }).click();
}

export const SLUG = "family";
export const PHOTOS = ["williams-2004.jpg", "williams-2018.jpg", "whitson-2001.jpg", "apollo11.jpg"];
const NAME = "Sunita";

/** Throws, naming the field, when an answer is not exactly of the page's shape for it. */
function expectShape(what: string, shape: shapes.Shape, value: unknown): void {
  const found = mismatch(shape, value);
  if (found !== null) throw new Error(`${what}: ${found}`);
}

export async function facesOf(api: Client): Promise<shapes.FacesState> {
  const answer = await api.get(`/api/v1/libraries/${SLUG}/faces`);
  if (answer.status === 404) throw new Error("GET …/faces answered 404 to an administrator: this server has no faces");
  const state = succeeded(answer, "faces") as shapes.FacesState;
  expectShape("faces", shapes.facesState, state);
  return state;
}

export async function assetOf(api: Client, id: string): Promise<shapes.Asset> {
  const asset = succeeded(await api.get(`/api/v1/assets/${encodeURIComponent(id)}`), "asset") as shapes.Asset;
  expectShape("asset", shapes.asset, asset);
  return asset;
}

export async function peopleOf(api: Client): Promise<shapes.NamedPerson[]> {
  const listed = succeeded(await api.get(`/api/v1/libraries/${SLUG}/people`), "people");
  expectShape("people", shapes.namedPeople, listed);
  return (listed as shapes.Infer<typeof shapes.namedPeople>).people;
}

export async function faces(report: Report, ctx: Ctx): Promise<void> {
  const data = freshData(ctx);
  const folder = join(ctx.dir, "known-faces");
  mkdirSync(folder, { recursive: true });
  for (const name of PHOTOS) copyFileSync(join(repoRoot, "crates", "fotela-media", "assets", "faces", name), join(folder, name));
  fotela(ctx, data, ["import", folder, "--library", SLUG]);

  const server = await serve(ctx, data);
  const browser = await browse(ctx);
  try {
    const designed = await byDesign(ctx);
    const anna = await setUpAdministrator(server.url);
    const page = await pageOf(browser, server.url, "the administrator, faces");
    await withSessionOf(page, server.url, anna);
    const library = (succeeded(await anna.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] }).libraries.find(
      (one) => one.slug === SLUG,
    );
    if (library === undefined) throw new Error(`no library ${SLUG}`);
    const find = () => page.getByRole("switch", { name: say(facesWords.consoleFindNamed, { name: library.name }), exact: true });
    const peopleLink = () => page.getByRole("navigation").getByRole("link", { name: facesWords.people, exact: true });
    // Administration has a sidebar of its own: back to the photos by its first link, without loading the page again.
    const peopleBesideThePhotos = async () => {
      await page.getByRole("navigation", { name: adminWords.title }).getByRole("link", { name: shellWords.photos, exact: true }).click();
      await peopleLink().waitFor();
    };
    const williams = await itemNamed(anna, SLUG, "williams-2004.jpg");
    const later = await itemNamed(anna, SLUG, "williams-2018.jpg");
    const crew = await itemNamed(anna, SLUG, "apollo11.jpg");
    let sunita = "";

    await scenarios(report, [
      [
        "Faces are off at first, SFace is offered, and the navigation has no People",
        async () => {
          const state = await facesOf(anna);
          if (state.enabled) throw new Error("faces are on in a new library");
          const sface = state.models.find((one) => one.name === "sface");
          if (sface?.available !== true) {
            throw new Error(`SFace is not available (${JSON.stringify(state.models)}): build fotela-faces and run scripts/fetch-face-models.sh into the binary's folder`);
          }
          report.note(`models: ${state.models.map((one) => `${one.name} ${one.available ? "available" : "not available"}`).join(", ")}`);
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator("[data-asset]").first().waitFor();
          await quiet(page);
          if ((await peopleLink().count()) > 0) throw new Error("People is in the navigation while faces are off");
        },
      ],
      [
        "The administrator turns faces on on the library's page, finding them runs to the end, and People appears",
        async () => {
          // Each screen is left once it has loaded what it asked for: a picture still on its way would be given up, and the
          // last scenario that looks at the page's records would count it.
          await quiet(page);
          await page.goto(`${server.url}/admin/libraries/${SLUG}?library=${SLUG}`);
          await find().click();
          const began = Date.now();
          // Asked once a second, as the page asks every 3 s.
          let last: shapes.FacesState | undefined;
          const done = await until(
            "faces to be found in the four photographs",
            async () => {
              const state = (last = await facesOf(anna));
              return state.enabled && !state.progress.running && state.progress.total >= PHOTOS.length && state.progress.done === state.progress.total
                ? state
                : undefined;
            },
            120000,
            1000,
          ).catch((error: unknown) => {
            // How far it got tells a server that is slow from one that is stuck.
            throw new Error(`${error instanceof Error ? error.message : String(error)}: ${JSON.stringify(last?.progress)}`);
          });
          report.exercised(`faces found in ${done.progress.done} photos with ${done.model} in ${((Date.now() - began) / 1000).toFixed(1)} s`);
          await peopleBesideThePhotos();
        },
      ],
      [
        "Administration's Faces page names the model in use, and asks before another is downloaded or used",
        async () => {
          const state = succeeded(await anna.get("/api/admin/faces"), "the face models") as shapes.FaceModels;
          expectShape("the face models", shapes.faceModels, state);
          if (state.model !== "sface") throw new Error(`the server's model is ${state.model ?? "not one"}`);
          await quiet(page);
          await page.goto(`${server.url}/admin/faces?library=${SLUG}`);
          await page.getByRole("heading", { name: say(facesWords.modelInUse, { model: facesWords.modelSface }), exact: true }).waitFor();
          const edgeface = page.getByRole("main").getByRole("button", { name: new RegExp(facesWords.modelEdgeface.replace(/[()]/g, "\\$&")) });
          await edgeface.click();
          const dialog = page.getByRole("dialog");
          await dialog.getByText(facesWords.personalUseOnly, { exact: true }).waitFor();
          await dialog.getByRole("button", { name: commonWords.cancel, exact: true }).click();
          // Asked only: nothing was fetched and nothing changed.
          const after = succeeded(await anna.get("/api/admin/faces"), "the face models") as shapes.FaceModels;
          if (after.model !== "sface" || after.download !== undefined) throw new Error(`asking changed something: ${JSON.stringify(after)}`);
          report.note(`EdgeFace is ${state.models.some((one) => one.name === "edgeface" && one.available) ? "here" : "offered as a download, which is not made"}`);
        },
      ],
      [
        "The face routes' answers fit the page's shapes, and the crew photo has three faces",
        async () => {
          await peopleOf(anna);
          expectShape("queue", shapes.faceQueue, succeeded(await anna.get(`/api/v1/libraries/${SLUG}/faces/queue?limit=50`), "queue"));
          const three = (await assetOf(anna, crew.item.id)).faces ?? [];
          if (three.length !== 3) throw new Error(`the crew photo has ${three.length} face(s), not 3`);
        },
      ],
      [
        "Boxes are drawn over the faces where they are in the photo",
        async () => {
          await quiet(page);
          await page.goto(`${server.url}${addressOf(SLUG, crew)}`);
          const viewer = page.getByRole("dialog", { name: viewerWords.photo });
          await viewer.waitFor();
          await showFaces(page);
          await until("three boxes", async () => ((await page.locator("[data-face]").count()) === 3 ? true : undefined));
          const boxes = ((await assetOf(anna, crew.item.id)).faces ?? []).map((one) => one.box.map((n) => n / 10000));
          const missing = (placed: number[][]) => boxes.filter((box) => !placed.some((drawn) => drawn.every((n, i) => Math.abs(n - (box[i] ?? 0)) < 0.01)));
          // Measured once the picture is drawn and the boxes are placed over it: before it has loaded it has no size, and
          // the boxes none either.
          let placed: number[][] | undefined;
          try {
            await until("the boxes to be over the faces", async () => {
              placed = await page.evaluate(() => {
                const img = document.querySelector<HTMLImageElement>('dialog[open] img[src*="/1440?"]');
                if (img === null || !img.complete || img.naturalWidth === 0) return undefined;
                const picture = img.getBoundingClientRect();
                if (picture.width === 0 || picture.height === 0) return undefined;
                return Array.from(document.querySelectorAll<HTMLElement>("[data-face]")).map((one) => {
                  const at = one.getBoundingClientRect();
                  return [(at.left - picture.left) / picture.width, (at.top - picture.top) / picture.height, at.width / picture.width, at.height / picture.height];
                });
              });
              return placed !== undefined && missing(placed).length === 0;
            });
          } catch {
            const box = placed === undefined ? undefined : missing(placed)[0];
            throw new Error(box === undefined ? "the viewer shows no picture" : `no box is drawn at ${box.join(", ")} of the picture (drawn: ${JSON.stringify(placed)})`);
          }
        },
      ],
      [
        "A face named in the viewer makes the person, whose photo is on their page after a reload",
        async () => {
          await quiet(page);
          await page.goto(`${server.url}${addressOf(SLUG, williams)}`);
          // A face not named yet is asked about from its box; the People list in the information card has only the named.
          const row = page.getByRole("region", { name: facesWords.viewerPeople });
          // The card is open at first on a wide window; pressed only when it is not.
          const toggle = page.getByRole("dialog", { name: viewerWords.photo }).getByRole("button", { name: viewerWords.info, exact: true });
          await toggle.waitFor();
          if ((await toggle.getAttribute("aria-pressed")) !== "true") await toggle.click();
          await showFaces(page);
          await page.getByRole("button", { name: facesWords.nameFace }).first().click();
          const asking = page.getByRole("dialog", { name: facesWords.whoIsThis });
          await asking.getByLabel(facesWords.name, { exact: true }).fill(NAME);
          await asking.getByLabel(facesWords.name, { exact: true }).press("Enter");
          await row.getByRole("link", { name: NAME }).waitFor();
          const named = await until("the person to be listed", async () => (await peopleOf(anna)).find((one) => one.name === NAME));
          sunita = named.person_id;
          // The person is made first and the face given to them by the next request.
          let face: shapes.AssetFace | undefined;
          try {
            await until("the face to be hers", async () => ((face = ((await assetOf(anna, williams.item.id)).faces ?? [])[0]), face?.state === "assigned" && face.person_id === sunita));
          } catch (error) {
            throw new Error(`${error instanceof Error ? error.message : String(error)}: the face named is ${JSON.stringify(face)}`);
          }
          await quiet(page);
          await page.goto(`${server.url}/people/${SLUG}`);
          await page.getByRole("link", { name: new RegExp(NAME) }).click();
          await page.locator(`[data-asset="${williams.item.id}"]`).waitFor();
          await quiet(page);
          await page.reload();
          await page.locator(`[data-asset="${williams.item.id}"]`).waitFor();
        },
      ],
      [
        "The other photo of her is asked about, answered with Y (the answer lost once and resent), undone with Z and answered again",
        async () => {
          await until(
            "the 2018 photo to be suggested as her",
            async () => {
              const queue = succeeded(await anna.get(`/api/v1/libraries/${SLUG}/faces/queue?limit=50`), "queue") as shapes.FaceQueue;
              return queue.suggestions.some((one) => one.person_id === sunita && one.faces.some((face) => face.asset === later.item.id)) ? true : undefined;
            },
            60000,
          );
          const sent: { op_id: string; op: string }[] = [];
          const answered: { op_id: string; duplicate: boolean }[] = [];
          let lost = false;
          await page.route(`**/api/v1/libraries/${SLUG}/ops`, async (route) => {
            if (lost) return route.continue();
            lost = true;
            // The server records it; the page never hears so, and sends it again.
            await route.fetch();
            return route.abort("failed");
          });
          page.on("request", (request) => {
            if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/ops")) sent.push(request.postDataJSON() as { op_id: string; op: string });
          });
          page.on("response", async (response) => {
            if (response.request().method() === "POST" && new URL(response.url()).pathname.endsWith("/ops") && response.ok()) {
              answered.push((await response.json()) as { op_id: string; duplicate: boolean });
            }
          });
          const stateOfLater = async () => ((await assetOf(anna, later.item.id)).faces ?? [])[0];
          await quiet(page);
          await page.goto(`${server.url}/faces/${SLUG}`);
          const question = page.getByText(say(facesWords.isThis, { name: NAME }), { exact: true });
          await question.waitFor();
          await page.keyboard.press("y");
          await until("the face to be hers", async () => ((await stateOfLater())?.state === "assigned" ? true : undefined));
          await until("the answer to be resent", () => (answered.length >= 1 ? true : undefined), 10000);
          await page.keyboard.press("z");
          await question.waitFor();
          await until("the answer to be undone", async () => ((await stateOfLater())?.state === "assigned" ? undefined : true));
          await page.keyboard.press("y");
          await until("the face to be hers again", async () => ((await stateOfLater())?.state === "assigned" ? true : undefined));
          await until("every answer to be answered", () => (answered.length >= 3 ? true : undefined), 10000);
          const ops = sent.map((one) => `${one.op}:${one.op_id}`);
          const [first, again, undo, last] = sent;
          if (sent.length !== 4 || first?.op !== "face.assign" || again?.op_id !== first.op_id || undo?.op !== "face.clear" || last?.op !== "face.assign") {
            throw new Error(`the page sent ${ops.join(", ")}`);
          }
          if (new Set([first.op_id, undo.op_id, last.op_id]).size !== 3) throw new Error(`answers share an op_id: ${ops.join(", ")}`);
          if (answered[0]?.duplicate !== true) throw new Error(`the resent answer was not taken as one already recorded: ${JSON.stringify(answered)}`);
          await page.unroute(`**/api/v1/libraries/${SLUG}/ops`);
          // The lost answer, once as a failed request and once in the console, is the one thing that went wrong.
          const expected = [`failed request: /api/v1/libraries/${SLUG}/ops: net::ERR_FAILED`, "console error: Failed to load resource: net::ERR_FAILED"];
          // And it may be given up once: her cover, which is the 2018 face while it is hers, as Z shows the question
          // again with the people read before it, and then her cover changes back with the people read after it. Seen
          // on 2026-12-07 at commit fac04e3 as well as after it (1 run of 3, and 4 of 6).
          const coverGivenUp = `failed request: /t/${later.item.id}/face: net::ERR_ABORTED`;
          let givenUp = false;
          const left = page.recorder.unexpected(designed).filter((line) => {
            if (line === coverGivenUp && !givenUp) {
              givenUp = true;
              return false;
            }
            const at = expected.indexOf(line);
            if (at < 0) return true;
            expected[at] = "";
            return false;
          });
          if (left.length > 0) throw new Error(`${left.length} thing(s) went wrong:\n  ${left.join("\n  ")}`);
        },
      ],
      [
        "Skipped with S, the question is saved: after a reload it is asked in the Skipped tab, and answered there every tab reads 0",
        async () => {
          page.recorder.clear();
          const queueOf = async () => {
            const queue = succeeded(await anna.get(`/api/v1/libraries/${SLUG}/faces/queue?limit=50`), "queue") as shapes.FaceQueue;
            expectShape("queue", shapes.faceQueue, queue);
            return queue;
          };
          const hers = (list: shapes.FaceQueue["suggestions"]) => list.some((one) => one.person_id === sunita && one.faces.some((face) => face.asset === later.item.id));
          // Her 2018 face taken back through the route, to be asked about again.
          const shown = ((await assetOf(anna, later.item.id)).faces ?? [])[0];
          if (shown === undefined) throw new Error("the 2018 photo has no face");
          const clear = { op_id: ulid(), op: "face.clear", args: { person_id: sunita, faces: [{ asset: later.item.id, box: shown.box }] } };
          succeeded(await anna.post(`/api/v1/libraries/${SLUG}/ops`, clear), "face.clear");
          await until("the 2018 photo to be suggested as her again", async () => (hers((await queueOf()).suggestions) ? true : undefined), 60000);
          await quiet(page);
          await page.goto(`${server.url}/faces/${SLUG}`);
          const question = page.getByText(say(facesWords.isThis, { name: NAME }), { exact: true });
          await question.waitFor();
          await page.keyboard.press("s");
          await until("the skip to be saved", async () => (hers((await queueOf()).skipped.suggestions) ? true : undefined), 10000);
          await quiet(page);
          await page.reload();
          // The tab's name and its count, which a browser may say with a space between them.
          await page.getByRole("button", { name: new RegExp(`^${facesWords.tabSkipped}\\s*1$`) }).click();
          await question.waitFor();
          await page.keyboard.press("y");
          await until("the face to be hers again", async () => ((((await assetOf(anna, later.item.id)).faces ?? [])[0]?.state === "assigned") ? true : undefined));
          await page.getByText(facesWords.finished, { exact: true }).waitFor();
          const tabs = await page.locator("main button[aria-pressed]").allTextContents();
          if (tabs.length < 4 || tabs.some((one) => !one.endsWith("0"))) throw new Error(`the tabs read ${tabs.join(", ")}`);
          report.exercised(`skipped, reloaded, answered in the Skipped tab: ${tabs.join(", ")}`);
          // Her cover changes with the answer, and the one shown with the question may be given up (as above).
          const left = page.recorder.unexpected(designed).filter((line) => line !== `failed request: /t/${later.item.id}/face: net::ERR_ABORTED`);
          if (left.length > 0) throw new Error(`${left.length} thing(s) went wrong:\n  ${left.join("\n  ")}`);
        },
      ],
      [
        "While the questions are made again the review says so, with a mark that turns, and still when the system asks for less motion",
        async () => {
          const isQueue = (url: URL) => url.pathname === `/api/v1/libraries/${SLUG}/faces/queue`;
          // The server still taking an answer in.
          await page.route(isQueue, async (route) => {
            const response = await route.fetch();
            await route.fulfill({ response, json: { ...((await response.json()) as shapes.FaceQueue), current: false } });
          });
          const turning = () => page.locator("main output [data-busy]").evaluate((one) => getComputedStyle(one).animationName);
          await quiet(page);
          await page.goto(`${server.url}/faces/${SLUG}`);
          await page.getByText(facesWords.updating, { exact: true }).waitFor();
          if ((await turning()) !== "spin") throw new Error(`the mark does not turn: animation ${await turning()}`);
          await page.emulateMedia({ reducedMotion: "reduce" });
          if ((await turning()) !== "none") throw new Error(`the mark turns under reduced motion: animation ${await turning()}`);
          await page.emulateMedia({ reducedMotion: null });
          await page.unroute(isQueue);
          await page.getByText(facesWords.finished, { exact: true }).waitFor();
        },
      ],
      [
        "A reader sees People and the person's page, with no review and nothing to change",
        async () => {
          await addMember(anna, "ben", "Ben", [SLUG]);
          const reader = await pageOf(browser, server.url, "the reader, faces");
          await reader.goto(`${server.url}/`);
          await logIn(reader, "ben", PASSWORD);
          await waitForAccount(reader, "Ben");
          await reader.getByRole("navigation").getByRole("link", { name: facesWords.people, exact: true }).click();
          const person = reader.getByRole("link", { name: new RegExp(NAME) });
          await person.waitFor();
          await quiet(reader);
          if ((await reader.getByRole("link", { name: facesWords.review }).count()) > 0) throw new Error("a reader is offered the review of faces");
          await person.click();
          await reader.locator(`[data-asset="${williams.item.id}"]`).waitFor();
          await quiet(reader);
          for (const control of [facesWords.rename, facesWords.merge, facesWords.remove]) {
            if ((await reader.getByRole("button", { name: control, exact: true }).count()) > 0) throw new Error(`a reader is offered ${control}`);
          }
          reader.expectClean(designed);
          await reader.close();
        },
      ],
      [
        "Turned off, People leaves the navigation; turned on again, she is still named",
        async () => {
          await quiet(page);
          await page.goto(`${server.url}/admin/libraries/${SLUG}?library=${SLUG}`);
          // Clicked, not unchecked: the switch shows what the server holds, so it changes once the server has answered.
          await find().click();
          await until("faces to be off", async () => ((await facesOf(anna)).enabled ? undefined : true));
          await until("the switch to be off", async () => ((await find().isChecked()) ? undefined : true));
          await quiet(page);
          await page.goto(`${server.url}/photos/${SLUG}`);
          await page.locator("[data-asset]").first().waitFor();
          await quiet(page);
          if ((await peopleLink().count()) > 0) throw new Error("People is in the navigation after faces were turned off");
          await page.goto(`${server.url}/admin/libraries/${SLUG}?library=${SLUG}`);
          await find().click();
          await until("faces to be on", async () => ((await facesOf(anna)).enabled ? true : undefined));
          if (!(await peopleOf(anna)).some((one) => one.person_id === sunita && one.name === NAME)) throw new Error("the name was lost when faces were turned off");
          await peopleBesideThePhotos();
        },
      ],
    ]);
  } finally {
    await browser.close();
    await server.stop();
  }
}
