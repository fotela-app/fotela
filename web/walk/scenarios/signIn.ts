// Signing in with a phone: the page shows a number, a stand-in phone (HTTP and a device token) approves it, and the page is in.
import { login as words } from "../../src/i18n/en/login.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { LOGGED_OUT, type RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  addMember,
  browse,
  byDesign,
  client,
  type Ctx,
  freshData,
  PASSWORD,
  pageOf,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  succeeded,
} from "../walks.ts";

const SLUG = "family";

/** Remembers the address of every request the page makes. */
function listen(page: RecordingPage, into: string[]): void {
  page.on("request", (request) => into.push(request.url()));
}

/** What the page shows for one sign-in: the code of its "Open in fotela" link, and its number. */
async function shown(page: RecordingPage): Promise<{ code: string; number: number }> {
  const link = page.getByRole("link", { name: words.phoneOpen });
  await link.waitFor();
  const href = (await link.getAttribute("href")) ?? "";
  const match = /^fotela:\/\/sign-in#o=[^&]+&c=(si1_[0-9a-f]{64})$/.exec(href);
  if (match === null) throw new Error(`the link of the page is not fotela://sign-in#o=...&c=...: ${href}`);
  const text = (await page.getByTestId("sign-in-number").textContent()) ?? "";
  const number = Number(text.trim());
  if (!Number.isInteger(number) || number < 10 || number > 99) throw new Error(`the page shows "${text}" as its number`);
  return { code: match[1] ?? "", number };
}

/** The stand-in for the phone: plain HTTP with a device token. */
function phoneOf(origin: string, token: string) {
  async function call(path: string, body: unknown): Promise<{ status: number; body: unknown; headers: Headers }> {
    const response = await fetch(origin + path, {
      method: "POST",
      headers: { accept: "application/json", "content-type": "application/json", authorization: `Bearer ${token}` },
      body: JSON.stringify(body),
    });
    const text = await response.text();
    return { status: response.status, body: text === "" ? null : JSON.parse(text), headers: response.headers };
  }
  return {
    look: async (code: string) => (succeeded(await call("/api/v1/sign-in/look", { code }), "look") as { choices: number[] }).choices,
    approve: (code: string, number: number) => call("/api/v1/sign-in/approve", { code, answer: "yes", number }),
  };
}

export async function signIn(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  const asked: string[] = [];
  const codes: string[] = [];
  try {
    await scenarios(report, [
      [
        "A phone approves the number the page shows, and the page is signed in",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            await addMember(anna, "bea", "Bea", [SLUG]);
            const token = (succeeded(await client(server.url).post("/api/v1/devices", { login: "bea", password: PASSWORD, name: "Stand-in phone" }), "device login") as { token: string }).token;
            const phone = phoneOf(server.url, token);
            const page = await pageOf(browser, server.url, "no session");
            listen(page, asked);
            await page.goto(`${server.url}/`);
            await page.getByRole("button", { name: words.phone }).click();
            const { code, number } = await shown(page);
            codes.push(code);
            const choices = await phone.look(code);
            if (choices.length !== 3 || !choices.includes(number)) throw new Error(`the phone is offered ${JSON.stringify(choices)}, which lacks the page's ${number}`);
            const approved = await phone.approve(code, number);
            if (approved.status !== 204) throw new Error(`approve answered ${approved.status}: ${JSON.stringify(approved.body)}`);
            // No reload by the walk: the page's own wait gets the session.
            await page.getByRole("link", { name: say(shellWords.accountOf, { name: "Bea" }) }).waitFor({ timeout: 2000 });
            await page.locator("[data-asset]").first().waitFor();
            if ((await page.getByRole("button", { name: words.logIn }).count()) !== 0) throw new Error("the login form is still on the page");
            // Signed in, the page shows the timeline, whose broken photos have no thumbnail by design.
            page.expectClean([...LOGGED_OUT, ...(await byDesign(ctx))]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A wrong number is refused, and Try again shows a new code",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            await addMember(anna, "bea", "Bea", [SLUG]);
            const token = (succeeded(await client(server.url).post("/api/v1/devices", { login: "bea", password: PASSWORD, name: "Stand-in phone" }), "device login") as { token: string }).token;
            const phone = phoneOf(server.url, token);
            // A page of its own, as after logging out: no session.
            const page = await pageOf(browser, server.url, "no session");
            listen(page, asked);
            await page.goto(`${server.url}/`);
            await page.getByRole("button", { name: words.phone }).click();
            const first = await shown(page);
            codes.push(first.code);
            const other = (await phone.look(first.code)).find((choice) => choice !== first.number);
            if (other === undefined) throw new Error("the phone is offered no number other than the page's");
            const refused = await phone.approve(first.code, other);
            if (refused.status !== 403) throw new Error(`a wrong number was answered ${refused.status}, not 403`);
            await page.getByText(words.phoneRefused, { exact: true }).waitFor({ timeout: 2000 });
            if ((await page.getByRole("button", { name: words.logIn }).count()) === 0) throw new Error("the login form went away");
            await page.getByRole("button", { name: words.phoneAgain }).click();
            const second = await shown(page);
            codes.push(second.code);
            if (second.code === first.code) throw new Error("Try again shows the same code");
            if ((await page.getByText(words.phoneRefused, { exact: true }).count()) !== 0) throw new Error("the refusal is still shown after Try again");
            // The refusal reaches the page as the wait's 403 `refused`; the first code is then cancelled.
            page.expectClean([...LOGGED_OUT, { path: /^\/api\/v1\/sign-in\/wait$/, status: 403 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Forgot your password shows the note, and no account name",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url);
            await addMember(anna, "bea", "Bea", [SLUG]);
            const page = await pageOf(browser, server.url, "no session");
            await page.goto(`${server.url}/`);
            await page.getByRole("button", { name: words.forgot }).click();
            await page.getByText(words.forgotPhone, { exact: true }).waitFor();
            await page.getByText(words.forgotAsk, { exact: true }).waitFor();
            const body = (await page.locator("body").innerText()).toLowerCase();
            for (const name of ["anna", "bea"]) if (body.includes(name)) throw new Error(`the page names the account ${name}`);
            page.expectClean(LOGGED_OUT);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Neither the code nor the secret (any 64-digit hex string) is in the address of a request",
        async () => {
          if (codes.length < 3) throw new Error(`only ${codes.length} code(s) were seen: the earlier scenarios did not run`);
          if (!asked.some((url) => url.includes("/api/v1/sign-in"))) throw new Error("no request of the sign-in was recorded");
          const found = asked.filter((url) => url.includes("si1_") || codes.some((code) => url.includes(code)));
          if (found.length > 0) throw new Error(`a request carried a code or secret in its address: ${found.join(", ")}`);
          if (asked.some((url) => /[0-9a-f]{64}/.test(url))) throw new Error("a request's address holds a 64-digit hex string");
        },
      ],
    ]);
  } finally {
    await browser.close();
  }
}
