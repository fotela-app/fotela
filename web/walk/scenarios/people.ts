// Who people are, in a real browser: two people related once and each seeing the other by their word, a person in photos
// linked to a member and shown as who they are, and a new person saying which face is theirs after joining.
// It needs the face helper and SFace beside the binary (`scripts/fetch-face-models.sh <its folder>`), and fails when
// they are not there rather than passing without them.
import { copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import type * as shapes from "../../src/api/shapes.ts";
import { account as accountWords } from "../../src/i18n/en/account.ts";
import { faces as facesWords } from "../../src/i18n/en/faces.ts";
import { family as familyWords } from "../../src/i18n/en/family.ts";
import { invite as inviteWords } from "../../src/i18n/en/invite.ts";
import { join as joinWords } from "../../src/i18n/en/join.ts";
import { person as personWords } from "../../src/i18n/en/person.ts";
import { relate as relateWords } from "../../src/i18n/en/relate.ts";
import { relations as relationWords } from "../../src/i18n/en/relations.ts";
import { who as whoWords } from "../../src/i18n/en/who.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { repoRoot } from "../server.ts";
import {
  browse,
  byDesign,
  type Client,
  client,
  type Ctx,
  fotela,
  freshData,
  itemNamed,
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
import { assetOf, facesOf, PHOTOS, peopleOf, SLUG } from "./faces.ts";

const NAME = "Sunita";

/**
 * The word of the page for what a member is to the reader, from its catalogue: `src/screens/family/relation.ts` is
 * the page's own and imports the catalogue as a folder, which Node cannot load here.
 */
const relationWord = (relation: "parent" | "child" | "friend", gender: "male" | undefined): string | null =>
  relation === "child" ? (gender === "male" ? relationWords.childMale : relationWords.child) : relation === "parent" ? relationWords.parent : relationWords.friend;

type Family = { me?: string; members: shapes.FamilyMember[]; relations: { kind: string; a: string; b: string }[] };

/** The family as this client reads it. */
async function familyOf(api: Client): Promise<Family> {
  return succeeded(await api.get("/api/v1/family"), "family") as Family;
}

/** A client logged in as this person. */
async function loggedIn(origin: string, login: string): Promise<Client> {
  const api = client(origin);
  succeeded(await api.post("/api/v1/session", { login, password: PASSWORD }), `${login} logs in`);
  return api;
}

/** An invitation made through the page, by the administrator on Family & friends: the link. */
async function invitation(page: RecordingPage, origin: string, name: string, libraryName: string, level: string): Promise<string> {
  await page.goto(`${origin}/family`);
  await page.getByRole("heading", { name: familyWords.title }).waitFor();
  await page.getByRole("button", { name: familyWords.invite }).click();
  const dialog = page.getByRole("dialog", { name: inviteWords.title });
  await dialog.getByLabel(inviteWords.name, { exact: true }).fill(name);
  await dialog.getByLabel(inviteWords.ownLibrary).uncheck();
  await dialog.getByLabel(libraryName, { exact: true }).check();
  await dialog.getByLabel(say(inviteWords.levelOf, { library: libraryName })).selectOption({ label: level });
  await dialog.getByRole("button", { name: inviteWords.make }).click();
  const link = await dialog.getByLabel(inviteWords.linkLabel).inputValue();
  await dialog.getByRole("button", { name: inviteWords.done }).click();
  return link;
}

/** The person invited opens the link in a browser of their own and joins; the page is left on what it shows after joining. */
async function joins(page: RecordingPage, link: string, login: string, name: string): Promise<void> {
  await page.goto(link);
  await page.getByLabel(joinWords.login, { exact: true }).fill(login);
  await page.getByLabel(joinWords.password, { exact: true }).fill(PASSWORD);
  await page.getByLabel(joinWords.passwordAgain, { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: joinWords.join, exact: true }).click();
  await page.getByRole("heading", { name: say(joinWords.inTitle, { name }) }).waitFor();
}

export async function people(report: Report, ctx: Ctx): Promise<void> {
  const data = freshData(ctx);
  const folder = join(ctx.dir, "known-faces");
  mkdirSync(folder, { recursive: true });
  for (const name of PHOTOS) copyFileSync(join(repoRoot, "crates", "fotela-media", "assets", "faces", name), join(folder, name));
  fotela(ctx, data, ["import", folder, "--library", SLUG]);

  const server = await serve(ctx, data);
  const browser = await browse(ctx);
  try {
    const designed = await byDesign(ctx);
    const anna = await setUpAdministrator(server.url);
    const page = await pageOf(browser, server.url, "the administrator, people");
    await withSessionOf(page, server.url, anna);
    const library = (succeeded(await anna.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] }).libraries.find(
      (one) => one.slug === SLUG,
    );
    if (library === undefined) throw new Error(`no library ${SLUG}`);

    // Faces on and found to the end, and one face named over the API.
    const before = await facesOf(anna);
    const sface = before.models.find((one) => one.name === "sface");
    if (sface?.available !== true) {
      throw new Error(`SFace is not available (${JSON.stringify(before.models)}): build fotela-faces and run scripts/fetch-face-models.sh into the binary's folder`);
    }
    succeeded(await anna.post(`/api/admin/libraries/${SLUG}/faces`, { enabled: true }), "faces on");
    const began = Date.now();
    let last: shapes.FacesState | undefined;
    const done = await until(
      "faces to be found in the four photographs",
      async () => {
        const state = (last = await facesOf(anna));
        return state.enabled && !state.progress.running && state.progress.total >= PHOTOS.length && state.progress.done === state.progress.total ? state : undefined;
      },
      120000,
      1000,
    ).catch((error: unknown) => {
      throw new Error(`${error instanceof Error ? error.message : String(error)}: ${JSON.stringify(last?.progress)}`);
    });
    report.note(`faces found in ${done.progress.done} photos with ${done.model} in ${((Date.now() - began) / 1000).toFixed(1)} s`);
    const williams = await itemNamed(anna, SLUG, "williams-2004.jpg");
    const shown = ((await assetOf(anna, williams.item.id)).faces ?? [])[0];
    if (shown === undefined) throw new Error("williams-2004.jpg has no face");
    const sunita = ulid();
    succeeded(await anna.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "person.create", args: { person_id: sunita, name: NAME } }), "person.create");
    succeeded(
      await anna.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "face.assign", args: { person_id: sunita, faces: [{ asset: williams.item.id, box: shown.box }] } }),
      "face.assign",
    );
    await until("her to be named", async () => ((await peopleOf(anna)).some((one) => one.person_id === sunita && one.name === NAME) ? true : undefined));
    // Anna has a member of her own, which "You" in the sentences of her page is.
    const annaMember = (succeeded(await anna.post("/api/v1/family/me", {}), "anna's own member") as Family).me;
    if (annaMember === undefined) throw new Error("anna has no member after asking for one");

    await scenarios(report, [
      [
        "Two people are related once, and each sees the other by their word",
        async () => {
          const link = await invitation(page, server.url, "Ben", library.name, inviteWords.canView);
          const guest = await pageOf(browser, server.url, "ben");
          await joins(guest, link, "ben", "Ben");
          const asBen = await loggedIn(server.url, "ben");
          const benMember = (succeeded(await asBen.post("/api/v1/family/me", {}), "ben's own member") as Family).me;
          if (benMember === undefined) throw new Error("ben has no member after asking for one");
          succeeded(await anna.post(`/api/v1/family/members/${benMember}`, { gender: "male" }), "ben is a man");
          const benAccount = ((succeeded(await anna.get("/api/v1/accounts"), "accounts") as { accounts: { account_id: string; login: string }[] }).accounts).find(
            (one) => one.login === "ben",
          );
          if (benAccount === undefined) throw new Error("ben is not in the accounts");

          await page.goto(`${server.url}/family/${benAccount.account_id}`);
          await page.getByRole("heading", { name: "Ben" }).waitFor();
          await page.getByRole("button", { name: personWords.change, exact: true }).click();
          await page.getByLabel(say(relateWords.asYour, { name: "Ben" }), { exact: true }).selectOption({ label: relateWords.child });
          await page.locator("form").filter({ hasText: relateWords.other }).getByRole("button", { name: relateWords.save, exact: true }).click();
          const word = relationWord("child", "male");
          if (word === null) throw new Error("the page has no word for a male child");
          await page.getByText(say(personWords.isYour, { name: "Ben", word }), { exact: true }).waitFor();

          const facts = (await familyOf(anna)).relations;
          const [only] = facts;
          if (facts.length !== 1 || only?.kind !== "parent" || only.a !== annaMember || only.b !== benMember) {
            throw new Error(`the family holds ${JSON.stringify(facts)}, not one parent fact from anna to ben`);
          }

          await guest.goto(`${server.url}/family`);
          await guest.getByRole("heading", { name: familyWords.title }).waitFor();
          const parent = relationWord("parent", undefined);
          if (parent === null) throw new Error("the page has no word for a parent");
          await guest.getByRole("listitem").filter({ hasText: "Anna" }).getByText(parent, { exact: true }).waitFor();
          await quiet(guest);
          report.exercised(`anna says Ben is her child: "${word}" on his page, "${parent}" on his Family & friends, one parent fact`);
          page.expectClean(designed);
          await guest.close();
        },
      ],
      [
        "A face is linked to a member and shows who they are",
        async () => {
          await quiet(page);
          await page.goto(`${server.url}/people/${SLUG}`);
          await page.getByRole("link", { name: new RegExp(NAME) }).click();
          await page.getByRole("heading", { name: NAME }).waitFor();
          await page.getByRole("button", { name: facesWords.linkTo, exact: true }).click();
          const asking = page.getByRole("dialog", { name: say(facesWords.whoIs, { name: NAME }) });
          await asking.getByLabel(facesWords.filter, { exact: true }).fill(NAME);
          await asking.getByRole("button", { name: say(facesWords.someoneNew, { name: NAME }) }).click();
          await asking.waitFor({ state: "hidden" });
          await page.getByRole("paragraph").filter({ hasText: facesWords.noAccount }).waitFor();
          const linked = (await peopleOf(anna)).find((one) => one.person_id === sunita)?.member;
          if (linked === undefined) throw new Error("she is not linked to a member");

          await quiet(page);
          await page.goto(`${server.url}/family`);
          const section = page.getByRole("heading", { name: familyWords.withoutAccount });
          await section.waitFor();
          await page.getByRole("button", { name: new RegExp(NAME) }).click();
          const dialog = page.getByRole("dialog", { name: relateWords.title });
          await dialog.getByLabel(say(relateWords.asYour, { name: NAME }), { exact: true }).selectOption({ label: relateWords.friend });
          await dialog.getByRole("button", { name: relateWords.save, exact: true }).click();
          await dialog.waitFor({ state: "hidden" });
          const friend = relationWord("friend", undefined);
          if (friend === null) throw new Error("the page has no word for a friend");

          await quiet(page);
          await page.goto(`${server.url}/people/${SLUG}`);
          await page.getByRole("link", { name: new RegExp(NAME) }).click();
          // What is said of her, fact by fact, under her name: no account, then the relation.
          const said = page.locator("[data-facts]");
          await said.getByText(facesWords.noAccount, { exact: true }).waitFor();
          await said.getByText(friend, { exact: true }).waitFor();
          await page.getByRole("button", { name: facesWords.personMenu, exact: true }).click();
          await page.getByRole("menuitem", { name: facesWords.unlink, exact: true }).click();
          await page.getByRole("button", { name: facesWords.linkTo, exact: true }).waitFor();
          if ((await page.getByText(facesWords.noAccount).count()) > 0) throw new Error("the line about who she is stays after Unlink");
          const after = (await peopleOf(anna)).find((one) => one.person_id === sunita);
          if (after === undefined || after.member !== undefined) throw new Error(`she is still linked after Unlink: ${JSON.stringify(after)}`);
          report.exercised(`linked to someone new, related as a friend ("${friend}"), unlinked`);
          await quiet(page);
          page.expectClean(designed);
        },
      ],
      [
        "A new person says which face is theirs after joining",
        async () => {
          const link = await invitation(page, server.url, "Cleo", library.name, inviteWords.canAdd);
          const guest = await pageOf(browser, server.url, "cleo");
          await joins(guest, link, "cleo", "Cleo");
          await guest.getByRole("heading", { name: whoWords.title }).waitFor();
          await guest.getByRole("button", { name: NAME }).click();
          await guest.getByRole("heading", { name: whoWords.title }).waitFor({ state: "hidden" });

          const asCleo = await loggedIn(server.url, "cleo");
          const mine = await until("cleo's member to have a picture", async () => {
            const family = await familyOf(asCleo);
            const member = family.members.find((one) => one.member_id === family.me);
            return member?.has_picture === true ? { me: family.me, member } : undefined;
          });
          const linked = (await peopleOf(asCleo)).find((one) => one.person_id === sunita)?.member;
          if (linked?.member_id !== mine.me) throw new Error(`she is linked to ${linked?.member_id}, not to cleo's member ${mine.me}`);

          await guest.goto(`${server.url}/settings/account`);
          await waitForAccount(guest, "Cleo");
          await guest.getByRole("heading", { name: accountWords.youInPhotos }).waitFor();
          const picture = guest.locator(`img[src^="/api/v1/members/${mine.me}/picture"]`).first();
          await picture.waitFor();
          await until("the picture to have loaded", async () => ((await picture.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0)) ? true : undefined));
          // Clicked, not checked: the choice shows what the server holds, so it changes once the server has answered.
          await guest.getByLabel(accountWords.onlyMe, { exact: true }).click();
          await until("only cleo to rename her", async () => {
            const family = await familyOf(asCleo);
            return family.members.find((one) => one.member_id === mine.me)?.rename_self === true ? true : undefined;
          });
          report.exercised("cleo chose her face after joining: linked, picture loaded, and only she may rename her");
          await quiet(guest);
          // The question's faces still loading when she answers are cancelled as it closes: by design.
          guest.expectClean([...designed, { path: /^\/t\/[0-9A-Z]+\/face$/, status: "aborted" }]);
          await guest.close();
        },
      ],
    ]);
  } finally {
    await browser.close();
    await server.stop();
  }
}
