// Family & friends on the page: inviting, joining through the link, changing and removing a person, what a member sees.
import { common as commonWords } from "../../src/i18n/en/common.ts";
import { family as words } from "../../src/i18n/en/family.ts";
import { invite as inviteWords } from "../../src/i18n/en/invite.ts";
import { jobs as jobsWords } from "../../src/i18n/en/jobs.ts";
import { join as joinWords } from "../../src/i18n/en/join.ts";
import { person as personWords } from "../../src/i18n/en/person.ts";
import { LOGGED_OUT } from "../browser.ts";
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

type Account = { account_id: string; login: string; role: string; disabled?: boolean; ends?: string; removed?: boolean };

/** What a message says before its first placeholder. */
const lead = (message: string): string => message.split("{")[0] ?? message;

/** The accounts as the server has them now. */
async function accountsOf(api: ReturnType<typeof client>): Promise<Account[]> {
  return (succeeded(await api.get("/api/v1/accounts"), "accounts") as { accounts: Account[] }).accounts;
}

export async function family(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "Inviting, joining, and the invitation used",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const libraries = (succeeded(await anna.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] }).libraries;
            const familyName = libraries.find((one) => one.slug === SLUG)?.name ?? SLUG;

            const admin = await pageOf(browser, server.url, "the administrator");
            await withSessionOf(admin, server.url, anna);
            await admin.goto(`${server.url}/family`);
            await admin.getByRole("heading", { name: words.title }).waitFor();
            await admin.getByRole("button", { name: words.invite }).click();
            const dialog = admin.getByRole("dialog", { name: inviteWords.title });
            await dialog.getByLabel(inviteWords.name, { exact: true }).fill("Ben Lee");
            const own = dialog.getByLabel(inviteWords.ownLibrary);
            if (!(await own.isChecked())) throw new Error("\"a library of their own\" is not ticked at first");
            await dialog.getByLabel(familyName, { exact: true }).check();
            await dialog.getByLabel(say(inviteWords.levelOf, { library: familyName })).selectOption({ label: inviteWords.canView });
            await dialog.getByRole("button", { name: inviteWords.make }).click();
            const link = await dialog.getByLabel(inviteWords.linkLabel).inputValue();
            if (!new RegExp(`^${server.url.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}/join#fi1_`).test(link)) throw new Error(`the link is ${link}`);
            await dialog.getByRole("button", { name: inviteWords.done }).click();

            // The person invited: a browser with no session.
            const guest = await pageOf(browser, server.url, "the person invited");
            const asked: string[] = [];
            guest.on("request", (request) => asked.push(request.url()));
            await guest.goto(link);
            await guest.getByLabel(joinWords.login, { exact: true }).waitFor();
            if (guest.url().includes("fi1_")) throw new Error(`the address still holds the token after the load: ${guest.url()}`);
            await guest.getByLabel(joinWords.login, { exact: true }).fill("ben");
            await guest.getByLabel(joinWords.password, { exact: true }).fill(PASSWORD);
            await guest.getByLabel(joinWords.passwordAgain, { exact: true }).fill(PASSWORD);
            await guest.getByRole("button", { name: joinWords.join, exact: true }).click();
            await guest.getByRole("heading", { name: say(joinWords.inTitle, { name: "Ben Lee" }) }).waitFor();
            if (guest.url().includes("fi1_")) throw new Error(`the address holds the token after joining: ${guest.url()}`);
            await guest.getByRole("link", { name: joinWords.openPhotos }).click();
            await guest.waitForURL(/\/photos\//);
            await waitForAccount(guest, "Ben Lee");
            const ben = (await (await guest.request.get(`${server.url}/api/v1/libraries`)).json()) as { libraries: { slug: string }[] };
            if (ben.libraries.length === 0) throw new Error("the new person has no library");
            if (!ben.libraries.some((one) => one.slug === SLUG)) throw new Error("the new person was not given the library that was ticked");
            const sent = asked.filter((url) => url.includes("fi1_"));
            if (sent.length > 0) throw new Error(`a request carried the token in its address: ${sent.join(", ")}`);

            // Back with the administrator: Ben is a person, no longer an invitation.
            await admin.goto(`${server.url}/family`);
            await admin.getByRole("link", { name: "Ben Lee", exact: true }).waitFor();
            await quiet(admin);
            if ((await admin.getByRole("button", { name: "Ben Lee", exact: true }).count()) !== 0) throw new Error("the invitation row is still listed");
            if ((await admin.getByText(new RegExp(`^${lead(words.invitedOpen).trim()}`)).count()) !== 0) throw new Error("Ben is still shown as invited");
            const invitations = (succeeded(await anna.get("/api/v1/invitations"), "invitations") as { invitations: { name: string; state: string }[] }).invitations;
            const used = invitations.find((one) => one.name === "Ben Lee");
            if (used?.state !== "used") throw new Error(`the invitation is ${used?.state ?? "missing"}, not used`);

            admin.expectClean(designed);
            guest.expectClean([...designed, ...LOGGED_OUT, { path: /^\/api\/v1\/session$/, status: 401 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A person changed and removed",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const cara = await addMember(anna, "cara", "Cara", [SLUG]);
            const now = async (): Promise<Account> => {
              const found = (await accountsOf(anna)).find((one) => one.account_id === cara);
              if (found === undefined) throw new Error("Cara is not in the accounts");
              return found;
            };

            const admin = await pageOf(browser, server.url, "the administrator");
            await withSessionOf(admin, server.url, anna);
            await admin.goto(`${server.url}/family`);
            await admin.getByRole("heading", { name: words.title }).waitFor();
            const row = admin.getByRole("link", { name: "Cara", exact: true });
            await row.click();
            await admin.getByRole("heading", { name: "Cara" }).waitFor();

            const role = admin.getByLabel(personWords.role, { exact: true });
            await role.selectOption({ label: personWords.administrator });
            const promoting = admin.getByRole("dialog", { name: say(personWords.makeAdminTitle, { name: "Cara" }) });
            await promoting.getByRole("button", { name: commonWords.cancel, exact: true }).click();
            if ((await role.inputValue()) !== "member") throw new Error("a cancelled dialog left the role on administrator");
            await role.selectOption({ label: personWords.administrator });
            await promoting.getByLabel(jobsWords.yourPassword, { exact: true }).fill("not the password");
            await promoting.getByRole("button", { name: personWords.makeAdmin, exact: true }).click();
            await promoting.getByText(jobsWords.yourPasswordWrong, { exact: true }).waitFor();
            if ((await now()).role !== "member") throw new Error("a wrong password made Cara an administrator");
            await promoting.getByLabel(jobsWords.yourPassword, { exact: true }).fill(PASSWORD);
            await promoting.getByRole("button", { name: personWords.makeAdmin, exact: true }).click();
            await until("Cara to be an administrator", async () => ((await now()).role === "administrator" ? true : undefined));
            await promoting.waitFor({ state: "detached" });
            await role.selectOption({ label: personWords.member });
            await until("Cara to be a member again", async () => ((await now()).role === "member" ? true : undefined));

            await admin.getByLabel(personWords.ends, { exact: true }).selectOption({ label: personWords.inAWeek });
            await until("Cara's account to have an end", async () => ((await now()).ends !== undefined ? true : undefined));
            await admin.getByRole("main").getByRole("link", { name: personWords.back, exact: true }).click();
            await row.waitFor();
            await row.getByText(new RegExp(`^${lead(words.ends).trim()}`)).waitFor();

            await row.click();
            await admin.getByRole("button", { name: personWords.turnOff, exact: true }).click();
            await until("Cara to be turned off", async () => ((await now()).disabled === true ? true : undefined));
            await admin.getByRole("main").getByRole("link", { name: personWords.back, exact: true }).click();
            await row.getByText(words.off, { exact: true }).waitFor();

            await row.click();
            await admin.getByRole("button", { name: personWords.turnOn, exact: true }).click();
            await until("Cara to be turned on", async () => ((await now()).disabled !== true ? true : undefined));

            await admin.getByRole("button", { name: personWords.removeButton, exact: true }).click();
            const asking = admin.getByRole("dialog", { name: say(personWords.removeAsk, { name: "Cara" }) });
            await asking.getByRole("button", { name: say(personWords.removeNow, { name: "Cara" }) }).click();
            await until("Cara to be removed", async () => ((await now()).removed === true ? true : undefined));
            await admin.getByText(say(personWords.removedNote, { name: "Cara" })).waitFor();

            await admin.getByRole("main").getByRole("link", { name: personWords.back, exact: true }).click();
            await row.getByText(words.removed, { exact: true }).waitFor();
            await row.click();
            await admin.getByText(say(personWords.removedNote, { name: "Cara" })).waitFor();
            await quiet(admin);
            for (const control of ["main button", "main select", "main input"]) {
              if ((await admin.locator(control).count()) !== 0) throw new Error(`the page of a removed person has a control (${control})`);
            }

            admin.expectClean([...designed, { path: /^\/api\/v1\/accounts\/[^/]+$/, status: 403 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator's invitation and a reset link, each shown once",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const cara = await addMember(anna, "cara", "Cara", [SLUG]);
            const admin = await pageOf(browser, server.url, "the administrator");
            await withSessionOf(admin, server.url, anna);

            await admin.goto(`${server.url}/family`);
            await admin.getByRole("button", { name: words.invite }).click();
            const inviting = admin.getByRole("dialog", { name: inviteWords.title });
            await inviting.getByLabel(inviteWords.name, { exact: true }).fill("Dora");
            await inviting.getByLabel(inviteWords.role, { exact: true }).selectOption({ label: inviteWords.administrator });
            await inviting.getByLabel(jobsWords.yourPassword, { exact: true }).fill(PASSWORD);
            await inviting.getByRole("button", { name: inviteWords.make }).click();
            const link = await inviting.getByLabel(inviteWords.linkLabel).inputValue();
            if (!link.includes("/join#fi1_")) throw new Error(`the link is ${link}`);
            await inviting.getByText(inviteWords.shownOnce, { exact: true }).waitFor();
            await inviting.getByRole("button", { name: inviteWords.done }).click();

            await admin.getByRole("button", { name: /Dora/ }).click();
            const again = admin.getByRole("dialog", { name: say(inviteWords.panelTitle, { name: "Dora" }) });
            await again.getByText(inviteWords.linkGone, { exact: true }).waitFor();
            if ((await again.getByLabel(inviteWords.linkLabel).count()) !== 0) throw new Error("the link is shown again");
            await again.getByRole("button", { name: inviteWords.takeBack }).click();
            await again.getByRole("button", { name: inviteWords.takeBack }).click();
            await again.waitFor({ state: "detached" });

            await admin.goto(`${server.url}/family/${cara}`);
            await admin.getByRole("button", { name: personWords.resetMake, exact: true }).click();
            const resetting = admin.getByRole("dialog", { name: say(inviteWords.resetTitle, { name: "Cara" }) });
            await resetting.getByLabel(jobsWords.yourPassword, { exact: true }).fill(PASSWORD);
            await resetting.getByRole("button", { name: inviteWords.resetMake, exact: true }).click();
            const reset = await resetting.getByLabel(inviteWords.linkLabel).inputValue();
            if (!reset.includes("/reset#fr1_")) throw new Error(`the reset link is ${reset}`);
            admin.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "The only administrator",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const own = (await accountsOf(anna)).find((one) => one.login === "anna");
            if (own === undefined) throw new Error("Anna is not in the accounts");
            const admin = await pageOf(browser, server.url, "the administrator");
            await withSessionOf(admin, server.url, anna);
            await admin.goto(`${server.url}/family/${own.account_id}`);
            await admin.getByText(personWords.you).waitFor();
            await quiet(admin);
            if ((await admin.getByRole("button", { name: personWords.removeButton, exact: true }).count()) !== 0) throw new Error("the only administrator can be removed");
            admin.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A member sees no control",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            await addMember(anna, "ben", "Ben", [SLUG]);
            const asBen = client(server.url);
            succeeded(await asBen.post("/api/v1/session", { login: "ben", password: PASSWORD }), "Ben logs in");
            const member = await pageOf(browser, server.url, "the member");
            await withSessionOf(member, server.url, asBen);
            await member.goto(`${server.url}/family`);
            await member.getByRole("heading", { name: words.title }).waitFor();
            await member.getByText(words.nobody).waitFor();
            await quiet(member);
            if ((await member.getByRole("button", { name: words.invite }).count()) !== 0) throw new Error("a member is offered to invite someone");
            if ((await member.getByRole("main").getByRole("link").count()) !== 0) throw new Error("a member is given a link on a row");
            member.expectClean([...designed, ...LOGGED_OUT]);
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
