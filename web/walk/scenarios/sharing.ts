// Sharing on the page: a library shown to a group and left again, what a writer is offered, an album shown to a group.
import { access as words } from "../../src/i18n/en/access.ts";
import { collections as collectionWords } from "../../src/i18n/en/collections.ts";
import { shared as sharedWords } from "../../src/i18n/en/shared.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { LOGGED_OUT } from "../browser.ts";
import type { Report } from "../report.ts";
import {
  addMember,
  browse,
  byDesign,
  client,
  type Client,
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
  ulid,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const OWN = "trips";
const OTHER = "family";
const GROUP = "Friends";

/** The name a library has, as the server gives it. */
async function nameOf(api: Client, slug: string): Promise<string> {
  const libraries = (succeeded(await api.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] }).libraries;
  return libraries.find((one) => one.slug === slug)?.name ?? slug;
}

/** A client logged in as this person. */
async function loggedIn(origin: string, login: string): Promise<Client> {
  const api = client(origin);
  succeeded(await api.post("/api/v1/session", { login, password: PASSWORD }), `${login} logs in`);
  return api;
}

/** Eve owns a library and Finn is in the group Friends; gives both and the administrator. */
async function people(origin: string, finnLibraries: string[]) {
  const anna = await setUpAdministrator(origin);
  const eve = await addMember(anna, "eve", "Eve", []);
  const finn = await addMember(anna, "finn", "Finn", finnLibraries);
  succeeded(await anna.post(`/api/v1/accounts/${eve}`, { grants: [{ library: OWN, level: "owner" }] }), "eve owns a library");
  succeeded(await anna.post("/api/admin/groups", { name: GROUP, members: [finn] }), "the group");
  return { anna, eve, finn, asEve: await loggedIn(origin, "eve"), asFinn: await loggedIn(origin, "finn") };
}

export async function sharing(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    await scenarios(report, [
      [
        "An owner shares a library with a group, and a member of it leaves it",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const { anna, asEve, asFinn } = await people(server.url, [OTHER]);
            const name = await nameOf(anna, OWN);

            const owner = await pageOf(browser, server.url, "the owner");
            await withSessionOf(owner, server.url, asEve);
            await owner.goto(`${server.url}/photos/${OWN}`);
            await waitForAccount(owner, "Eve");
            await owner.getByRole("button", { name: say(shellWords.libraryMenu, { name }) }).click();
            if ((await owner.getByRole("button", { name: shellWords.leaveLibrary }).count()) !== 0) throw new Error("an owner is offered to leave");
            await owner.getByRole("button", { name: shellWords.shareLibrary }).click();
            const dialog = owner.getByRole("dialog", { name: say(words.title, { library: name }) });
            await dialog.getByLabel(words.who, { exact: true }).selectOption({ label: GROUP });
            await dialog.getByLabel(words.canView, { exact: true }).selectOption({ label: words.canView });
            await dialog.getByRole("button", { name: words.share, exact: true }).click();
            await dialog.getByRole("button", { name: say(words.stopNamed, { name: GROUP }) }).waitFor();
            await quiet(owner);

            const member = await pageOf(browser, server.url, "the member of the group");
            await withSessionOf(member, server.url, asFinn);
            await member.goto(`${server.url}/photos/${OTHER}`);
            await waitForAccount(member, "Finn");
            const row = (): ReturnType<typeof member.getByRole> =>
              member.getByRole("link", { name: shellWords.shared, description: shellWords.sharedNew });
            await row().waitFor();
            await member.getByRole("link", { name: shellWords.shared }).first().click();
            await member.getByRole("heading", { name: sharedWords.libraries }).waitFor();
            const line = member.getByRole("listitem").filter({ hasText: name });
            await line.getByText(sharedWords.new, { exact: true }).waitFor();
            await quiet(member);

            // Away and back: nothing is new any more.
            await member.getByRole("link", { name: shellWords.library, exact: true }).first().click();
            await member.waitForURL(/\/photos\//);
            await until("the row to stop being described as new", async () => ((await row().count()) === 0 ? true : undefined));
            await member.getByRole("link", { name: shellWords.shared }).first().click();
            await line.getByRole("button", { name: say(sharedWords.leaveNamed, { name }) }).waitFor();
            await quiet(member);
            if ((await line.getByText(sharedWords.new, { exact: true }).count()) !== 0) throw new Error("the library is still marked new");

            await line.getByRole("button", { name: say(sharedWords.leaveNamed, { name }) }).click();
            await member.getByRole("dialog", { name: say(sharedWords.leaveAsk, { name }) }).getByRole("button", { name: sharedWords.leave, exact: true }).click();
            await until("the library to leave the list", async () => ((await member.getByRole("listitem").filter({ hasText: name }).count()) === 0 ? true : undefined));
            await member.getByRole("link", { name: shellWords.library, exact: true }).first().click();
            await member.waitForURL(/\/photos\//);
            await member.getByRole("button", { name: say(shellWords.libraryMenu, { name: await nameOf(anna, OTHER) }) }).click();
            if ((await member.getByRole("link", { name }).count()) !== 0) throw new Error("the library is still in the library picker");
            const left = (succeeded(await asFinn.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string }[] }).libraries;
            if (left.some((one) => one.slug === OWN)) throw new Error("the server still gives the library to the member");

            owner.expectClean(designed);
            member.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A writer is offered no sharing",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const anna = await setUpAdministrator(server.url);
            const finn = await addMember(anna, "finn", "Finn", []);
            succeeded(await anna.post(`/api/v1/accounts/${finn}`, { grants: [{ library: OTHER, level: "writer" }] }), "finn writes");
            const name = await nameOf(anna, OTHER);
            const asFinn = await loggedIn(server.url, "finn");
            const page = await pageOf(browser, server.url, "the writer");
            await withSessionOf(page, server.url, asFinn);
            await page.goto(`${server.url}/photos/${OTHER}`);
            await waitForAccount(page, "Finn");
            await page.getByRole("button", { name: say(shellWords.libraryMenu, { name }) }).click();
            await page.getByRole("button", { name: shellWords.leaveLibrary }).waitFor();
            if ((await page.getByRole("button", { name: shellWords.shareLibrary }).count()) !== 0) throw new Error("a writer is offered to share the library");
            page.expectClean([...designed, ...LOGGED_OUT]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An album is shown to a group",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const designed = await byDesign(ctx);
            const { asEve, asFinn } = await people(server.url, []);
            const album = ulid();
            succeeded(await asEve.post(`/api/v1/libraries/${OWN}/ops`, { op_id: ulid(), op: "album.create", args: { album_id: album, title: "Summer" } }), "album.create");
            succeeded(await asEve.post(`/api/v1/libraries/${OWN}/ops`, { op_id: ulid(), op: "album.share", args: { album_id: album, shared: true } }), "album.share");

            const owner = await pageOf(browser, server.url, "the owner");
            await withSessionOf(owner, server.url, asEve);
            await owner.goto(`${server.url}/albums/${OWN}/${album}`);
            await owner.getByRole("button", { name: collectionWords.share, exact: true }).click();
            const dialog = owner.getByRole("dialog", { name: collectionWords.shareAlbum });
            await dialog.getByRole("heading", { name: collectionWords.addGroup }).waitFor();
            await dialog.getByRole("button", { name: say(collectionWords.addNamed, { name: GROUP }) }).click();
            await dialog.getByRole("button", { name: say(collectionWords.removeNamed, { name: GROUP }) }).waitFor();
            await dialog.getByRole("heading", { name: collectionWords.groupsShown }).waitFor();
            if ((await dialog.getByText(GROUP, { exact: true }).count()) !== 1) throw new Error("the group is not listed exactly once");

            const member = await pageOf(browser, server.url, "the member of the group");
            await withSessionOf(member, server.url, asFinn);
            await member.goto(`${server.url}/shared`);
            await member.getByRole("heading", { name: sharedWords.albums }).waitFor();
            await member.getByRole("link", { name: /Summer/ }).waitFor();
            // The share dialog's collect panel asks for the album's link; with none, 404 is the answer that says so.
            owner.expectClean([...designed, { path: /^\/api\/v1\/albums\/[^/]+\/collect$/, status: 404 }]);
            member.expectClean(designed);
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
