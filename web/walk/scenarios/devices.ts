// Devices on the page: what is logged in, and revoking one.
import { devices as words } from "../../src/i18n/en/devices.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { Report } from "../report.ts";
import {
  browse,
  byDesign,
  client,
  type Ctx,
  freshData,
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

export async function devices(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "The list on the page",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const tokens: Record<string, string> = {};
            for (const name of ["Phone A", "Phone B"]) {
              const answer = succeeded(await client(server.url).post("/api/v1/devices", { login: "anna", password: PASSWORD, name }), `device login ${name}`) as { token?: string };
              if (typeof answer.token !== "string") throw new Error(`the login of ${name} gave no token`);
              tokens[name] = answer.token;
            }
            // Each token works, before anything is revoked.
            for (const [name, token] of Object.entries(tokens)) {
              const answer = await anna.withToken("GET", "/api/v1/libraries", token);
              if (answer.status !== 200) throw new Error(`the token of ${name} gives ${answer.status} before it was revoked`);
            }
            const page = await pageOf(browser, server.url, "the devices");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await waitForAccount(page, "Anna");
            await page.getByRole("link", { name: say(shellWords.accountOf, { name: "Anna" }) }).click();
            await page.getByRole("navigation", { name: shellWords.settings, exact: true }).getByRole("link", { name: shellWords.devices, exact: true }).click();
            await page.getByRole("heading", { name: words.title }).waitFor();
            for (const name of ["Phone A", "Phone B"]) await page.getByText(name, { exact: true }).waitFor();
            await page.getByRole("button", { name: say(words.revokeNamed, { name: "Phone A" }) }).click();
            await page.getByText("Phone A", { exact: true }).waitFor({ state: "detached" });
            await page.getByText("Phone B", { exact: true }).waitFor();
            await quiet(page);
            const revoked = await anna.withToken("GET", "/api/v1/libraries", tokens["Phone A"] ?? "");
            if (revoked.status !== 401) throw new Error(`the revoked token gives ${revoked.status}, not 401`);
            const kept = await anna.withToken("GET", "/api/v1/libraries", tokens["Phone B"] ?? "");
            if (kept.status !== 200) throw new Error(`the other token gives ${kept.status}, not 200`);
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
