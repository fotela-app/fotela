// Adding a phone with a code: a stand-in phone reads the link the page shows and logs in with it, and the page names it.
import { devices as words } from "../../src/i18n/en/devices.ts";
import { common } from "../../src/i18n/en/common.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import type { Running } from "../server.ts";
import {
  browse,
  type Client,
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
  until,
  withSessionOf,
} from "../walks.ts";

/** What the server is told it is reached by. The walk's page is at a loopback address, which no phone can use. */
const HOME = "https://photos.example";

/** A server with an account that phones can reach. It starts twice: one told of such an address wants an account first. */
async function reachable(ctx: Ctx): Promise<{ server: Running; anna: Client }> {
  const data = freshData(ctx);
  const first = await serve(ctx, data);
  try {
    await setUpAdministrator(first.url);
  } finally {
    await first.stop();
  }
  const server = await serve(ctx, data, ["--origin", HOME]);
  const anna = client(server.url);
  succeeded(await anna.post("/api/v1/session", { login: "anna", password: PASSWORD }), "login");
  return { server, anna };
}

async function openDevices(page: RecordingPage, server: Running): Promise<void> {
  await page.goto(`${server.url}/settings/devices`);
  await page.getByRole("button", { name: words.add }).waitFor();
}

/** Asks for a code on the page and gives the one in its link. */
async function askForCode(page: RecordingPage, button: string = words.add): Promise<string> {
  await page.getByRole("button", { name: button }).click();
  const link = page.getByRole("link", { name: words.openHere });
  await link.waitFor();
  const href = (await link.getAttribute("href")) ?? "";
  const match = /^fotela:\/\/phone#o=([^&]+)&c=(pc1_[0-9a-f]{64})$/.exec(href);
  if (match === null) throw new Error(`the link of the page is not fotela://phone#o=...&c=...: ${href}`);
  const origin = decodeURIComponent(match[1] ?? "");
  if (origin !== HOME) throw new Error(`the link names ${origin}, not the address the server was told of`);
  await page.getByRole("img", { name: words.qrLabel }).waitFor();
  await page.getByText(HOME, { exact: true }).waitFor();
  return match[2] ?? "";
}

/** The stand-in for the phone: plain HTTP, with no session, no token and no origin. */
async function trade(server: Running, code: string, name: string): Promise<{ status: number; token: string }> {
  const response = await fetch(`${server.url}/api/v1/devices`, {
    method: "POST",
    headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ code, name }),
  });
  const body = (await response.json()) as { token?: string };
  return { status: response.status, token: body.token ?? "" };
}

export async function addPhone(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  const asked: string[] = [];
  const codes: string[] = [];
  try {
    await scenarios(report, [
      [
        "A phone logs in with the code of the page, which names it and can revoke it",
        async () => {
          const { server, anna } = await reachable(ctx);
          try {
            const page = await pageOf(browser, server.url, "adding a phone");
            page.on("request", (request) => asked.push(request.url()));
            await withSessionOf(page, server.url, anna);
            await openDevices(page, server);
            const code = await askForCode(page);
            codes.push(code);
            // A device that logs in with the password meanwhile is listed, and the panel stays.
            succeeded(await client(server.url).post("/api/v1/devices", { login: "anna", password: PASSWORD, name: "Backup script" }), "device login");
            await page.getByText("Backup script", { exact: true }).waitFor();
            await page.getByRole("img", { name: words.qrLabel }).waitFor();
            const phone = await trade(server, code, "Anna's iPhone");
            if (phone.status !== 201) throw new Error(`the phone was answered ${phone.status}, not 201`);
            // No reload by the walk: the page looks every 2 s.
            await page.getByText(say(words.isIn, { name: "Anna's iPhone" })).waitFor({ timeout: 5000 });
            if ((await page.getByRole("img", { name: words.qrLabel }).count()) !== 0) throw new Error("the used code is still shown");
            const mine = succeeded(await anna.withToken("GET", "/api/v1/session", phone.token), "the phone's session") as { account?: { login: string } };
            if (mine.account?.login !== "anna") throw new Error(`the phone is logged in as ${mine.account?.login}`);
            // The next code is another, and the first phone does not stand in for the second.
            const second = await askForCode(page, words.addAnother);
            codes.push(second);
            if (second === code) throw new Error("the page shows the same code again");
            const other = await trade(server, second, "Ben's Pixel");
            if (other.status !== 201) throw new Error(`the second phone was answered ${other.status}, not 201`);
            await page.getByText(say(words.isIn, { name: "Ben's Pixel" })).waitFor({ timeout: 5000 });
            await page.getByRole("button", { name: say(words.revokeNamed, { name: "Ben's Pixel" }) }).click();
            await page.getByText("Ben's Pixel").first().waitFor({ state: "detached" });
            const revoked = await anna.withToken("GET", "/api/v1/session", other.token);
            if (revoked.status !== 401) throw new Error(`the revoked phone is answered ${revoked.status}, not 401`);
            await quiet(page);
            page.expectClean();
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A code ends when the panel is closed, when the person goes elsewhere, and when the tab is reloaded",
        async () => {
          const { server, anna } = await reachable(ctx);
          try {
            const page = await pageOf(browser, server.url, "leaving the panel");
            page.on("request", (request) => asked.push(request.url()));
            await withSessionOf(page, server.url, anna);
            const cancelled = () => page.waitForResponse((response) => response.url().endsWith("/api/v1/devices/code/cancel"));
            const ways: [string, () => Promise<unknown>][] = [
              ["the panel was closed", () => Promise.all([cancelled(), page.getByRole("button", { name: common.close, exact: true }).click()])],
              [
                "the person went to another section",
                () =>
                  Promise.all([
                    cancelled(),
                    page.getByRole("navigation", { name: shellWords.settings, exact: true }).getByRole("link", { name: shellWords.yourAccount, exact: true }).click(),
                  ]),
              ],
              // Playwright does not report what a page sends as it goes; the new page has asked for its list after that.
              ["the tab was reloaded", () => page.reload().then(() => page.getByRole("button", { name: words.add }).waitFor())],
            ];
            for (const [what, leave] of ways) {
              await openDevices(page, server);
              const code = await askForCode(page);
              codes.push(code);
              await leave();
              const { status } = await trade(server, code, "Too late");
              if (status !== 404) throw new Error(`after ${what} the code was answered ${status}, not 404`);
            }
            await quiet(page);
            // A page that is left drops the list it was still asking for.
            page.expectClean([{ status: "aborted", path: /^\/api\/v1\/devices$/ }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A server that only this computer reaches makes no code, and says where to set an address",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            const page = await pageOf(browser, server.url, "no address");
            await withSessionOf(page, server.url, anna);
            await openDevices(page, server);
            await page.getByRole("button", { name: words.add }).click();
            await page.getByText(words.noAddress, { exact: true }).waitFor();
            if ((await page.getByRole("img", { name: words.qrLabel }).count()) !== 0) throw new Error("a QR code is shown with no address");
            await page.getByRole("link", { name: words.setAddress }).click();
            await until("the Server section", () => new URL(page.url()).pathname === "/settings/server");
            await page.getByRole("heading", { level: 1, name: shellWords.server }).waitFor();
            await quiet(page);
            page.expectClean([{ path: /^\/api\/v1\/devices\/code$/, status: 409 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "No code is in the address of a request",
        async () => {
          if (codes.length < 5) throw new Error(`only ${codes.length} code(s) were seen: the earlier scenarios did not run`);
          if (!asked.some((url) => url.endsWith("/api/v1/devices/code"))) throw new Error("no request for a code was recorded");
          const found = asked.filter((url) => url.includes("pc1_") || codes.some((code) => url.includes(code)));
          if (found.length > 0) throw new Error(`a request carried a code in its address: ${found.join(", ")}`);
        },
      ],
    ]);
  } finally {
    await browser.close();
  }
}
