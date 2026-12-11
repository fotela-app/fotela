// The viewer, on a library without accounts: what plays, what does not, what is left behind.
import { copyFileSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { viewer as words } from "../../src/i18n/en/viewer.ts";
import type { Item } from "../../src/api/shapes.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { repoRoot } from "../server.ts";
import {
  addressOf,
  browse,
  type Client,
  client,
  type Ctx,
  fotela,
  freshData,
  itemNamed,
  LOGIN_OFF,
  noThumbnail,
  pageOf,
  scenarios,
  serve,
  timelineOf,
  until,
} from "../walks.ts";

const HEIC = "tiled-rotated.heic";

type Found = { item: Item; undated: boolean };

/** What the page's requests for originals were answered with. */
type Fetched = { status: number; range: string | null; length: number };

function watchOriginals(page: RecordingPage, id: string): Fetched[] {
  const seen: Fetched[] = [];
  page.on("response", (response) => {
    const url = new URL(response.url());
    if (url.pathname !== `/o/${id}`) return;
    const headers = response.headers();
    seen.push({ status: response.status(), range: headers["content-range"] ?? null, length: Number(headers["content-length"] ?? 0) });
  });
  return seen;
}

const dialog = (page: RecordingPage) => page.getByRole("dialog", { name: words.photo });
/** The pictures on the stage: not the filmstrip's. */
const onStage = (page: RecordingPage) => dialog(page).locator("[data-stage] img");

/** Opens the address and waits until the window of the viewer is up and shows this item. */
async function openViewer(page: RecordingPage, origin: string, slug: string, found: Found): Promise<void> {
  await page.goto(`${origin}${addressOf(slug, found)}`);
  await dialog(page).waitFor({ state: "visible" });
}

type Playing = { paused: boolean; time: number; ready: number; source: string; duration: number; src: boolean };

const videoState = (page: RecordingPage): Promise<Playing | null> =>
  page.evaluate(() => {
    const video = document.querySelector("video");
    if (video === null) return null;
    return {
      paused: video.paused,
      time: video.currentTime,
      ready: video.readyState,
      source: video.currentSrc,
      duration: video.duration,
      src: video.hasAttribute("src"),
    };
  });

async function waitForVideo(page: RecordingPage, what: string, test: (state: Playing) => boolean): Promise<Playing> {
  return until(what, async () => {
    const state = await videoState(page);
    return state !== null && test(state) ? state : undefined;
  });
}

/** Play is pressed on the player's own control: its buttons are not reachable, so the focused player takes the space bar, as it does for a person. */
async function pressPlay(page: RecordingPage): Promise<void> {
  // The player, not the filmstrip's button of the same name.
  await dialog(page).locator('video[aria-label="vp9.webm"]').focus();
  await page.keyboard.press("Space");
}

export async function viewer(report: Report, ctx: Ctx): Promise<void> {
  const data = freshData(ctx);
  // A HEIC photo from the program's own test assets, imported as it is.
  const heicFolder = join(ctx.dir, "heic");
  mkdirSync(heicFolder, { recursive: true });
  copyFileSync(join(repoRoot, "crates", "fotela-media", "assets", HEIC), join(heicFolder, HEIC));
  fotela(ctx, data, ["import", heicFolder, "--library", "family"]);

  const server = await serve(ctx, data, LOGIN_OFF);
  const browser = await browse(ctx);
  const api: Client = client(server.url);
  const slug = "family";
  const find = (name: string) => itemNamed(api, slug, name);
  const heic = await find(HEIC);
  // The timeline behind the window asks for the tiles of these two, and the server answers 404 by design.
  const byDesign = [noThumbnail((await find("broken.jpg")).item.id), noThumbnail((await find("h263.3gp")).item.id)];
  try {
    await scenarios(report, [
      [
        "Before play is pressed",
        async () => {
          const found = await find("vp9.webm");
          const page = await pageOf(browser, server.url, "before play");
          const fetched = watchOriginals(page, found.item.id);
          await openViewer(page, server.url, slug, found);
          const state = await waitForVideo(page, "the video's metadata", (s) => s.ready >= 1);
          if (!state.paused) throw new Error("the video plays before play was pressed");
          if (state.time !== 0) throw new Error(`the video moved to ${state.time} s before play was pressed`);
          const poster = await page.evaluate(() => document.querySelector("video")?.getAttribute("poster") ?? null);
          const still = await page.evaluate(() => Array.from(document.images).map((image) => image.currentSrc));
          if (found.item.thumb) {
            if (poster === null || !poster.includes(`/t/${found.item.id}/1440`)) throw new Error(`the poster is ${poster}, not the 1440 thumbnail`);
          } else if (poster === null && still.length === 0) {
            throw new Error("no still frame and no placeholder is shown");
          }
          const size = (await fetch(`${server.url}/o/${found.item.id}`)).headers.get("content-length");
          const bytes = fetched.reduce((sum, one) => sum + one.length, 0);
          // The sample is about a kilobyte: the browser reads all of it at once, so the amount cannot tell "metadata only" from "everything".
          report.note(`vp9.webm: ${bytes} of ${size} bytes of /o/ fetched before play (too small a file to hold part of it back); the player asks for metadata only`);
          const preload = await page.evaluate(() => document.querySelector("video")?.getAttribute("preload") ?? null);
          if (preload !== "metadata") throw new Error(`the player's preload is ${preload}, not metadata`);
          if (fetched.some((one) => one.status !== 206)) throw new Error(`the player was answered ${fetched.map((one) => one.status).join(", ")}, not only 206`);
          page.expectClean(byDesign);
        },
      ],
      [
        "A video the browser can play",
        async () => {
          const found = await find("vp9.webm");
          const page = await pageOf(browser, server.url, "a video that plays");
          const fetched = watchOriginals(page, found.item.id);
          await openViewer(page, server.url, slug, found);
          await waitForVideo(page, "the video's metadata", (s) => s.ready >= 1);
          await pressPlay(page);
          const playing = await waitForVideo(page, "the video to play", (s) => !s.paused && s.time > 0);
          await waitForVideo(page, "the time to grow", (s) => s.time > playing.time);
          await page.evaluate(() => {
            const video = document.querySelector("video");
            if (video !== null) video.currentTime = video.duration / 2;
          });
          const half = playing.duration / 2;
          await waitForVideo(page, "the position to continue from the middle", (s) => s.time >= half - 0.05);
          if (fetched.length === 0) throw new Error("no request for the original was seen");
          const bad = fetched.filter((one) => one.status !== 206);
          if (bad.length > 0) throw new Error(`answers of /o/ that were not 206: ${bad.map((one) => one.status).join(", ")}`);
          page.expectClean(byDesign);
        },
      ],
      [
        "A codec the browser lacks",
        async () => {
          const found = await find("h263.3gp");
          const page = await pageOf(browser, server.url, "a codec the browser lacks");
          await openViewer(page, server.url, slug, found);
          await dialog(page).getByText(words.cannotPlay).waitFor();
          const link = dialog(page).getByRole("link", { name: words.downloadOriginal });
          const href = await link.getAttribute("href");
          if (href !== `/o/${found.item.id}`) throw new Error(`the download link goes to ${href}`);
          if ((await videoState(page)) !== null) throw new Error("a player is still on the page");
          const still = await onStage(page).count();
          const blank = await dialog(page).getByText(words.cannotShow).count();
          if (still + blank !== 1) throw new Error(`expected the still frame or the placeholder, found ${still} and ${blank}`);
          // The failed media request itself is the browser's, and may be reported.
          page.expectClean([...byDesign, { path: new RegExp(`^/o/${found.item.id}$`), status: "aborted" }]);
        },
      ],
      [
        "Stepping away while playing",
        async () => {
          const found = await find("vp9.webm");
          const page = await pageOf(browser, server.url, "stepping away");
          // The page's request for the video, as the browser's network layer sees it.
          const cdp = await page.context().newCDPSession(page);
          await cdp.send("Network.enable");
          const requests = new Map<string, string>();
          const received: { id: string }[] = [];
          const ended = new Set<string>();
          cdp.on("Network.requestWillBeSent", (event) => requests.set(event.requestId, new URL(event.request.url).pathname));
          cdp.on("Network.dataReceived", (event) => received.push({ id: event.requestId }));
          cdp.on("Network.loadingFinished", (event) => ended.add(event.requestId));
          cdp.on("Network.loadingFailed", (event) => ended.add(event.requestId));
          await openViewer(page, server.url, slug, found);
          await waitForVideo(page, "the video's metadata", (s) => s.ready >= 1);
          await pressPlay(page);
          await waitForVideo(page, "the video to play", (s) => !s.paused && s.time > 0);
          await page.evaluate(() => {
            (window as unknown as { __old: Element | null }).__old = document.querySelector("video");
          });
          // Another asset, by the button that leads to a picture when one does (the order of the clips is the order they were read in).
          const order = await timelineOf(api, slug, found.undated);
          const at = order.findIndex((one) => one.id === found.item.id);
          const choices = [
            { button: words.next, item: order[at + 1] },
            { button: words.previous, item: order[at - 1] },
          ].filter((one) => one.item !== undefined);
          const choice = choices.find((one) => !one.item?.mime.startsWith("video/")) ?? choices[0];
          if (choice === undefined) throw new Error("the video has no neighbour to step to");
          const toVideo = choice.item?.mime.startsWith("video/") === true;
          const step = dialog(page).getByRole("button", { name: choice.button });
          const bytesBefore = received.filter((one) => requests.get(one.id) === `/o/${found.item.id}`).length;
          await step.click();
          await page.waitForURL((url) => !url.pathname.endsWith(found.item.id));
          await until("the old player to leave the document", () =>
            page.evaluate(() => ((window as unknown as { __old: Element | null }).__old?.isConnected === false ? true : undefined)),
          );
          const left = await page.evaluate(() => {
            const old = (window as unknown as { __old: HTMLVideoElement | null }).__old;
            return {
              videos: document.querySelectorAll("video").length,
              oldPaused: old?.paused ?? null,
              oldSrc: old?.hasAttribute("src") ?? null,
            };
          });
          if (left.oldPaused !== true) throw new Error("the old player was not paused");
          if (left.oldSrc !== false) throw new Error("the old player still has a src");
          const mine = [...requests].filter(([, path]) => path === `/o/${found.item.id}`).map(([id]) => id);
          if (mine.length === 0) throw new Error("the page's request for the video was not seen by the network layer");
          await until("the request for the video to end", () => mine.every((id) => ended.has(id)) || undefined);
          const bytesAfter = received.filter((one) => mine.includes(one.id)).length;
          if (bytesAfter !== bytesBefore) throw new Error(`${bytesAfter - bytesBefore} more chunk(s) of the video arrived after the page stepped away`);
          if (left.videos !== (toVideo ? 1 : 0)) throw new Error(`${left.videos} <video> element(s) are in the document after stepping to ${toVideo ? "a video" : "a picture"}`);
          page.expectClean([...byDesign, { path: new RegExp(`^/o/${found.item.id}$`), status: "aborted" }]);
        },
      ],
      [
        // Without a decoder (CI has none) the placeholder is what there is to see, and the check says so in its name.
        heic.item.thumb ? "A HEIC photo" : "A HEIC photo where there is no decoder: the placeholder and the original (its picture is NOT TESTED)",
        async () => {
          const found = heic;
          const page = await pageOf(browser, server.url, "a HEIC photo");
          await openViewer(page, server.url, slug, found);
          if (found.item.thumb) {
            const image = dialog(page).getByRole("img", { name: HEIC });
            await image.waitFor();
            await until("the picture to load", async () => (await image.evaluate((element: HTMLImageElement) => element.complete && element.naturalWidth > 0)) || undefined);
            const src = new URL((await image.getAttribute("src")) ?? "", server.url);
            if (src.pathname !== `/t/${found.item.id}/1440`) throw new Error(`the picture shown is ${src.pathname}, not the 1440 thumbnail`);
          } else {
            await dialog(page).getByText(words.cannotShow).waitFor();
            if ((await onStage(page).count()) !== 0) throw new Error("a picture is shown where none can be made");
          }
          // With a decoder the one download is a menu, the original first; without, it is the original itself.
          const menu = dialog(page).getByRole("button", { name: words.download, exact: true });
          const copies = (await menu.count()) > 0;
          if (copies !== found.item.thumb) throw new Error(copies ? "a JPEG copy is offered with no decoder" : "no JPEG copy is offered for a HEIC that decodes");
          if (copies) await menu.click();
          const link = copies
            ? dialog(page).getByRole("menuitem", { name: words.originalOf.replace("{type}", "HEIC"), exact: true })
            : dialog(page).getByRole("link", { name: words.download, exact: true });
          if ((await link.getAttribute("href")) !== `/o/${found.item.id}`) throw new Error("the link does not lead to the stored file");
          const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
          if (download.suggestedFilename() !== HEIC) throw new Error(`the download is named ${download.suggestedFilename()}`);
          const path = await download.path();
          const sample = readFileSync(join(repoRoot, "crates", "fotela-media", "assets", HEIC));
          if (!readFileSync(path).equals(sample)) throw new Error("the downloaded bytes differ from the sample");
          if (copies) {
            await menu.click();
            const copy = dialog(page).getByRole("menuitem", { name: words.jpegCopy, exact: true });
            const [saved] = await Promise.all([page.waitForEvent("download"), copy.click()]);
            const named = saved.suggestedFilename();
            if (named !== HEIC.replace(/\.[^.]+$/, ".jpg")) throw new Error(`the copy is named ${named}`);
            const bytes = readFileSync(await saved.path());
            if (bytes[0] !== 0xff || bytes[1] !== 0xd8) throw new Error("the copy is not a JPEG");
            report.note(`JPEG copy of ${HEIC}: ${bytes.length} bytes, named ${named}`);
          }
          page.expectClean(byDesign);
        },
      ],
      [
        "An asset with no thumbnail",
        async () => {
          const found = await find("broken.jpg");
          const page = await pageOf(browser, server.url, "an asset with no thumbnail");
          await openViewer(page, server.url, slug, found);
          await dialog(page).getByText(words.cannotShow).waitFor();
          const link = dialog(page).getByRole("link", { name: words.download, exact: true });
          if ((await link.getAttribute("href")) !== `/o/${found.item.id}`) throw new Error("the link to the original is not there");
          if ((await onStage(page).count()) !== 0) throw new Error("a picture is shown for an asset with none");
          page.expectClean(byDesign);
        },
      ],
      [
        "A Live Photo",
        async () => {
          const found = await find("IMG_1.JPG");
          if (found.item.live_video !== true) throw new Error("IMG_1.JPG has no video half");
          const page = await pageOf(browser, server.url, "a live photo");
          await openViewer(page, server.url, slug, found);
          const canPlay = await page.evaluate(() => document.createElement("video").canPlayType('video/mp4; codecs="avc1.42E01E"') !== "");
          report.exercised(`H.264 plays in this browser: ${canPlay ? "yes" : "no"}; the live half is tested as it ${canPlay ? "plays" : "fails"}`);
          const button = dialog(page).getByRole("button", { name: words.playLive });
          await button.waitFor();
          const picture = dialog(page).getByRole("img", { name: "IMG_1.JPG" });
          await picture.waitFor();
          await button.click();
          if (canPlay) {
            const playing = await waitForVideo(page, "the live video to play", (s) => !s.paused && s.time > 0);
            if (!playing.source.includes(`/o/${found.item.id}?role=live_video`)) throw new Error(`the video plays ${playing.source}`);
            // The picture returns, with its control, when the video ends.
            await picture.waitFor({ timeout: 15000 });
            await button.waitFor();
            if ((await videoState(page)) !== null) throw new Error("the player is still there after the video ended");
          } else {
            await picture.waitFor();
            await button.waitFor({ state: "detached" });
          }
          page.expectClean([...byDesign, ...(canPlay ? [] : [{ path: new RegExp(`^/o/${found.item.id}$`), status: "aborted" as const }])]);
        },
      ],
      [
        "A video the browser cannot play",
        async () => {
          const found = await find("IMG_1.JPG");
          const page = await pageOf(browser, server.url, "the live half cannot be played");
          const canPlay = await page.evaluate(() => document.createElement("video").canPlayType('video/mp4; codecs="avc1.42E01E"') !== "");
          if (canPlay) {
            // The browser can play the sample's half, so a half it cannot play is made: bytes that are no video at all.
            await page.route(`**/o/${found.item.id}?role=live_video`, (route) =>
              route.fulfill({ status: 200, contentType: "video/quicktime", body: Buffer.from("this is not a video") }),
            );
          }
          report.exercised(`the live half that cannot be played is ${canPlay ? "made up (this browser plays H.264)" : "the sample's own (this browser lacks H.264)"}`);
          await openViewer(page, server.url, slug, found);
          const button = dialog(page).getByRole("button", { name: words.playLive });
          await button.click();
          await button.waitFor({ state: "detached" });
          await dialog(page).getByRole("img", { name: "IMG_1.JPG" }).waitFor();
          if ((await videoState(page)) !== null) throw new Error("a player is on the page");
          page.expectClean([...byDesign, ...(canPlay ? [] : [{ path: new RegExp(`^/o/${found.item.id}$`), status: "aborted" as const }])]);
        },
      ],
      [
        "A plain picture",
        async () => {
          const found = await find("wide.jpg");
          const page = await pageOf(browser, server.url, "a plain picture");
          await openViewer(page, server.url, slug, found);
          await dialog(page).getByRole("img", { name: "wide.jpg" }).waitFor();
          if ((await dialog(page).getByRole("button", { name: words.playLive }).count()) !== 0) throw new Error("a plain picture offers to play a live photo");
          page.expectClean(byDesign);
        },
      ],
    ]);
  } finally {
    await browser.close();
    await server.stop();
  }
}
