// Who is there: no account, no session, a session that ends, another person on the same page.
import { account as accountWords } from "../../src/i18n/en/account.ts";
import { accounts as accountsWords } from "../../src/i18n/en/accounts.ts";
import { login as words } from "../../src/i18n/en/login.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  addMember,
  addressOf,
  browse,
  byDesign,
  client,
  type Ctx,
  focusPage,
  freshData,
  itemNamed,
  logIn,
  PASSWORD,
  pageOf,
  quiet,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  succeeded,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const SLUG = "family";

const tiles = (page: RecordingPage) => page.locator("[data-asset]");

/** What of a library or a photo is in the document: tiles, pictures, a window. */
const photosIn = (page: RecordingPage): Promise<number> =>
  page.evaluate(() => document.querySelectorAll("[data-asset], img, dialog[open]").length);

export async function login(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "Opening the page without a session",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "no session");
            const asked: string[] = [];
            page.on("request", (request) => asked.push(new URL(request.url()).pathname));
            await page.goto(`${server.url}/`);
            await page.getByRole("button", { name: words.logIn }).waitFor();
            await quiet(page);
            const libraries = asked.filter((path) => path === "/api/v1/libraries" || path === "/api/libraries" || path.startsWith("/api/v1/libraries/"));
            if (libraries.length > 0) throw new Error(`the page asked for ${libraries.join(", ")} before anyone logged in`);
            if ((await photosIn(page)) !== 0) throw new Error("a photo is in the document of the login form");
            page.expectClean();
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A server without accounts",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const page = await pageOf(browser, server.url, "no accounts");
            await page.goto(`${server.url}/`);
            await tiles(page).first().waitFor();
            // A thumbnail still asked for when the first account is made is refused, and rightly so.
            await quiet(page);
            const designed = await byDesign(ctx);
            await page.getByRole("button", { name: shellWords.setUp }).click();
            const dialog = page.getByRole("dialog", { name: words.setUpTitle });
            await dialog.getByLabel(words.login, { exact: true }).fill("anna");
            await dialog.getByLabel(words.name, { exact: true }).fill("Anna");
            await dialog.getByLabel(words.password, { exact: true }).fill(PASSWORD);
            await dialog.getByRole("button", { name: words.createAdministrator }).click();
            await waitForAccount(page, "Anna");
            await dialog.waitFor({ state: "detached" });
            await tiles(page).first().waitFor();
            if ((await page.getByRole("button", { name: shellWords.setUp }).count()) !== 0) throw new Error("the set-up control is still offered");
            const session = (await (await page.request.get(`${server.url}/api/v1/session`)).json()) as { account?: { login: string; role: string } };
            if (session.account?.login !== "anna" || session.account.role !== "administrator") throw new Error(`the session is ${JSON.stringify(session)}`);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The session ends while the page is open",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "the session ends");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await waitForAccount(page, "Anna");
            await tiles(page).first().waitFor();
            const designed = await byDesign(ctx);
            // A photo is open.
            await tiles(page).first().click();
            await page.getByRole("dialog", { name: "Photo" }).waitFor();
            await quiet(page);
            const cookie = (await page.context().cookies()).map((one) => `${one.name}=${one.value}`).join("; ");
            const outside = client(server.url, cookie);
            succeeded(await outside.del("/api/v1/session"), "ending the session from outside");
            await focusPage(page);
            await page.getByRole("button", { name: words.logIn }).waitFor();
            await until("no photo left in the document", async () => ((await photosIn(page)) === 0 ? true : undefined));
            // Back leads nowhere that shows a photo.
            for (let step = 0; step < 6; step++) {
              const went = await page.goBack();
              if (went === null && step > 0) break;
              if ((await page.getByRole("button", { name: words.logIn }).count()) === 0 && (await photosIn(page)) !== 0) {
                throw new Error(`going back ${step + 1} step(s) shows a photo again`);
              }
              if ((await photosIn(page)) !== 0) throw new Error(`going back ${step + 1} step(s) shows a photo again`);
            }
            page.expectClean([
              ...designed,
              { path: /^\/api\/v1\/libraries$/, status: 401 },
              { path: /^\/api\/v1\/shared$/, status: 401 },
              { path: /^\/api\/v1\/libraries\/[^/]+\/(timeline|months(\/\d{4}-\d{2})?)$/, status: 401 },
              { path: /^\/api\/v1\/assets\/[^/]+$/, status: 401 },
              { path: /^\/t\/[^/]+\/(256|1440)$/, status: 401 },
              { path: /^\/api\/libraries\/[^/]+\/time-zone$/, status: 401 },
            ]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Logging out",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "logging out");
            await page.goto(`${server.url}/`);
            await logIn(page, "anna", PASSWORD);
            await waitForAccount(page, "Anna");
            const designed = await byDesign(ctx);
            await tiles(page).first().waitFor();
            await quiet(page);
            const cookie = (await page.context().cookies()).map((one) => `${one.name}=${one.value}`).join("; ");
            await page.getByRole("link", { name: say(shellWords.accountOf, { name: "Anna" }) }).click();
            await page.getByRole("button", { name: accountWords.logOut }).click();
            await page.getByRole("button", { name: words.logIn }).waitFor();
            if ((await photosIn(page)) !== 0) throw new Error("a photo is in the document after logging out");
            const after = await client(server.url, cookie).get("/api/v1/libraries");
            if (after.status !== 401) throw new Error(`the old session is still good: ${after.status}`);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A wrong password, then the right one",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "wrong password");
            await page.goto(`${server.url}/`);
            await logIn(page, "anna", "not the password");
            await page.getByText(words.wrong).waitFor();
            if ((await page.getByLabel(words.password, { exact: true }).inputValue()) !== "") throw new Error("the wrong password is left in the field");
            await logIn(page, "anna", PASSWORD);
            await waitForAccount(page, "Anna");
            await page.getByText(words.wrong).waitFor({ state: "detached" });
            await tiles(page).first().waitFor();
            page.expectClean([...(await byDesign(ctx)), { path: /^\/api\/v1\/session$/, status: 401 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Changing the password ends another browser's session",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            await setUpAdministrator(server.url);
            const here = await pageOf(browser, server.url, "the browser that changes it");
            const there = await pageOf(browser, server.url, "the other browser");
            for (const page of [here, there]) {
              await page.goto(`${server.url}/`);
              await logIn(page, "anna", PASSWORD);
              await waitForAccount(page, "Anna");
              await tiles(page).first().waitFor();
            }
            const designed = await byDesign(ctx);
            await quiet(here);
            await quiet(there);
            await here.getByRole("link", { name: say(shellWords.accountOf, { name: "Anna" }) }).click();
            await here.getByLabel(accountWords.current, { exact: true }).fill(PASSWORD);
            await here.getByLabel(accountWords.new).fill("another long password");
            await here.getByRole("button", { name: accountWords.changePassword }).click();
            await here.getByText(accountWords.changed).waitFor();
            await focusPage(there);
            await there.getByRole("button", { name: words.logIn }).waitFor();
            if ((await photosIn(there)) !== 0) throw new Error("the other browser still shows photos");
            // This browser stays logged in.
            await focusPage(here);
            await waitForAccount(here, "Anna");
            const stillMine = await here.request.get(`${server.url}/api/v1/session`);
            const body = (await stillMine.json()) as { account?: unknown };
            if (body.account === undefined) throw new Error("the browser that changed the password was logged out");
            here.expectClean(designed);
            there.expectClean([
              ...designed,
              { path: /^\/api\/v1\/libraries$/, status: 401 },
              { path: /^\/api\/v1\/shared$/, status: 401 },
              { path: /^\/api\/v1\/libraries\/[^/]+\/(timeline|months(\/\d{4}-\d{2})?)$/, status: 401 },
              { path: /^\/api\/libraries\/[^/]+\/time-zone$/, status: 401 },
            ]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Another account logging in on the same page sees none of the first one's names",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            await addMember(anna, "ben", "Ben", [SLUG]);
            const page = await pageOf(browser, server.url, "two people on one page");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await waitForAccount(page, "Anna");
            await tiles(page).first().waitFor();
            const designed = await byDesign(ctx);
            await quiet(page);
            // What Anna sees: every account, and both libraries.
            await page.goto(`${server.url}/settings/accounts`);
            await page.getByRole("heading", { name: accountsWords.title }).waitFor();
            await page.getByRole("button", { name: say(accountsWords.editName, { name: "Ben" }) }).waitFor();
            const cookie = (await page.context().cookies()).map((one) => `${one.name}=${one.value}`).join("; ");
            succeeded(await client(server.url, cookie).del("/api/v1/session"), "ending Anna's session from outside");
            await focusPage(page);
            await page.getByRole("button", { name: words.logIn }).waitFor();
            await logIn(page, "ben", PASSWORD);
            await waitForAccount(page, "Ben");
            await tiles(page).first().waitFor();
            const text = await page.evaluate(() => document.body.innerText + document.title + Array.from(document.querySelectorAll("[aria-label]")).map((one) => one.getAttribute("aria-label")).join(" "));
            for (const secret of ["Anna", "anna", "trips"]) {
              if (text.includes(secret)) throw new Error(`"${secret}" is on the page of the second person`);
            }
            if ((await page.getByRole("heading", { name: accountsWords.title }).count()) !== 0) throw new Error("the second person is shown the accounts");
            page.expectClean([
              ...designed,
              { path: /^\/api\/accounts$/, status: 401 },
              { path: /^\/api\/accounts$/, status: 403 },
              { path: /^\/api\/v1\/libraries$/, status: 401 },
              { path: /^\/api\/v1\/shared$/, status: 401 },
              { path: /^\/api\/v1\/libraries\/[^/]+\/(timeline|months(\/\d{4}-\d{2})?)$/, status: 401 },
              { path: /^\/api\/libraries\/[^/]+\/time-zone$/, status: 401 },
            ]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Reloading deep in the page",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            const found = await itemNamed(anna, SLUG, "wide.jpg");
            const address = addressOf(SLUG, found);
            // The document of a deep address is the same bytes as `/`, whether or not the photo exists.
            const root = await (await fetch(`${server.url}/`)).text();
            const deep = await (await fetch(`${server.url}${address}`)).text();
            const nowhere = await (await fetch(`${server.url}/photos/nowhere/nothing`)).text();
            if (root !== deep || root !== nowhere) throw new Error("the document of a deep address differs from `/`");
            const page = await pageOf(browser, server.url, "reloading deep");
            const designed = await byDesign(ctx);
            // Without a session: the login form, and nothing of the address's photo.
            await page.goto(`${server.url}${address}`);
            await page.getByRole("button", { name: words.logIn }).waitFor();
            if ((await photosIn(page)) !== 0) throw new Error("a photo is in the document of the login form");
            await quiet(page);
            await page.reload();
            await page.getByRole("button", { name: words.logIn }).waitFor();
            await quiet(page);
            // Logged in, the photo shows.
            await logIn(page, "anna", PASSWORD);
            const photo = page.getByRole("dialog", { name: "Photo" }).getByRole("img", { name: "wide.jpg" });
            await photo.waitFor();
            if (new URL(page.url()).pathname !== address) throw new Error(`after logging in the address is ${page.url()}`);
            // With a session: reloading shows it again.
            await quiet(page);
            await page.reload();
            await page.getByRole("dialog", { name: "Photo" }).getByRole("img", { name: "wide.jpg" }).waitFor();
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "serve --no-login says so and offers Accounts",
        async () => {
          const data = freshData(ctx);
          const first = await serve(ctx, data);
          try {
            await setUpAdministrator(first.url);
          } finally {
            await first.stop();
          }
          const server = await serve(ctx, data, ["--no-login"]);
          try {
            const page = await pageOf(browser, server.url, "no login");
            await page.goto(`${server.url}/`);
            await page.getByText(shellWords.loginOff).waitFor();
            await tiles(page).first().waitFor();
            await page.getByRole("link", { name: shellWords.more }).click();
            await page.getByRole("link", { name: shellWords.accounts }).click();
            await page.getByRole("heading", { name: accountsWords.title }).waitFor();
            await page.getByRole("button", { name: say(accountsWords.editName, { name: "Anna" }) }).waitFor();
            page.expectClean(await byDesign(ctx));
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
