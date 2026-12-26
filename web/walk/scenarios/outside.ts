// Signing in with a sign-in service (`[sign_in]` in `config.toml`): there and back in a real browser, on two sites, and
// signing in there again where others type their password.
import { appendFileSync } from "node:fs";
import { join } from "node:path";
import { managedAccounts, mismatch, session as sessionShape, type Shape } from "../../src/api/shapes.ts";
import { account as accountWords } from "../../src/i18n/en/account.ts";
import { devices as devicesWords } from "../../src/i18n/en/devices.ts";
import { jobs as jobsWords } from "../../src/i18n/en/jobs.ts";
import { login as words } from "../../src/i18n/en/login.ts";
import { maintenance as maintenanceWords } from "../../src/i18n/en/maintenance.ts";
import { outside as outsideWords } from "../../src/i18n/en/outside.ts";
import { person as personWords } from "../../src/i18n/en/person.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { startService } from "../service.ts";
import {
  browse,
  byDesign,
  client,
  type Ctx,
  fotela,
  freshData,
  itemNamed,
  pageOf,
  quiet,
  say,
  scenarios,
  serve,
  succeeded,
  ulid,
  until,
  waitForAccount,
} from "../walks.ts";

const SLUG = "family";
const NAME = "Example sign-in";
const ID = "user-0001";

/** Throws unless the answer has the page's shape for it. */
function fits(what: string, shape: Shape, value: unknown): void {
  const wrong = mismatch(shape, value, "");
  if (wrong !== null) throw new Error(`${what} does not fit its shape: ${wrong}`);
}

const cookiesOf = async (page: RecordingPage) => page.context().cookies();
const pathOf = (page: RecordingPage) => {
  const { pathname, hash } = new URL(page.url());
  return pathname + hash;
};

export async function outside(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  const service = await startService(NAME);
  /** A server that names the service, whose administrator, Anna, is tied to an id there. */
  const world = async (...args: string[]) => {
    const data = freshData(ctx);
    fotela(ctx, data, ["account", "create", "anna", "--admin", "--name", "Anna", "--outside-id", ID]);
    appendFileSync(join(data, "config.toml"), `\n${service.table}`);
    service.who = ID;
    service.asksFirst = true;
    service.asked.length = 0;
    // What was put in the trash just now may be emptied out of it.
    return serve(ctx, data, args, 0, "trash_retention_s=0");
  };
  const allowed = async () => [...(await byDesign(ctx)), { elsewhere: service.url }];
  /** The service's own page is there: go on from it. */
  const goOn = async (page: RecordingPage) => {
    await page.getByRole("heading", { name: NAME, exact: true }).waitFor();
    await page.getByRole("button", { name: "Continue" }).click();
  };
  const goThere = (page: RecordingPage) => page.getByRole("link", { name: say(outsideWords.signIn, { name: NAME }) }).click();
  try {
    await scenarios(report, [
      [
        "The service signs a person in, and they land in the photos",
        async () => {
          const server = await world();
          try {
            const page = await pageOf(browser, server.url, "signing in with the service");
            await page.goto(`${server.url}/`);
            await page.getByLabel(words.password, { exact: true }).waitFor();
            await goThere(page);
            await goOn(page);
            await waitForAccount(page, "Anna");
            await page.locator("[data-asset]").first().waitFor();
            await quiet(page);
            const cookies = await cookiesOf(page);
            const [session] = cookies;
            if (cookies.length !== 1 || session?.sameSite !== "Strict" || !session.httpOnly) throw new Error(`the cookies are ${JSON.stringify(cookies.map((one) => [one.name, one.sameSite]))}`);

            // Already signed in at the service: it sends the answer with nobody touching its page.
            await page.context().clearCookies();
            service.asksFirst = false;
            await page.goto(`${server.url}/sign-in/start`);
            await waitForAccount(page, "Anna");
            await quiet(page);
            const said = (await (await page.request.get(`${server.url}/api/v1/session`)).json()) as { account?: { outside?: boolean } };
            fits("the session", sessionShape, said);
            if (said.account?.outside !== true) throw new Error(`the session is ${JSON.stringify(said)}`);
            fits("the accounts", managedAccounts, await (await page.request.get(`${server.url}/api/v1/accounts`)).json());

            await page.goto(`${server.url}/settings/account`);
            await page.getByText(say(outsideWords.passwordIsThere, { name: NAME })).waitFor();
            if ((await page.getByRole("button", { name: accountWords.changeEllipsis }).count()) !== 0) throw new Error("the password can be changed here");
            await quiet(page);
            await page.getByRole("button", { name: accountWords.logOut }).click();
            await page.getByRole("button", { name: words.logIn }).waitFor();
            // The form that logging out leaves behind offers the service too, without the page being loaded again.
            await goThere(page);
            await waitForAccount(page, "Anna");
            await quiet(page);
            page.expectClean(await allowed());
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The trash is emptied after signing in again",
        async () => {
          const server = await world();
          try {
            const page = await pageOf(browser, server.url, "signing in again");
            service.asksFirst = false;
            await page.goto(`${server.url}/sign-in/start`);
            await waitForAccount(page, "Anna");
            await quiet(page);
            const anna = client(server.url, (await cookiesOf(page)).map((one) => `${one.name}=${one.value}`).join("; "));
            const found = await itemNamed(anna, SLUG, "wide.jpg");
            succeeded(await anna.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "asset.trash", args: { assets: [found.item.id] } }), "trashing a photo");

            const dialog = page.getByRole("dialog", { name: maintenanceWords.dialogTitle, exact: true });
            const open = async () => {
              await page.getByRole("button", { name: maintenanceWords.emptyNow, exact: true }).click();
              await dialog.waitFor();
            };
            const again = dialog.getByRole("link", { name: say(outsideWords.againLink, { name: NAME }) });
            await page.goto(`${server.url}/settings/maintenance`);
            await open();
            if ((await dialog.getByLabel(jobsWords.yourPassword, { exact: true }).count()) !== 0) throw new Error("a password is asked of a person who has none");
            service.asksFirst = true;
            await again.click();
            await page.getByRole("heading", { name: NAME, exact: true }).waitFor();
            // Somebody else is signed in there: it is not Anna who asked.
            service.who = "user-0002";
            await page.reload();
            await goOn(page);
            await page.getByText(say(outsideWords.againRefused, { name: NAME })).waitFor();
            if (pathOf(page) !== "/settings/maintenance") throw new Error(`back at ${page.url()}`);
            await waitForAccount(page, "Anna");

            service.who = ID;
            await open();
            await again.click();
            await goOn(page);
            await page.waitForURL(`${server.url}/settings/maintenance`);
            const asked = service.asked.at(-1);
            if (asked?.get("prompt") !== "login" || asked.get("max_age") !== "0") throw new Error(`asked ${asked?.get("prompt")}, ${asked?.get("max_age")}`);
            await open();
            await dialog.getByText(say(outsideWords.againDone, { name: NAME })).waitFor();
            await dialog.getByRole("button", { name: maintenanceWords.confirm, exact: true }).click();
            await dialog.waitFor({ state: "detached" });
            await until("the photo to be gone", async () => {
              const trash = succeeded(await anna.get(`/api/v1/libraries/${SLUG}/trash?limit=240`), "trash") as { items: unknown[] };
              return trash.items.length === 0;
            });
            await quiet(page);
            // The refused answer is one the page is told of by its address, not by a status.
            page.expectClean(await allowed());
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator is made after signing in again",
        async () => {
          const server = await world();
          try {
            const page = await pageOf(browser, server.url, "making an administrator without a password");
            service.asksFirst = false;
            await page.goto(`${server.url}/sign-in/start`);
            await waitForAccount(page, "Anna");
            await quiet(page);
            const anna = client(server.url, (await cookiesOf(page)).map((one) => `${one.name}=${one.value}`).join("; "));
            const made = succeeded(await anna.post("/api/v1/accounts", { login: "cara", name: "Cara", role: "member", password: "a long made-up password" }), "making Cara") as { account: { account_id: string } };
            const roleNow = async () => {
              const { accounts } = succeeded(await anna.get("/api/v1/accounts"), "the accounts") as { accounts: { login: string; role: string }[] };
              return accounts.find((one) => one.login === "cara")?.role;
            };
            const dialog = page.getByRole("dialog", { name: say(personWords.makeAdminTitle, { name: "Cara" }) });
            const open = async () => {
              await page.goto(`${server.url}/family/${made.account.account_id}`);
              await page.getByLabel(personWords.role, { exact: true }).selectOption({ label: personWords.administrator });
              await dialog.waitFor();
            };
            await open();
            if ((await dialog.getByLabel(jobsWords.yourPassword, { exact: true }).count()) !== 0) throw new Error("a password is asked of a person who has none");
            await dialog.getByRole("button", { name: personWords.makeAdmin, exact: true }).click();
            await dialog.getByText(say(outsideWords.againFirst, { name: NAME })).waitFor();
            if ((await roleNow()) !== "member") throw new Error("an administrator was made before Anna signed in again");
            await dialog.getByRole("link", { name: say(outsideWords.againLink, { name: NAME }) }).click();
            await page.waitForURL(`${server.url}/family`);
            await quiet(page);
            await open();
            await dialog.getByText(say(outsideWords.againDone, { name: NAME })).waitFor();
            await dialog.getByRole("button", { name: personWords.makeAdmin, exact: true }).click();
            await dialog.waitFor({ state: "detached" });
            if ((await roleNow()) !== "administrator") throw new Error("Cara is not an administrator");
            await quiet(page);
            page.expectClean(await allowed());
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A person whose password is with the service adds a phone with a code",
        async () => {
          const server = await world("--origin", "https://photos.example");
          try {
            const page = await pageOf(browser, server.url, "adding a phone without a password");
            service.asksFirst = false;
            await page.goto(`${server.url}/sign-in/start`);
            await waitForAccount(page, "Anna");
            await quiet(page);
            await page.goto(`${server.url}/settings/devices`);
            await page.getByText(say(outsideWords.devicesIntro, { name: NAME })).waitFor();
            await page.getByRole("button", { name: devicesWords.add }).click();
            const link = page.getByRole("link", { name: devicesWords.openHere });
            await link.waitFor();
            const code = /&c=(pc1_[0-9a-f]{64})$/.exec((await link.getAttribute("href")) ?? "")?.[1];
            const phone = succeeded(await client(server.url).post("/api/v1/devices", { code, name: "Anna's phone" }), "the phone's login") as { token: string };
            await page.getByText(say(devicesWords.isIn, { name: "Anna's phone" })).waitFor({ timeout: 5000 });
            const seen = succeeded(await client(server.url).withToken("GET", "/api/v1/session", phone.token), "the phone's session") as { account?: { login: string } };
            if (seen.account?.login !== "anna") throw new Error(`the phone is logged in as ${seen.account?.login}`);
            await quiet(page);
            page.expectClean(await allowed());
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A person who did not sign in, or whom nobody here knows, is told so at the login form",
        async () => {
          const server = await world();
          try {
            const page = await pageOf(browser, server.url, "not signed in");
            await page.goto(`${server.url}/login`);
            for (const [who, said] of [
              [null, outsideWords.cancelled],
              ["user-0002", outsideWords.refused],
            ] as const) {
              service.who = who;
              await goThere(page);
              await goOn(page);
              await page.getByRole("alert").getByText(say(said, { name: NAME })).waitFor();
              if (pathOf(page) !== "/login") throw new Error(`back at ${page.url()}`);
              if ((await cookiesOf(page)).length !== 0) throw new Error("a cookie is left");
            }
            await page.getByLabel(words.login, { exact: true }).waitFor();
            await page.getByRole("button", { name: words.forgot }).click();
            await page.getByText(say(outsideWords.forgot, { name: NAME })).waitFor();
            if ((await page.getByRole("navigation", { name: shellWords.views }).count()) !== 0) throw new Error("the frame is shown");
            page.expectClean(await allowed());
          } finally {
            await server.stop();
          }
        },
      ],
    ]);
  } finally {
    await service.stop();
    await browser.close();
  }
}
