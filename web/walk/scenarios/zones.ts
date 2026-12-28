// Time zones on the page: a preview changes nothing, a month is converted, a library with nothing flagged offers nothing.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { libraries as librariesWords } from "../../src/i18n/en/libraries.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { zones as words } from "../../src/i18n/en/zones.ts";
import type { Asset } from "../../src/api/shapes.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  browse,
  byDesign,
  client,
  type Client,
  type Ctx,
  freshData,
  itemNamed,
  LOGIN_OFF,
  pageOf,
  quiet,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  succeeded,
} from "../walks.ts";

const SLUG = "family";
const ZONE = "America/New_York";
const FLAGGED_TAG = "time zone unknown";
const month = (year: number, index: number) => new Intl.DateTimeFormat("en-GB", { month: "long", year: "numeric", timeZone: "UTC" }).format(Date.UTC(year, index, 1));

/** Every file under `meta/` (the sidecars and the journals) with its size and a hash of its bytes. */
function truth(data: string): string[] {
  const lines: string[] = [];
  const visit = (dir: string, prefix: string) => {
    for (const name of readdirSync(dir).sort()) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) visit(path, `${prefix}${name}/`);
      else lines.push(`${prefix}${name} ${statSync(path).size} ${createHash("sha256").update(readFileSync(path)).digest("hex")}`);
    }
  };
  visit(join(data, "meta"), "");
  return lines;
}

async function assetNamed(api: Client, name: string): Promise<Asset> {
  const found = await itemNamed(api, SLUG, name);
  return succeeded(await api.get(`/api/v1/assets/${found.item.id}`), `asset ${name}`) as Asset;
}

/** With login off, and an administrator made, without whom nobody is offered administration: the page of the library, then its photos with no time zone. */
async function openZones(page: RecordingPage, origin: string, slug: string): Promise<void> {
  await setUpAdministrator(origin);
  await page.goto(`${origin}/admin/libraries/${slug}`);
  await page.getByRole("main").getByRole("link", { name: /no time zone/ }).click();
  await page.getByRole("heading", { name: words.title }).waitFor();
}

export async function zones(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "Before an account exists, More leads to the time zones and the licences",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const page = await pageOf(browser, server.url, "no account yet");
            await page.goto(`${server.url}/photos/${SLUG}`);
            await page.getByRole("link", { name: shellWords.more, exact: true }).click();
            const main = page.getByRole("main");
            await main.getByRole("link", { name: shellWords.notices }).waitFor();
            await main.getByRole("link", { name: words.title, exact: true }).click();
            await page.getByRole("heading", { name: words.title, exact: true }).waitFor();
            await page.getByRole("button", { name: words.preview }).waitFor();
            await quiet(page);
            page.expectClean(await byDesign(ctx));
            report.exercised("with photos, login on and no account, the time zones were reached from the photos by More");
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Preview first",
        async () => {
          const data = freshData(ctx);
          const server = await serve(ctx, data, LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const page = await pageOf(browser, server.url, "preview first");
            await openZones(page, server.url, SLUG);
            const before = truth(data);
            if (!(await page.getByRole("button", { name: words.apply }).isDisabled())) throw new Error("Apply can be pressed before anything was previewed");
            // The newest month is chosen at first; without dates every photo is.
            await page.getByRole("radio", { name: words.otherDates, exact: true }).check();
            await page.getByLabel(words.zone, { exact: true }).fill(ZONE);
            await page.getByRole("button", { name: words.preview }).click();
            await page.getByText(say(words.wouldConvert, { count: 2, zone: ZONE })).waitFor();
            if (await page.getByRole("button", { name: words.apply }).isDisabled()) throw new Error("Apply cannot be pressed after the preview");
            // Changing what was previewed takes Apply away again.
            await page.getByLabel(words.zone, { exact: true }).fill("Europe/Berlin");
            if (!(await page.getByRole("button", { name: words.apply }).isDisabled())) throw new Error("Apply stays after the zone was changed");
            const after = truth(data);
            if (JSON.stringify(before) !== JSON.stringify(after)) throw new Error("a file of the truth changed during the preview");
            const t1 = await assetNamed(client(server.url), "t1.jpg");
            if (!t1.tags.includes(FLAGGED_TAG)) throw new Error("the photo lost its flag during the preview");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A month converted in the page",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const api = client(server.url);
            const july = await assetNamed(api, "t1.jpg");
            const august = await assetNamed(api, "t2.jpg");
            const page = await pageOf(browser, server.url, "a month converted");
            await openZones(page, server.url, SLUG);
            await page.getByRole("radio", { name: month(2015, 6) }).check();
            await page.getByLabel(words.zone, { exact: true }).fill(ZONE);
            await page.getByRole("button", { name: words.preview }).click();
            await page.getByText(say(words.wouldConvert, { count: 1, zone: ZONE })).waitFor();
            await page.getByRole("button", { name: words.apply }).click();
            await page.getByText(say(words.converted, { count: 1, zone: ZONE })).waitFor();
            const julyNow = await assetNamed(api, "t1.jpg");
            const augustNow = await assetNamed(api, "t2.jpg");
            // 19:00 UTC on 4 July is 15:00 in New York, which was on UTC-4.
            if (julyNow.captured === july.captured) throw new Error(`July's time did not change: ${julyNow.captured}`);
            if (!(julyNow.captured ?? "").startsWith("2015-07-04T15:00:00")) throw new Error(`July is ${julyNow.captured}, not 15:00 on the 4th`);
            if (julyNow.captured_offset_min !== -240) throw new Error(`July's offset is ${julyNow.captured_offset_min}, not -240`);
            if (julyNow.tags.includes(FLAGGED_TAG)) throw new Error("July is still flagged");
            if (augustNow.captured !== august.captured || augustNow.captured_offset_min !== august.captured_offset_min) {
              throw new Error(`August changed: ${august.captured} to ${augustNow.captured}`);
            }
            if (!augustNow.tags.includes(FLAGGED_TAG)) throw new Error("August lost its flag");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A library with no flagged assets",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "nothing flagged");
            // The page of the library that has flagged photos offers the view; that of trips does not.
            const offer = page.getByRole("main").getByRole("link", { name: /no time zone/ });
            await page.goto(`${server.url}/admin/libraries/${SLUG}`);
            await offer.waitFor();
            await quiet(page);
            await page.goto(`${server.url}/admin/libraries/trips`);
            await page.getByRole("heading", { name: librariesWords.details, exact: true }).waitFor();
            await quiet(page);
            if ((await offer.count()) !== 0) throw new Error("Time zones is offered for a library with nothing flagged");
            // Opened by its address, there is no form.
            await quiet(page);
            await page.goto(`${server.url}/settings/time-zones?library=trips`);
            await page.getByText(words.allSet).waitFor();
            for (const control of [page.getByLabel(words.zone, { exact: true }), page.getByRole("button", { name: words.preview }), page.getByRole("button", { name: words.apply })]) {
              if ((await control.count()) !== 0) throw new Error("a form is shown for a library with nothing flagged");
            }
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A zone that does not exist",
        async () => {
          const server = await serve(ctx, freshData(ctx), LOGIN_OFF);
          try {
            const designed = await byDesign(ctx);
            const bad = "Not/AZone";
            const said = await client(server.url).post(`/api/libraries/${SLUG}/time-zone`, { zone: bad, from: null, to: null, apply: false });
            const sentence = (said.body as { error?: string } | null)?.error;
            if (said.status !== 400 || typeof sentence !== "string") throw new Error(`the server answered ${said.status} ${JSON.stringify(said.body)} to a zone that does not exist`);
            const page = await pageOf(browser, server.url, "a zone that does not exist");
            await openZones(page, server.url, SLUG);
            await page.getByLabel(words.zone, { exact: true }).fill(bad);
            await page.getByRole("button", { name: words.preview }).click();
            await page.getByText(sentence, { exact: true }).waitFor();
            if (!(await page.getByRole("button", { name: words.apply }).isDisabled())) throw new Error("Apply can be pressed after a refused preview");
            page.expectClean([...designed, { path: new RegExp(`^/api/libraries/${SLUG}/time-zone$`), status: 400 }]);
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
