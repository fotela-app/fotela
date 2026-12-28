// Uploading from the page, in a real browser on the real server: the picker and a drop, a mixed choice, an album, a Live
// Photo, going to another page meanwhile, a connection that is lost and comes back, a session that ends, and who may.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { collections as collectionWords } from "../../src/i18n/en/collections.ts";
import { common as commonWords } from "../../src/i18n/en/common.ts";
import { account as accountWords } from "../../src/i18n/en/account.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { upload as words } from "../../src/i18n/en/upload.ts";
import { LOGGED_OUT } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  addMember,
  browse,
  byDesign,
  client,
  type Ctx,
  fotela,
  freshData,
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
  timelineOf,
  ulid,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const SLUG = "family";

export async function upload(report: Report, ctx: Ctx): Promise<void> {
  const folder = join(ctx.dir, "upload-files");
  mkdirSync(folder, { recursive: true });
  const sample = readFileSync(join(ctx.dir, "samples", SLUG, "big", "wide.jpg"));
  /** A photo no library has: the sample with its own capture time (the same length) and `padding` bytes after its end. */
  const photo = (name: string, date: string, padding = 0): string => {
    const bytes = Buffer.from(sample);
    const old = Buffer.from("2025:03:01 12:00:00");
    let at = bytes.indexOf(old);
    if (at < 0) throw new Error("the sample has no capture time to change");
    while (at >= 0) {
      Buffer.from(date).copy(bytes, at);
      at = bytes.indexOf(old, at + 1);
    }
    const path = join(folder, name);
    writeFileSync(path, Buffer.concat([bytes, Buffer.alloc(padding, 7)]));
    return path;
  };
  const text = join(folder, "notes.txt");
  writeFileSync(text, "not a photo");

  const browser = await browse(ctx);
  try {
    const data = freshData(ctx);
    const outside = join(ctx.dir, "upload-external");
    mkdirSync(outside, { recursive: true });
    writeFileSync(join(outside, "one.jpg"), sample);
    fotela(ctx, data, ["library", "create", "outside", "--external", outside]);
    const server = await serve(ctx, data);
    try {
      const designed = await byDesign(ctx);
      const anna = await setUpAdministrator(server.url);
      const libraryName = ((succeeded(await anna.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] }).libraries.find((one) => one.slug === SLUG))!.name;
      const album = ulid();
      succeeded(await anna.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "album.create", args: { album_id: album, title: "Party" } }), "album.create");
      const inAlbum = async (): Promise<string[]> =>
        (succeeded(await anna.get(`/api/v1/libraries/${SLUG}/assets?album=${album}&limit=240`), "the album") as { items: { name?: string }[] }).items.map((one) => one.name ?? "").sort();

      /** A client with a session of its own: the first one's ends with the page's. */
      const annaAgain = async () => {
        const api = client(server.url);
        succeeded(await api.post("/api/v1/session", { login: "anna", password: PASSWORD }), "anna's login");
        return api;
      };
      const page = await pageOf(browser, server.url, "someone who may add");
      await withSessionOf(page, server.url, anna);
      const panel = () => page.getByRole("region", { name: words.region });
      /**
       * Holds every upload of the page back; what it gives lets later ones through, once the browser has given up those
       * held: one still on its way would be let through too, and arrive although the page had stopped it.
       */
      const holdBack = async () => {
        let held = 0;
        let ended = 0;
        const gone = () => (ended += 1);
        await page.route("**/uploads", () => {
          held += 1;
          return new Promise<void>(() => undefined);
        });
        page.on("requestfailed", gone);
        return async () => {
          await until("the stopped uploads to have ended", () => (ended >= held ? true : undefined));
          page.off("requestfailed", gone);
          await page.unroute("**/uploads");
        };
      };
      const title = async (said: string) => {
        try {
          await panel().getByRole("heading", { name: said, exact: true }).waitFor();
        } catch {
          const shown = (await panel().isVisible()) ? await panel().innerText() : "no panel";
          throw new Error(`the panel does not say "${said}" but: ${shown.replaceAll("\n", " | ")}`);
        }
      };
      const close = () => panel().getByRole("button", { name: words.close }).click();
      const pick = (paths: string[]) => page.getByTestId("upload-files").first().setInputFiles(paths);
      /** Files dragged over the page and, with `drop`, let go. */
      const drag = (paths: string[], drop: boolean, on = page) =>
        on.evaluate(
          ({ files, drop }) => {
            const dataTransfer = new DataTransfer();
            for (const one of files) dataTransfer.items.add(new File([Uint8Array.from(atob(one.data), (c) => c.charCodeAt(0))], one.name));
            for (const type of drop ? ["dragover", "drop"] : ["dragenter", "dragover"]) {
              document.body.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer }));
            }
          },
          { files: paths.map((path) => ({ name: path.split("/").at(-1)!, data: readFileSync(path).toString("base64") })), drop },
        );

      await scenarios(report, [
        [
          "A new photo, one the library has and a text file are each accounted for, and the text file is not sent",
          async () => {
            await page.goto(`${server.url}/photos/${SLUG}`);
            await waitForAccount(page, "Anna");
            await page.getByRole("button", { name: say(words.uploadTo, { name: libraryName }) }).waitFor();
            const sent: string[] = [];
            page.on("request", (request) => {
              if (request.method() === "POST" && request.url().endsWith("/uploads")) sent.push(decodeURIComponent(request.headers()["fotela-name"] ?? ""));
            });
            await pick([photo("new 1.jpg", "2025:04:01 12:00:00"), join(ctx.dir, "samples", SLUG, "big", "wide.jpg"), text]);
            await title(say(words.addedTo, { count: 1, name: libraryName }));
            await panel().getByText(say(words.alreadyMore, { count: 1 }), { exact: true }).waitFor();
            await panel().getByText("notes.txt", { exact: true }).waitFor();
            if (sent.sort().join() !== "new 1.jpg,wide.jpg") throw new Error(`sent: ${sent.join()}`);
            // The photo is found from the panel, though its day is elsewhere.
            await panel().getByRole("link", { name: "new 1.jpg" }).click();
            await page.waitForURL(new RegExp(`/photos/${SLUG}/`));
            await page.keyboard.press("Escape");
            await close();
            await quiet(page);
          },
        ],
        [
          "Files dropped on an album's page are in the library and in that album, which is named first",
          async () => {
            await page.goto(`${server.url}/albums/${SLUG}/${album}`);
            await page.getByText(collectionWords.emptyAlbumUpload).waitFor();
            const files = [photo("drop 1.jpg", "2025:04:02 12:00:00"), photo("drop 2.jpg", "2025:04:03 12:00:00")];
            await drag(files, false);
            await page.getByText(say(words.dropTo, { name: "Party" }), { exact: true }).waitFor();
            await drag(files, true);
            await title(say(words.addedTo, { count: 2, name: "Party" }));
            const there = await inAlbum();
            if (there.join() !== "drop 1.jpg,drop 2.jpg") throw new Error(`in the album: ${there.join()}`);
            // The album on screen shows them without being read again by hand.
            await until("two tiles in the album", async () => ((await page.locator("main [data-asset]").count()) === 2 ? true : undefined));
            await close();
            await quiet(page);
          },
        ],
        [
          "A picture and a short video of one name become one Live Photo",
          async () => {
            const made = join(folder, "IMG_1.MOV");
            const done = spawnSync("ffmpeg", ["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x240:d=2", "-pix_fmt", "yuv420p", made]);
            if (done.status !== 0) {
              report.note("NOT TESTED: a Live Photo from two files (no ffmpeg to make the video with)");
              return;
            }
            await pick([photo("IMG_1.JPG", "2025:04:04 12:00:00"), made]);
            await title(say(words.addedTo, { count: 1, name: "Party" }));
            const { item } = await itemNamed(anna, SLUG, "IMG_1.JPG");
            if (item.live_video !== true) throw new Error("the photo has no video");
            await close();
            await quiet(page);
          },
        ],
        [
          "Going to another page does not end it, a lost connection is tried again, and nothing comes in twice",
          async () => {
            await page.goto(`${server.url}/photos/${SLUG}`);
            let cut = 1;
            await page.route("**/uploads", async (route) => {
              if (cut-- > 0) return route.abort("connectionreset");
              await new Promise((go) => setTimeout(go, 300));
              return route.continue();
            });
            await pick([1, 2, 3, 4, 5].map((n) => photo(`many ${n}.jpg`, `2025:05:0${n} 12:00:00`)));
            await panel().getByText(words.keepOpen).waitFor();
            await page.getByRole("link", { name: shellWords.allAlbums, exact: true }).first().click();
            await page.waitForURL(`**/albums/${SLUG}`);
            await title(say(words.addedTo, { count: 5, name: libraryName }));
            await page.unroute("**/uploads");
            const names = (await timelineOf(anna, SLUG, false)).map((one) => one.name ?? "").filter((name) => name.startsWith("many "));
            if (names.length !== 5) throw new Error(`in the library: ${names.join()}`);
            await close();
            await quiet(page);
          },
        ],
        [
          "Stopped, nothing more is sent; with Try again each file is in the library once",
          async () => {
            await page.goto(`${server.url}/photos/${SLUG}`);
            const letThrough = await holdBack();
            await pick([photo("stopped 1.jpg", "2025:05:10 12:00:00"), photo("stopped 2.jpg", "2025:05:11 12:00:00")]);
            await panel().getByRole("button", { name: words.stop }).click();
            await title(words.nothingAdded);
            await panel().getByText("stopped 1.jpg, stopped 2.jpg", { exact: true }).waitFor();
            await letThrough();
            await panel().getByRole("button", { name: words.tryAgain }).click();
            await title(say(words.addedTo, { count: 2, name: libraryName }));
            const names = (await timelineOf(anna, SLUG, false)).map((one) => one.name ?? "").filter((name) => name.startsWith("stopped "));
            if (names.length !== 2) throw new Error(`in the library: ${names.join()}`);
            await close();
            await quiet(page);
          },
        ],
        [
          "When the session ends the files wait, and go on once the same person has logged in again",
          async () => {
            await page.goto(`${server.url}/photos/${SLUG}`);
            await quiet(page);
            // The session ends while the page does not know; the file is large, so that the answer comes before it is all sent.
            await page.evaluate(() => fetch("/api/v1/session", { method: "DELETE", headers: { "content-type": "application/json", "X-Fotela-Request": "1" }, body: "{}" }));
            await pick([photo("after.jpg", "2025:06:01 12:00:00", 40_000_000)]);
            await logIn(page, "anna", PASSWORD);
            await title(say(words.addedTo, { count: 1, name: libraryName }));
            await itemNamed(await annaAgain(), SLUG, "after.jpg");
            await close();
            await quiet(page);
          },
        ],
        [
          "Logging out while files are being sent asks first, and then sends nothing more",
          async () => {
            const letThrough = await holdBack();
            await pick([photo("never.jpg", "2025:06:02 12:00:00")]);
            await panel().getByText(words.keepOpen).waitFor();
            await page.getByRole("link", { name: say(shellWords.accountOf, { name: "Anna" }) }).click();
            const logOut = page.getByRole("button", { name: accountWords.logOut, exact: true });
            await logOut.click();
            const asked = page.getByRole("dialog", { name: words.logOutTitle });
            await asked.getByRole("button", { name: commonWords.cancel }).click();
            await panel().waitFor();
            await logOut.click();
            await asked.getByRole("button", { name: words.logOut }).click();
            await page.getByRole("button", { name: "Log in", exact: true }).waitFor();
            await letThrough();
            await logIn(page, "anna", PASSWORD);
            await waitForAccount(page, "Anna");
            if (await panel().isVisible()) throw new Error("the ended upload is still shown");
          },
        ],
        [
          "Someone who may only view, and an external library, have no Upload, and a drop adds nothing",
          async () => {
            const admin = await annaAgain();
            await addMember(admin, "ben", "Ben", [SLUG]);
            const ben = client(server.url);
            succeeded(await ben.post("/api/v1/session", { login: "ben", password: PASSWORD }), "ben's login");
            const before = (await timelineOf(admin, SLUG, false)).length;
            const reader = await pageOf(browser, server.url, "someone who may only view");
            await withSessionOf(reader, server.url, ben);
            await reader.goto(`${server.url}/photos/${SLUG}`);
            await waitForAccount(reader, "Ben");
            await quiet(reader);
            if ((await reader.getByTestId("upload-files").count()) !== 0) throw new Error("a reader is offered Upload");
            await drag([photo("reader.jpg", "2025:06:04 12:00:00")], true, reader);
            await quiet(reader);
            if (await reader.getByRole("region", { name: words.region }).isVisible()) throw new Error("a reader's drop began an upload");
            await page.goto(`${server.url}/photos/outside`);
            await quiet(page);
            if ((await page.getByTestId("upload-files").count()) !== 0) throw new Error("an external library offers Upload");
            await drag([photo("outside.jpg", "2025:06:03 12:00:00")], true);
            await quiet(page);
            if (await panel().isVisible()) throw new Error("a drop on an external library began an upload");
            if ((await timelineOf(admin, SLUG, false)).length !== before) throw new Error("the library changed");
            const wrong = reader.recorder.unexpected(designed);
            if (wrong.length > 0) throw new Error(wrong.join("\n"));
          },
        ],
        [
          "The page asked for nothing elsewhere, and nothing else went wrong in it",
          () => {
            const wrong = page.recorder.unexpected([
              ...designed,
              ...LOGGED_OUT,
              { path: /\/uploads$/, status: 401 },
              { path: /\/uploads$/, status: "aborted" },
            ]);
            // The connection cut on purpose: the request and Chromium's line about it. An answer that comes before all of a
            // file was sent (the ended session's) may end its connection too.
            const cut = wrong.filter((line) => line.includes("ERR_CONNECTION_RESET"));
            const rest = wrong.filter((line) => !cut.includes(line));
            if (rest.length > 0 || cut.length < 2) throw new Error([...rest, `${cut.length} lines about the cut connection`].join("\n"));
            return Promise.resolve();
          },
        ],
      ]);
    } finally {
      await server.stop();
    }
  } finally {
    await browser.close();
  }
}
