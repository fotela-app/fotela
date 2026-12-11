// The trash, on a library without accounts and with: move and undo, restore from the grid and from the dialog, a clip, a reader.
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { trash as words } from "../../src/i18n/en/trash.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  addMember,
  addressOf,
  browse,
  byDesign,
  client,
  type Client,
  type Ctx,
  freshData,
  itemNamed,
  LOGIN_OFF,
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
const PICTURE = "tall.jpg";
const CLIP = "one-second.mp4";

/** Moves assets to the trash as another program would. */
async function trashed(api: Client, ids: string[]): Promise<void> {
  succeeded(await api.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "asset.trash", args: { assets: ids } }), "asset.trash");
}

const dialog = (page: RecordingPage) => page.getByRole("dialog", { name: viewerWords.photo });
const trashLink = (page: RecordingPage) => page.getByRole("link", { name: shellWords.trash, exact: true });

/** The number the sidebar shows beside Trash. */
async function sidebarCount(page: RecordingPage): Promise<number> {
  const text = (await trashLink(page).first().textContent()) ?? "";
  return Number(text.replace(/\D/g, ""));
}

const ids = (items: { id: string }[]) => items.map((one) => one.id);

export async function trash(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  const designed = await byDesign(ctx);
  /** A server on a fresh copy of the data, for one scenario. */
  const withServer = async (run: (origin: string) => Promise<void>): Promise<void> => {
    const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
    try {
      await run(server.url);
    } finally {
      await server.stop();
    }
  };
  try {
    await scenarios(report, [
      [
        "The open picture is moved to the trash and the move is undone",
        () =>
          withServer(async (origin) => {
            const api = client(origin);
            const found = await itemNamed(api, SLUG, PICTURE);
            const before = ids(await timelineOf(api, SLUG, found.undated));
            const page = await pageOf(browser, origin, "move and undo");
            await page.goto(`${origin}${addressOf(SLUG, found)}`);
            await dialog(page).waitFor({ state: "visible" });
            await dialog(page).getByRole("button", { name: viewerWords.moveToTrash }).click();
            await dialog(page).getByText(viewerWords.movedToTrash).waitFor();
            await page.waitForURL((url) => !url.pathname.endsWith(found.item.id));
            const gone = ids(await timelineOf(api, SLUG, found.undated));
            if (gone.includes(found.item.id) || gone.length !== before.length - 1) throw new Error("the picture is still on the timeline after it was moved");
            await until("the sidebar to count one in the trash", async () => ((await sidebarCount(page)) === 1 ? true : undefined));
            report.exercised("the sidebar counts one in the trash after the move and none after the undo");
            await dialog(page).getByRole("button", { name: viewerWords.undo }).click();
            await page.waitForURL((url) => url.pathname.endsWith(found.item.id));
            await until("the picture to be back on the timeline", async () => (ids(await timelineOf(api, SLUG, found.undated)).join() === before.join() ? true : undefined));
            await until("the sidebar to count none", async () => ((await sidebarCount(page)) === 0 ? true : undefined));
            page.expectClean(designed);
          }),
      ],
      [
        "A picture restored from the grid of the trash is on the timeline where it was",
        () =>
          withServer(async (origin) => {
            const api = client(origin);
            const found = await itemNamed(api, SLUG, PICTURE);
            const before = ids(await timelineOf(api, SLUG, found.undated));
            const page = await pageOf(browser, origin, "restore from the grid");
            await page.goto(`${origin}${addressOf(SLUG, found)}`);
            await dialog(page).waitFor({ state: "visible" });
            await dialog(page).getByRole("button", { name: viewerWords.moveToTrash }).click();
            await dialog(page).getByText(viewerWords.movedToTrash).waitFor();
            // The window covers the sidebar: the trash is opened by its address, once the page has what it asked for.
            await quiet(page);
            await page.goto(`${origin}/trash/${SLUG}`);
            await page.locator(`[data-asset="${found.item.id}"]`).waitFor();
            await page.getByRole("button", { name: say(words.restoreNamed, { name: PICTURE }) }).click();
            await page.getByText(words.restored).waitFor();
            await page.locator(`[data-asset="${found.item.id}"]`).waitFor({ state: "detached" });
            await page.getByText(words.empty).waitFor();
            if (ids(await timelineOf(api, SLUG, found.undated)).join() !== before.join()) throw new Error("the timeline is not what it was before the move");
            await quiet(page);
            await page.goto(`${origin}/photos/${SLUG}`);
            if (!found.undated) await page.locator(`[data-asset="${found.item.id}"]`).first().waitFor();
            await until("the sidebar to count none", async () => ((await sidebarCount(page)) === 0 ? true : undefined));
            page.expectClean(designed);
          }),
      ],
      [
        "A picture restored from the dialog of the trash is on the timeline again",
        () =>
          withServer(async (origin) => {
            const api = client(origin);
            const found = await itemNamed(api, SLUG, PICTURE);
            const before = ids(await timelineOf(api, SLUG, found.undated));
            await trashed(api, [found.item.id]);
            const page = await pageOf(browser, origin, "restore from the dialog");
            await page.goto(`${origin}/trash/${SLUG}`);
            await page.locator(`[data-asset="${found.item.id}"]`).click();
            const window = page.getByRole("dialog", { name: words.title });
            await window.waitFor();
            await window.getByText(words.movedOn).waitFor();
            await window.getByText(words.keptUntil).waitFor();
            await window.getByRole("button", { name: words.restore }).click();
            await window.waitFor({ state: "detached" });
            await page.getByText(words.empty).waitFor();
            if (page.url() !== `${origin}/trash/${SLUG}`) throw new Error(`the dialog closed to ${page.url()}`);
            if (ids(await timelineOf(api, SLUG, found.undated)).join() !== before.join()) throw new Error("the timeline is not what it was before the move");
            page.expectClean(designed);
          }),
      ],
      [
        "A clip in the trash shows a still",
        () =>
          withServer(async (origin) => {
            const api = client(origin);
            const found = await itemNamed(api, SLUG, CLIP);
            await trashed(api, [found.item.id]);
            const page = await pageOf(browser, origin, "a clip in the trash");
            await page.goto(`${origin}/trash/${SLUG}`);
            const tile = page.locator(`[data-asset="${found.item.id}"]`);
            await tile.waitFor();
            const trashItem = (succeeded(await api.get(`/api/v1/libraries/${SLUG}/trash?limit=240`), "trash") as { items: { id: string; thumb: boolean }[] }).items.find((one) => one.id === found.item.id);
            if (trashItem === undefined) throw new Error("the clip is not in the trash's answer");
            if (trashItem.thumb) {
              const image = tile.locator("img");
              await until("the still to load", async () => ((await image.evaluate((element: HTMLImageElement) => element.complete && element.naturalWidth > 0)) ? true : undefined));
              await tile.click();
              const window = page.getByRole("dialog", { name: words.title });
              const big = window.locator("img");
              await until("the big still to load", async () => ((await big.evaluate((element: HTMLImageElement) => element.complete && element.naturalWidth > 0)) ? true : undefined));
              if ((await window.locator("video").count()) !== 0) throw new Error("a player is in the trash's dialog");
              report.exercised(`the clip in the trash shows its still, in the grid and in the dialog`);
            } else {
              report.exercised(`NOT TESTED: no video decoder here, so the clip in the trash has no still; only its placeholder was seen`);
              await tile.click();
              await page.getByRole("dialog", { name: words.title }).waitFor();
            }
            page.expectClean(designed);
          }),
      ],
      [
        "A reader sees the trash and has neither button",
        () =>
          withServer(async (origin) => {
            const anna = await setUpAdministrator(origin);
            await addMember(anna, "ben", "Ben", [SLUG]);
            const found = await itemNamed(anna, SLUG, PICTURE);
            const other = await itemNamed(anna, SLUG, "wide.jpg");
            await trashed(anna, [found.item.id]);
            const ben = client(origin);
            succeeded(await ben.post("/api/v1/session", { login: "ben", password: PASSWORD }), "Ben logs in");
            const page = await pageOf(browser, origin, "a reader");
            await withSessionOf(page, origin, ben);
            await page.goto(`${origin}/trash/${SLUG}`);
            await waitForAccount(page, "Ben");
            await page.locator(`[data-asset="${found.item.id}"]`).waitFor();
            if ((await page.getByRole("button", { name: new RegExp(`^${words.restore}`) }).count()) !== 0) throw new Error("a reader is offered Restore in the grid");
            await until("the sidebar to count one", async () => ((await sidebarCount(page)) === 1 ? true : undefined));
            await page.locator(`[data-asset="${found.item.id}"]`).click();
            const window = page.getByRole("dialog", { name: words.title });
            await window.waitFor();
            await window.getByText(words.keptUntil).waitFor();
            if ((await window.getByRole("button", { name: words.restore }).count()) !== 0) throw new Error("a reader is offered Restore in the dialog");
            await window.getByRole("button", { name: "Close" }).click();
            await quiet(page);
            await page.goto(`${origin}${addressOf(SLUG, other)}`);
            await dialog(page).waitFor({ state: "visible" });
            await quiet(page);
            if ((await dialog(page).getByRole("button", { name: viewerWords.moveToTrash }).count()) !== 0) throw new Error("a reader is offered Move to trash");
            const refused = await ben.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "asset.trash", args: { assets: [other.item.id] } });
            if (refused.status !== 403) throw new Error(`a trash by a reader was answered ${refused.status}, not 403`);
            page.expectClean(designed);
          }),
      ],
    ]);
  } finally {
    await browser.close();
  }
}
