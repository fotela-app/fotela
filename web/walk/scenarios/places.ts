// Place names in a real browser, with the small border file of the tests (countries that do not exist): the settings page
// with the file there, a photo's place in words with its position one click away, and place names turned off, with the
// file gone and the numbers back. Nothing is downloaded: the walk never goes out to the network.
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { asset, mismatch, placesState, type PlacesState } from "../../src/api/shapes.ts";
import { places as words } from "../../src/i18n/en/places.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import type { Report } from "../report.ts";
import { repoRoot } from "../server.ts";
import {
  addressOf,
  browse,
  byDesign,
  type Client,
  type Ctx,
  freshData,
  itemNamed,
  pageOf,
  quiet,
  scenarios,
  serve,
  setUpAdministrator,
  succeeded,
  toAdministration,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const WHO = "Anna";
/** `scripts/places/small.py` puts this town where the made-up `turned.jpg` was taken. */
const PLACE = "Lindenfield, Lower Eastland, Eastland";

async function state(api: Client): Promise<PlacesState> {
  const answer = succeeded(await api.get("/api/admin/places"), "the state of place names");
  const wrong = mismatch(placesState, answer);
  if (wrong !== null) throw new Error(`the state of place names is not as the page expects it: ${wrong}`);
  return answer as PlacesState;
}

export async function placeNames(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    const designed = await byDesign(ctx);
    await scenarios(report, [
      [
        "Place names: off says what turning on downloads, and downloads nothing",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, place names off");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await waitForAccount(page, WHO);
            await toAdministration(page, words.title);
            await page.getByText(words.offTitle, { exact: true }).waitFor();
            await page.getByRole("button", { name: words.turnOn, exact: true }).waitFor();
            await quiet(page);
            const now = await state(anna);
            if (now.on || now.download !== undefined) throw new Error("place names are not off");
            report.exercised("place names are off at first, the page says so, and nothing is downloaded");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Place names: a photo says where it was taken, until an administrator turns them off",
        async () => {
          const data = freshData(ctx);
          const folder = join(data, "db", "places");
          mkdirSync(folder, { recursive: true });
          copyFileSync(join(repoRoot, "crates", "fotela-core", "tests", "fixtures", "places", "small.1.db"), join(folder, "small.1.db"));
          const server = await serve(ctx, data);
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            await until("every photo to have been looked up", async () => ((await state(anna)).waiting === 0 ? true : undefined));
            const { item } = await itemNamed(anna, "family", "turned.jpg");
            const wrong = mismatch(asset, succeeded(await anna.get(`/api/v1/assets/${item.id}`), "the photo's detail"));
            if (wrong !== null) throw new Error(`the detail of a photo with a place is not as the page expects it: ${wrong}`);
            const page = await pageOf(browser, server.url, "the administrator, place names on");
            await withSessionOf(page, server.url, anna);
            const photo = `${server.url}${addressOf("family", await itemNamed(anna, "family", "turned.jpg"))}`;
            const dialog = page.getByRole("dialog", { name: viewerWords.photo });
            const openDetails = async () => {
              await page.goto(photo);
              await dialog.waitFor({ state: "visible" });
              const shown = dialog.getByText(viewerWords.place, { exact: true });
              const info = dialog.getByRole("button", { name: viewerWords.info, exact: true });
              await until("the details or the button that opens them", async () => ((await shown.isVisible()) || (await info.isVisible()) ? true : undefined));
              if (!(await shown.isVisible())) await info.click();
              await shown.waitFor({ state: "visible" });
            };
            await openDetails();
            await dialog.getByText(PLACE, { exact: true }).waitFor();
            const numbers = dialog.getByText(/^52\.52\d*, 13\.40\d*$/);
            if (await numbers.isVisible()) throw new Error("the position is shown before it is asked for");
            await dialog.getByText(viewerWords.placeNumbers, { exact: true }).click();
            await numbers.waitFor({ state: "visible" });
            report.exercised("a photo's details said its town, region and country, and its position when asked");

            await quiet(page);
            await page.goto(`${server.url}/`);
            await waitForAccount(page, WHO);
            await toAdministration(page, words.title);
            await page.getByText(words.onTitle, { exact: true }).waitFor();
            await page.getByText(words.allDone, { exact: true }).waitFor();
            await page.getByRole("button", { name: words.turnOff, exact: true }).click();
            const ask = page.getByRole("dialog", { name: words.turnOffTitle, exact: true });
            await ask.getByRole("button", { name: words.turnOff, exact: true }).click();
            await page.getByText(words.offTitle, { exact: true }).waitFor();
            if (existsSync(join(folder, "small.1.db"))) throw new Error("the border file is still on the disk");
            await until("the names to have been removed", async () => ((await state(anna)).removing ? undefined : true));
            await quiet(page);
            await openDetails();
            await numbers.waitFor({ state: "visible" });
            if (await dialog.getByText(PLACE, { exact: true }).isVisible()) throw new Error("the name is still shown");
            report.exercised("turned off on the page, the file was gone and the photo showed its position in numbers");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
    ]);
  } finally {
    await browser.close();
  }
}
