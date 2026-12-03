// Accounts managed on the page: a grant given, what a member is offered, an account disabled.
import { common } from "../../src/i18n/en/common.ts";
import { accounts as words } from "../../src/i18n/en/accounts.ts";
import { login as loginWords } from "../../src/i18n/en/login.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { Report } from "../report.ts";
import {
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
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const SLUG = "family";

export async function accounts(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "A grant given on the page",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const libraries = (succeeded(await anna.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] }).libraries;
            const family = libraries.find((one) => one.slug === SLUG)?.name ?? SLUG;
            const wide = await itemNamed(anna, SLUG, "wide.jpg");

            // Anna adds Ben and gives him reader on family, on the page.
            const admin = await pageOf(browser, server.url, "the administrator");
            await withSessionOf(admin, server.url, anna);
            await admin.goto(`${server.url}/`);
            await waitForAccount(admin, "Anna");
            await admin.getByRole("link", { name: say(shellWords.accountOf, { name: "Anna" }) }).click();
            await admin.getByRole("link", { name: shellWords.accounts }).click();
            await admin.getByRole("button", { name: words.add }).click();
            const adding = admin.getByRole("dialog", { name: words.add });
            await adding.getByLabel(words.login, { exact: true }).fill("ben");
            await adding.getByLabel(words.name, { exact: true }).fill("Ben");
            await adding.getByLabel(words.password, { exact: true }).fill(PASSWORD);
            await adding.getByRole("button", { name: words.add }).click();
            await admin.getByText(say(words.addedNotice, { name: "Ben" })).waitFor();
            await admin.getByRole("button", { name: say(words.editName, { name: "Ben" }) }).click();
            const editing = admin.getByRole("dialog", { name: say(words.editName, { name: "Ben" }) });
            await editing.getByLabel(family, { exact: true }).selectOption({ label: words.levelReader });
            await editing.getByRole("button", { name: common.save }).click();
            await admin.getByText(say(words.saved, { name: "Ben" })).waitFor();
            await admin.getByText(say(words.reader, { library: family })).waitFor();

            // Ben logs in, in a browser of his own.
            const member = await pageOf(browser, server.url, "the member");
            await member.goto(`${server.url}/`);
            await logIn(member, "ben", PASSWORD);
            await waitForAccount(member, "Ben");
            await member.locator("[data-asset]").first().waitFor();
            const seen = (await (await member.request.get(`${server.url}/api/v1/libraries`)).json()) as { libraries: { slug: string; level: string }[] };
            if (seen.libraries.map((one) => `${one.slug}:${one.level}`).join() !== `${SLUG}:reader`) {
              throw new Error(`the member sees ${JSON.stringify(seen.libraries)}`);
            }
            const body = await member.evaluate(() => document.body.innerText);
            if (body.includes("trips")) throw new Error("the member's page names the library that was not granted");
            // Neither Accounts nor Time zones is offered.
            await member.getByRole("link", { name: say(shellWords.accountOf, { name: "Ben" }) }).click();
            const settings = member.getByRole("navigation", { name: shellWords.settings });
            await settings.getByRole("link", { name: shellWords.yourAccount }).waitFor();
            for (const name of [shellWords.accounts, shellWords.timeZones]) {
              if ((await member.getByRole("link", { name }).count()) !== 0) throw new Error(`the member is offered ${name}`);
            }

            // A change as Ben is refused.
            const ben = client(server.url);
            succeeded(await ben.post("/api/v1/session", { login: "ben", password: PASSWORD }), "Ben logs in");
            const op = { op_id: "walk-ben-1", op: "favorite.set", args: { assets: [wide.item.id], value: true } };
            const refused = await ben.post(`/api/v1/libraries/${SLUG}/ops`, op);
            if (refused.status !== 403) throw new Error(`a change by a reader was answered ${refused.status}, not 403`);

            // Disabling Ben ends his session.
            await admin.getByRole("link", { name: shellWords.accounts }).click();
            await admin.getByRole("button", { name: say(words.editName, { name: "Ben" }) }).click();
            const disabling = admin.getByRole("dialog", { name: say(words.editName, { name: "Ben" }) });
            await disabling.getByLabel(words.disabled).check();
            await disabling.getByRole("button", { name: common.save }).click();
            await admin.getByText(say(words.saved, { name: "Ben" })).waitFor();
            await quiet(member);
            await focusPage(member);
            await member.getByRole("button", { name: loginWords.logIn }).waitFor();
            if ((await ben.get("/api/v1/libraries")).status !== 401) throw new Error("Ben's other session is still good after his account was disabled");

            admin.expectClean(designed);
            member.expectClean([
              ...designed,
              { path: /^\/api\/v1\/libraries$/, status: 401 },
              { path: /^\/api\/v1\/shared$/, status: 401 },
              { path: /^\/api\/v1\/libraries\/[^/]+\/timeline$/, status: 401 },
              { path: /^\/api\/libraries\/[^/]+\/time-zone$/, status: 401 },
            ]);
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
