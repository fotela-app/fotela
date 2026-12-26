// Joining and resetting through a link: a dead link, a new password, and a token that is never in an address.
import { appendFileSync } from "node:fs";
import path from "node:path";
import { join as words } from "../../src/i18n/en/join.ts";
import { LOGGED_OUT, type RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  addMember,
  browse,
  byDesign,
  client,
  type Ctx,
  fotela,
  freshData,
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
} from "../walks.ts";

const SLUG = "family";
const NEW_PASSWORD = "a different horse staple";

/** Remembers the address of every request the page makes. */
function listen(page: RecordingPage, into: string[]): void {
  page.on("request", (request) => into.push(request.url()));
}

/** Fails when a request carried a token in its address. */
function noToken(urls: string[]): void {
  const found = urls.filter((url) => url.includes("fi1_") || url.includes("fr1_"));
  if (found.length > 0) throw new Error(`a request carried a token in its address: ${found.join(", ")}`);
}

export async function join(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  const asked: string[] = [];
  try {
    await scenarios(report, [
      [
        "A dead invitation link",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "no session");
            listen(page, asked);
            await page.goto(`${server.url}/join#fi1_${"0".repeat(64)}`);
            await page.getByRole("heading", { name: words.deadTitle }).waitFor();
            await quiet(page);
            if (page.url().includes("#")) throw new Error(`the address still has its fragment: ${page.url()}`);
            if ((await page.getByLabel(words.login, { exact: true }).count()) !== 0) throw new Error("a dead link shows the form");
            page.expectClean([{ path: /^\/api\/join\/look$/, status: 404 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A reset link sets a new password",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const dan = await addMember(anna, "dan", "Dan", [SLUG]);
            const made = succeeded(await anna.post(`/api/v1/accounts/${dan}/reset`, { current: PASSWORD }), "reset link") as { token: string };
            const page = await pageOf(browser, server.url, "no session");
            listen(page, asked);
            await page.goto(`${server.url}/reset#${made.token}`);
            await page.getByLabel(words.newPassword, { exact: true }).waitFor();
            if (page.url().includes("#") || page.url().includes("fr1_")) throw new Error(`the address still holds the token: ${page.url()}`);
            await page.getByLabel(words.newPassword, { exact: true }).fill(NEW_PASSWORD);
            await page.getByLabel(words.newPasswordAgain, { exact: true }).fill(NEW_PASSWORD);
            await page.getByRole("button", { name: words.setPassword }).click();
            await page.getByRole("heading", { name: words.doneTitle }).waitFor();
            await page.getByRole("link", { name: words.logIn }).click();
            await logIn(page, "dan", NEW_PASSWORD);
            await waitForAccount(page, "Dan");
            await page.locator("[data-asset]").first().waitFor();
            if (page.url().includes("fr1_")) throw new Error(`the address holds the token: ${page.url()}`);
            const old = await client(server.url).post("/api/v1/session", { login: "dan", password: PASSWORD });
            if (old.status !== 401) throw new Error(`the old password was answered ${old.status}, not 401`);
            page.expectClean([...designed, ...LOGGED_OUT, { path: /^\/api\/v1\/session$/, status: 401 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The first administrator sets a password with the link made on the operator's socket",
        async () => {
          if (process.platform === "win32") return report.note("NOT TESTED: the operator's socket is for Linux and macOS");
          const data = freshData(ctx);
          appendFileSync(path.join(data, "config.toml"), `\n[operator]\nsocket = ${JSON.stringify(path.join(ctx.dir, "op.sock"))}\n`);
          fotela(ctx, data, ["account", "create", "anna", "--name", "Anna", "--admin", "--no-password"]);
          const server = await serve(ctx, data);
          try {
            const link = JSON.parse(fotela(ctx, data, ["operator", "first-link", "--json"])) as { path: string };
            const page = await pageOf(browser, server.url, "no session");
            listen(page, asked);
            await page.goto(`${server.url}${link.path}`);
            await page.getByLabel(words.newPassword, { exact: true }).fill(NEW_PASSWORD);
            await page.getByLabel(words.newPasswordAgain, { exact: true }).fill(NEW_PASSWORD);
            await page.getByRole("button", { name: words.setPassword }).click();
            await page.getByRole("heading", { name: words.doneTitle }).waitFor();
            await page.getByRole("link", { name: words.logIn }).click();
            await logIn(page, "anna", NEW_PASSWORD);
            await waitForAccount(page, "Anna");
            await page.locator("[data-asset]").first().waitFor();
            page.expectClean([...(await byDesign(ctx)), ...LOGGED_OUT]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The token is never sent in an address",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            const made = succeeded(
              await anna.post("/api/v1/invitations", { name: "Eve Park", role: "member", own_library: true, grants: [{ library: SLUG, level: "reader" }] }),
              "invitation",
            ) as { token: string };
            const page = await pageOf(browser, server.url, "no session");
            listen(page, asked);
            await page.goto(`${server.url}/join#${made.token}`);
            await page.getByLabel(words.login, { exact: true }).fill("eve");
            await page.getByLabel(words.password, { exact: true }).fill(PASSWORD);
            await page.getByLabel(words.passwordAgain, { exact: true }).fill(PASSWORD);
            await page.getByRole("button", { name: words.join, exact: true }).click();
            await page.getByRole("heading", { name: say(words.inTitle, { name: "Eve Park" }) }).waitFor();
            // The two earlier scenarios used a reset link and a dead one; this one a real invitation: together all three flows.
            if (!asked.some((url) => url.includes("/api/reset"))) throw new Error("no request of the reset flow was recorded");
            if (!asked.some((url) => url.includes("/api/join"))) throw new Error("no request of the join flow was recorded");
            noToken(asked);
            if (page.url().includes("fi1_")) throw new Error(`the address holds the token: ${page.url()}`);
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
