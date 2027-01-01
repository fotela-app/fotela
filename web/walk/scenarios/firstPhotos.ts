// A server set up as the Docker image sets it up, before anybody opens its page: from the link in its log to the first
// photos, from a phone, a folder and an upload.
import { appendFileSync, mkdtempSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { devices as deviceWords } from "../../src/i18n/en/devices.ts";
import { join as joinWords } from "../../src/i18n/en/join.ts";
import { phoneWay as phoneWords } from "../../src/i18n/en/phoneWay.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { similar as similarWords } from "../../src/i18n/en/similar.ts";
import { timeline as timelineWords } from "../../src/i18n/en/timeline.ts";
import { watched as watchedWords } from "../../src/i18n/en/watched.ts";
import { welcome as words } from "../../src/i18n/en/welcome.ts";
import { LOGGED_OUT, type RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import type { Running } from "../server.ts";
import { browse, byDesign, client, type Ctx, fotela, logIn, PASSWORD, pageOf, quiet, say, scenarios, serve, setUpAdministrator, until, withSessionOf } from "../walks.ts";

const SLUG = "photos";
/** What the server is told it is reached by: an address of a home network. */
const HOME = "http://192.168.1.20:8470";
const APPS = "https://fotela.app/apps";

function emptyData(ctx: Ctx): string {
  const data = mkdtempSync(join(ctx.dir, "new-"));
  fotela(ctx, data, ["init", data]);
  fotela(ctx, data, ["library", "create", SLUG]);
  return data;
}

const way = (page: RecordingPage, title: string) => page.getByRole("button", { name: new RegExp(`^${title}`) });
const theList = (page: RecordingPage) => page.getByRole("heading", { level: 1, name: words.photosTitle }).waitFor();
const at = (page: RecordingPage, path: string) => until(`the address ${path}`, () => new URL(page.url()).pathname === path);

/** The question about duplicates, asked before the ways to bring photos in. */
async function lookForDuplicates(page: RecordingPage): Promise<void> {
  await page.getByRole("heading", { level: 1, name: similarWords.askTitle }).waitFor();
  await page.getByRole("radio", { name: similarWords.yes }).check();
  await page.getByRole("button", { name: similarWords.proceed }).click();
}

/** What the page is told when it asks for a code. */
async function codeAfter(page: RecordingPage, press: () => Promise<void>): Promise<string> {
  const [answer] = await Promise.all([page.waitForResponse((response) => response.url().endsWith("/api/v1/devices/code") && response.request().method() === "POST"), press()]);
  const { code, origin } = (await answer.json()) as { code: string; origin: string };
  if (origin !== HOME) throw new Error(`the code is for ${origin}`);
  return code;
}

async function phoneLogsIn(server: Running, code: string, name: string): Promise<void> {
  const response = await fetch(`${server.url}/api/v1/devices`, {
    method: "POST",
    headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ code, name }),
  });
  if (response.status !== 201) throw new Error(`the phone was answered ${response.status}`);
}

/** Nothing sticks out of a narrow window. */
async function fits(page: RecordingPage, what: string): Promise<void> {
  const over = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  if (over > 0) throw new Error(`${what} is ${over} px wider than the window`);
}

export async function firstPhotos(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "From the link in the log to the first photos: a phone, a folder, an upload",
        async () => {
          if (process.platform === "win32") return report.note("NOT TESTED: the operator's socket is for Linux and macOS");
          const data = emptyData(ctx);
          appendFileSync(join(data, "config.toml"), `\n[operator]\nsocket = ${JSON.stringify(join(ctx.dir, "first.sock"))}\n`);
          fotela(ctx, data, ["account", "create", "admin", "--admin", "--no-password"]);
          const server = await serve(ctx, data, ["--origin", HOME]);
          try {
            const link = JSON.parse(fotela(ctx, data, ["operator", "first-link", "--json"])) as { path: string };
            const page = await pageOf(browser, server.url, "the first link");
            const asked: string[] = [];
            page.on("request", (request) => asked.push(request.url()));
            await page.goto(`${server.url}${link.path}`);
            await page.getByLabel(joinWords.newPassword, { exact: true }).fill(PASSWORD);
            await page.getByLabel(joinWords.newPasswordAgain, { exact: true }).fill(PASSWORD);
            await page.getByRole("button", { name: joinWords.setPassword }).click();
            await page.getByRole("link", { name: joinWords.logIn }).click();
            await logIn(page, "admin", PASSWORD);
            await lookForDuplicates(page);
            await theList(page);
            await at(page, "/welcome");
            const similar = await page.evaluate(async () => (await (await fetch("/api/admin/similar")).json()) as { on: boolean; speed: string });
            if (!similar.on || similar.speed !== "low") throw new Error(`looking for duplicates is ${JSON.stringify(similar)}`);
            await page.getByText(words.photosLead, { exact: true }).waitFor();

            // The phone: the app first, and only then a code.
            await way(page, words.fromPhone).click();
            await page.getByRole("img", { name: phoneWords.qrLabel }).waitFor();
            if (asked.some((url) => url.endsWith("/api/v1/devices/code"))) throw new Error("a code was asked for before the person has the app");
            const code = await codeAfter(page, () => page.getByRole("button", { name: phoneWords.haveApp }).click());
            await page.getByRole("img", { name: deviceWords.qrLabel }).waitFor();
            await page.getByText(phoneWords.sameNetwork, { exact: true }).waitFor();
            await phoneLogsIn(server, code, "Anna's phone");
            await page.getByRole("heading", { level: 1, name: say(deviceWords.isIn, { name: "Anna's phone" }) }).waitFor();
            await page.getByRole("button", { name: phoneWords.proceed }).click();
            await theList(page);
            await way(page, words.fromPhone).getByText("Anna's phone").waitFor();
            await page.getByText(words.moreLead, { exact: true }).waitFor();

            // A folder, with no password asked; the browser's Back leads to the list too.
            await way(page, words.fromFolder).click();
            await page.getByLabel(watchedWords.dir, { exact: true }).waitFor();
            await page.goBack();
            await theList(page);
            await way(page, words.fromFolder).click();
            const folder = realpathSync(mkdtempSync(join(ctx.dir, "watched-")));
            await page.getByLabel(watchedWords.dir, { exact: true }).fill(folder);
            if ((await page.locator('input[type="password"]').count()) !== 0) throw new Error("a password is asked for");
            await page.getByRole("button", { name: words.watchThis }).click();
            await theList(page);
            await way(page, words.fromFolder).getByText(folder).waitFor();

            // An upload ends in the photos, which show it.
            await page.getByTestId("upload-files").setInputFiles(join(ctx.dir, "samples", "family", "big", "wide.jpg"));
            await at(page, `/photos/${SLUG}`);
            await page.locator("[data-asset]").first().waitFor();
            // Not led there again.
            await page.goto(`${server.url}/`);
            await at(page, `/photos/${SLUG}`);
            await quiet(page);
            if (asked.some((url) => new URL(url).hostname === new URL(APPS).hostname)) throw new Error("the page asked fotela.app for something");
            if (asked.some((url) => url.includes(code))) throw new Error("the code is in the address of a request");
            page.expectClean([...(await byDesign(ctx)), ...LOGGED_OUT]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Not now is remembered, and the empty library leads back",
        async () => {
          const server = await serve(ctx, emptyData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "not now");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await lookForDuplicates(page);
            await theList(page);
            await page.getByRole("button", { name: words.notNow }).click();
            await page.getByRole("heading", { level: 2, name: timelineWords.noPhotosTitle }).waitFor();
            await page.goto(`${server.url}/`);
            await at(page, `/photos/${SLUG}`);
            await page.getByRole("link", { name: timelineWords.bringIn }).click();
            await theList(page);
            await page.goBack();
            await page.getByRole("link", { name: timelineWords.bringIn }).waitFor();
            await page.getByRole("navigation", { name: shellWords.views }).first().waitFor();
            await quiet(page);
            page.expectClean(await byDesign(ctx));
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "On a phone: links and no code to scan, and nothing wider than the screen",
        async () => {
          const data = emptyData(ctx);
          const first = await serve(ctx, data);
          await setUpAdministrator(first.url).finally(() => first.stop());
          const server = await serve(ctx, data, ["--origin", HOME]);
          try {
            const anna = client(server.url);
            await anna.post("/api/v1/session", { login: "anna", password: PASSWORD });
            const page = await pageOf(browser, server.url, "on a phone", { viewport: { width: 375, height: 700 }, hasTouch: true, isMobile: true });
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await page.getByRole("heading", { level: 1, name: similarWords.askTitle }).waitFor();
            await fits(page, "the question about duplicates");
            await lookForDuplicates(page);
            await theList(page);
            await way(page, words.uploadPhone).waitFor();
            await fits(page, "the list");
            await way(page, words.fromPhone).click();
            const app = page.getByRole("link", { name: phoneWords.getApp });
            if ((await app.getAttribute("href")) !== APPS) throw new Error("the link to the app is another one");
            await fits(page, "getting the app");
            const code = await codeAfter(page, () => page.getByRole("button", { name: phoneWords.haveAppHere }).click());
            const href = await page.getByRole("link", { name: phoneWords.logInHere }).getAttribute("href");
            if (href !== `fotela://phone#o=${encodeURIComponent(HOME)}&c=${code}`) throw new Error("the link does not log the app in");
            if ((await page.getByRole("img").count()) !== 0) throw new Error("there is something to scan on a phone");
            await fits(page, "logging in");
            await page.getByRole("button", { name: phoneWords.back }).click();
            await page.getByRole("button", { name: phoneWords.back }).click();
            await way(page, words.fromFolder).click();
            await page.getByLabel(watchedWords.dir, { exact: true }).waitFor();
            await fits(page, "the folder");
            await page.getByRole("button", { name: words.back }).click();
            await way(page, "Google Photos").click();
            await page.getByRole("heading", { level: 1, name: say(words.sourceTitle, { service: "Google Photos" }) }).waitFor();
            await fits(page, "the export");
            await quiet(page);
            page.expectClean();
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
