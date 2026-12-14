// Collecting photos with a link, in a real browser: a writer makes the link, a guest with no session adds photos through it,
// the writer lets one in and leaves one out, a switched-off link refuses the next file, and no address holds the token.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { collect as words } from "../../src/i18n/en/collect.ts";
import { collections as collectionWords } from "../../src/i18n/en/collections.ts";
import { guest as guestWords } from "../../src/i18n/en/guest.ts";
import { invite as inviteWords } from "../../src/i18n/en/invite.ts";
import type { Report } from "../report.ts";
import { freePort } from "../server.ts";
import {
  browse,
  byDesign,
  type Ctx,
  freshData,
  itemNamed,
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

const SLUG = "family";
const GUEST = "Rose";

/** A photo no library has: the sample with a later capture time written over its own (the same length), one date for each. */
function photo(ctx: Ctx, name: string, date: string): string {
  const bytes = Buffer.from(readFileSync(join(ctx.dir, "samples", SLUG, "big", "wide.jpg")));
  const old = Buffer.from("2025:03:01 12:00:00");
  let at = bytes.indexOf(old);
  if (at < 0) throw new Error("the sample has no capture time to change");
  while (at >= 0) {
    Buffer.from(date).copy(bytes, at);
    at = bytes.indexOf(old, at + 1);
  }
  const folder = join(ctx.dir, "guest-files");
  mkdirSync(folder, { recursive: true });
  const path = join(folder, name);
  writeFileSync(path, bytes);
  return path;
}

/** The walk on a server with one address. */
export const collect = (report: Report, ctx: Ctx): Promise<void> => walk(report, ctx, false);

/** The same walk on a server with a share address of its own, where the guests' page and their requests go. */
export const collectShare = (report: Report, ctx: Ctx): Promise<void> => walk(report, ctx, true);

async function walk(report: Report, ctx: Ctx, shared: boolean): Promise<void> {
  const browser = await browse(ctx);
  try {
    const port = shared ? await freePort() : 0;
    const shareOrigin = `http://127.0.0.1:${port}`;
    const server = await serve(ctx, freshData(ctx), shared ? ["--share-listen", `127.0.0.1:${port}`, "--share-origin", shareOrigin] : []);
    try {
      const designed = await byDesign(ctx);
      const anna = await setUpAdministrator(server.url);
      const album = ulid();
      const first = await itemNamed(anna, SLUG, "wide.jpg");
      succeeded(await anna.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "album.create", args: { album_id: album, title: "Party" } }), "album.create");
      succeeded(await anna.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: "album.add", args: { album_id: album, assets: [first.item.id] } }), "album.add");
      const inAlbum = async (): Promise<number> =>
        ((succeeded(await anna.get(`/api/v1/libraries/${SLUG}/assets?album=${album}&limit=240`), "the album") as { items: unknown[] }).items).length;

      const writer = await pageOf(browser, server.url, "the writer");
      await withSessionOf(writer, server.url, anna);
      const guest = await pageOf(browser, shared ? shareOrigin : server.url, "the guest, no session");
      const asked: string[] = [];
      guest.on("request", (request) => asked.push(request.url()));
      let token = "";
      const picker = () => guest.getByLabel(guestWords.choose, { exact: true });
      const shareDialog = () => writer.getByRole("dialog", { name: collectionWords.shareAlbum });

      await scenarios(report, [
        [
          "A writer makes a link and a guest adds two photos",
          async () => {
            await writer.goto(`${server.url}/albums/${SLUG}/${album}`);
            await waitForAccount(writer, "Anna");
            await writer.getByRole("button", { name: collectionWords.share, exact: true }).click();
            const dialog = shareDialog();
            await dialog.getByRole("heading", { name: words.title }).waitFor();
            await dialog.getByRole("button", { name: words.make }).click();
            const address = await dialog.getByLabel(inviteWords.linkLabel, { exact: true }).inputValue();
            token = address.split("#")[1] ?? "";
            if (token === "" || !address.includes("/c#")) throw new Error(`the link is not a guests' address: ${address}`);
            if (shared && !address.startsWith(`${shareOrigin}/c#`)) throw new Error(`the link does not name the share origin ${shareOrigin}: ${address}`);
            if (shared && (await fetch(`${server.url}/c`)).status !== 404) throw new Error("the main address does not hide /c");

            await guest.goto(address);
            await guest.getByLabel(guestWords.name, { exact: true }).fill(GUEST);
            await guest.getByRole("button", { name: guestWords.continue }).click();
            await picker().waitFor({ state: "attached", timeout: 5000 })
            await picker().setInputFiles([photo(ctx, "rose-1.jpg", "2025:04:01 12:00:00"), photo(ctx, "rose-2.jpg", "2025:04:02 12:00:00")]);
            const list = guest.getByRole("list", { name: guestWords.files });
            for (const name of ["rose-1.jpg", "rose-2.jpg"]) {
              await list.getByRole("listitem").filter({ hasText: name }).getByText(guestWords.sentWaiting, { exact: true }).waitFor();
            }
            await until("both photos listed under what the guest added", async () => ((await guest.getByRole("img", { name: guestWords.photo }).count()) === 2 ? true : undefined));
            await guest.getByRole("heading", { name: guestWords.mine }).waitFor();
            await quiet(guest);
          },
        ],
        [
          "The writer lets one in and leaves one out",
          async () => {
            await writer.goto(`${server.url}/albums/${SLUG}/${album}`);
            await writer.getByText(say(words.waitingCount, { count: 2 })).waitFor();
            await writer.getByText(say(words.waitingFrom, { count: 2, name: GUEST })).waitFor();
            await writer.getByRole("button", { name: words.look, exact: true }).click();
            await writer.getByLabel(say(words.photoFrom, { n: 1, name: GUEST }), { exact: true }).check();
            await writer.getByRole("button", { name: words.addChosen }).click();
            await writer.getByText(say(words.waitingFrom, { count: 1, name: GUEST })).waitFor();
            await writer.getByLabel(say(words.photoFrom, { n: 1, name: GUEST }), { exact: true }).check();
            await writer.getByRole("button", { name: words.leaveOutChosen }).click();
            const asking = writer.getByRole("group", { name: words.leaveOut });
            await asking.getByText(say(words.leaveOutAsk, { count: 1 })).waitFor();
            await asking.getByRole("button", { name: words.leaveOut, exact: true }).click();
            await until("nothing to wait", async () => ((await writer.getByText(words.addAll, { exact: true }).count()) === 0 ? true : undefined));
            await until("the album to have two photos", async () => ((await inAlbum()) === 2 ? true : undefined));
            await writer.getByText(say(collectionWords.items, { count: 2 })).first().waitFor();
            const trash = (succeeded(await anna.get(`/api/v1/libraries/${SLUG}/trash?limit=240`), "trash") as { items: { id: string }[] }).items;
            if (trash.length !== 1) throw new Error(`${trash.length} photos are in the trash, not one`);
            await quiet(writer);
          },
        ],
        [
          "A link switched off refuses the guest's next file",
          async () => {
            await writer.getByRole("button", { name: collectionWords.share, exact: true }).click();
            const dialog = shareDialog();
            const switched = dialog.getByRole("switch", { name: words.switch });
            await switched.waitFor();
            await switched.click();
            await until("the link to be off", async () => ((await switched.getAttribute("aria-checked")) === "false" ? true : undefined));
            await quiet(writer);

            await picker().setInputFiles(photo(ctx, "rose-3.jpg", "2025:04:03 12:00:00"));
            await guest.getByRole("heading", { name: guestWords.offTitle }).waitFor();
            if ((await inAlbum()) !== 2) throw new Error("the album took the photo of a link that is off");
          },
        ],
        [
          "No request address contained the token",
          async () => {
            if (token === "") throw new Error("no token was read from the link");
            if (asked.length === 0) throw new Error("no request of the guest was recorded");
            const found = asked.filter((url) => url.includes(token));
            if (found.length > 0) throw new Error(`a request carried the token in its address: ${found.join(", ")}`);
            if (shared) {
              const elsewhere = asked.filter((url) => !/^(data|blob|about):/.test(url) && new URL(url).origin !== shareOrigin);
              if (elsewhere.length > 0) throw new Error(`the guest asked somewhere other than the share address: ${elsewhere.join(", ")}`);
            }
            if (guest.url().includes(token)) throw new Error(`the address holds the token: ${guest.url()}`);
          },
        ],
      ]);
      // An album with no link yet: the page asks and 404 is the answer that says so.
      writer.expectClean([...designed, { path: /^\/api\/v1\/albums\/[^/]+\/collect$/, status: 404 }]);
      // The file sent after the link was switched off: 403 link_off is the answer that says so.
      guest.expectClean([...designed, { path: /^\/c\/uploads$/, status: 403 }]);
    } finally {
      await server.stop();
    }
  } finally {
    await browser.close();
  }
}
