// The Duplicates page in a real browser: turned on from the page, one group settled with each choice and taken back, each
// button for many groups, two photos beside each other, the administrator's page and a phone's width. The photos are made
// by the `similar_photos` example: six groups of copies. Search is not set up, so what needs it is not tried.
import { cpSync, mkdtempSync } from "node:fs";
import { join } from "node:path";
import type { Locator } from "playwright-core";
import {
  asset as assetShape,
  mismatch,
  similarKept,
  similarPage,
  similarSettings,
  similarState,
  trashPage,
  type Shape,
  type SimilarGroup,
  type SimilarKept,
  type SimilarPage,
  type SimilarSettings,
  type SimilarState,
} from "../../src/api/shapes.ts";
import { common } from "../../src/i18n/en/common.ts";
import { organise as organiseWords } from "../../src/i18n/en/organise.ts";
import { similar as words } from "../../src/i18n/en/similar.ts";
import type { Opened, RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { makeSimilar } from "../server.ts";
import {
  browse,
  client,
  type Client,
  type Ctx,
  PASSWORD,
  pageOf,
  quiet,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  succeeded,
  toAdministration,
  ulid,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const WHO = "Anna";
const SLUG = "family";
const GROUPS = 6;
/** A debug build takes about a minute to look at the photos. */
const LOOKING = 300000;

// ---- the data -----------------------------------------------------------------

const imported = new Map<string, string>();
const looked = new Map<string, string>();

function copyOf(ctx: Ctx, master: string): string {
  const copy = mkdtempSync(join(ctx.dir, "similar-copy-"));
  cpSync(master, copy, { recursive: true });
  return copy;
}

/** A new copy of the photos as they were imported: no account, nothing looked at. */
function freshPhotos(ctx: Ctx): string {
  let master = imported.get(ctx.dir);
  if (master === undefined) {
    master = makeSimilar(ctx.dir, ctx.options.bin);
    imported.set(ctx.dir, master);
  }
  return copyOf(ctx, master);
}

async function read<T>(api: Client, path: string, shape: Shape): Promise<T> {
  const answer = succeeded(await api.get(path), path);
  const wrong = mismatch(shape, answer);
  if (wrong !== null) throw new Error(`${path} is not as the page expects it: ${wrong}`);
  return answer as T;
}

const groupsOf = (api: Client) => read<SimilarPage>(api, `/api/v1/libraries/${SLUG}/similar?kind=copies&limit=200`, similarPage);

async function lookedAt(api: Client): Promise<void> {
  await until(
    "every photo to have been looked at",
    async () => ((await read<SimilarState>(api, `/api/v1/libraries/${SLUG}/similar/state`, similarState)).state === "done" ? true : undefined),
    LOOKING,
    250,
  );
}

/** A copy of a data directory with an administrator, `anna`, and every photo looked at. */
export async function lookedData(ctx: Ctx): Promise<string> {
  let master = looked.get(ctx.dir);
  if (master === undefined) {
    master = freshPhotos(ctx);
    const server = await serve(ctx, master);
    try {
      const anna = await setUpAdministrator(server.url, "anna", WHO);
      succeeded(await anna.post("/api/admin/similar", { on: true, speed: "full" }), "turn on");
      await lookedAt(anna);
    } finally {
      await server.stop();
    }
    looked.set(ctx.dir, master);
  }
  return copyOf(ctx, master);
}

/** `anna`, logged in on a server of a copy. */
export async function annaOf(origin: string): Promise<Client> {
  const api = client(origin);
  succeeded(await api.post("/api/v1/session", { login: "anna", password: PASSWORD }), "login");
  return api;
}

// ---- what the API says ----------------------------------------------------------

type Rule = "recommended" | "largest" | "smallest" | "best" | "raw" | "all";

const nameOf = (group: SimilarGroup, id: string) => group.photos.find((photo) => photo.asset_id === id)?.name ?? "";

function groupNamed(page: SimilarPage, name: string): SimilarGroup {
  const found = page.groups.find((group) => group.photos.some((photo) => photo.name === name));
  if (found === undefined) throw new Error(`no group holds ${name}`);
  return found;
}

function matches(group: SimilarGroup, a: string, b: string): boolean {
  return group.photos.some((photo) => (photo.asset_id === a && photo.matches?.some((one) => one.asset_id === b)) || (photo.asset_id === b && photo.matches?.some((one) => one.asset_id === a)));
}

/** What a rule does with a group, read from the group alone: null where the rule is not for it. */
function outcome(group: SimilarGroup, rule: Rule): { keep: string[]; trash: string[]; stay: string[] } | null {
  const ids = group.photos.map((photo) => photo.asset_id);
  const keep =
    rule === "all" ? ids : rule === "raw" ? group.photos.filter((photo) => photo.mime === "image/x-adobe-dng").map((photo) => photo.asset_id) : [group.choices[rule]];
  if (keep.length === 0) return null;
  const trash = ids.filter((id) => !keep.includes(id) && keep.some((kept) => matches(group, kept, id)));
  return { keep, trash, stay: ids.filter((id) => !keep.includes(id) && !trash.includes(id)) };
}

/** What one button for all groups would do, and what it leaves out until the less certain ones are ticked. */
function planOf(page: SimilarPage, rule: Rule, ticked: boolean) {
  const plan = { groups: 0, trash: [] as string[], bytes: 0, stay: 0, leftOut: 0, withoutRaw: 0, sameSecond: 0, rawPair: 0, taken: [] as SimilarGroup[] };
  for (const group of page.groups) {
    const done = outcome(group, rule);
    if (done === null) {
      plan.withoutRaw += 1;
      continue;
    }
    if (done.trash.length === 0 && rule !== "all") continue;
    const asked = group.less_certain.filter((kind) => !(kind === "raw_pair" && rule === "raw"));
    if (asked.includes("same_second")) plan.sameSecond += 1;
    if (asked.includes("raw_pair")) plan.rawPair += 1;
    if (asked.length > 0 && !ticked) {
      plan.leftOut += 1;
      continue;
    }
    plan.groups += 1;
    plan.taken.push(group);
    plan.trash.push(...done.trash);
    plan.stay += done.stay.length;
    plan.bytes += group.photos.filter((photo) => done.trash.includes(photo.asset_id)).reduce((sum, photo) => sum + photo.bytes, 0);
  }
  return plan;
}

/** A size as the page writes one of a megabyte or more and under a gigabyte. */
const megabytes = (bytes: number) => new Intl.NumberFormat("en-GB", { style: "unit", unit: "megabyte", unitDisplay: "short", maximumFractionDigits: 1 }).format(bytes / 1e6);

async function trashOf(api: Client): Promise<string[]> {
  return (await read<{ items: { id: string }[] }>(api, `/api/v1/libraries/${SLUG}/trash?limit=240`, trashPage)).items.map((item) => item.id).sort();
}

async function expectTrash(api: Client, ids: readonly string[]): Promise<void> {
  const wanted = [...ids].sort().join(" ");
  let seen = "";
  try {
    await until("the trash to hold them", async () => {
      seen = (await trashOf(api)).join(" ");
      return seen === wanted ? true : undefined;
    });
  } catch {
    throw new Error(`the trash holds [${seen}], not [${wanted}]`);
  }
}

async function albumsOf(api: Client, id: string): Promise<string[]> {
  return (await read<{ albums: string[] }>(api, `/api/v1/assets/${id}`, assetShape)).albums;
}

/** A new album with this one photo in it; its id. */
async function albumWith(api: Client, title: string, assetId: string): Promise<string> {
  const album = ulid();
  const op = async (name: string, args: Record<string, unknown>) => succeeded(await api.post(`/api/v1/libraries/${SLUG}/ops`, { op_id: ulid(), op: name, args }), name);
  await op("album.create", { album_id: album, title });
  await op("album.add", { album_id: album, assets: [assetId] });
  return album;
}

// ---- the page -------------------------------------------------------------------

const sections = (page: RecordingPage) => page.locator("main section[data-group]");

const lookAt = (name: string) => say(words.lookLarge, { name });

const groupWith = (page: RecordingPage, name: string): Locator => sections(page).filter({ has: page.getByRole("button", { name: lookAt(name), exact: true }) });

/** The line that says how far the looking is, in its bold words. */
const stateLine = (page: RecordingPage, text: string) => page.locator("main p").getByText(text, { exact: true });

async function expectSections(page: RecordingPage, count: number): Promise<void> {
  let seen = -1;
  try {
    await until("the groups", async () => {
      seen = await sections(page).count();
      return seen === count ? true : undefined;
    });
  } catch {
    throw new Error(`the page lists ${seen} groups, not ${count}`);
  }
}

async function onDuplicates(browser: Opened, origin: string, api: Client, name: string, width = 1280): Promise<RecordingPage> {
  const page = await pageOf(browser, origin, name, { viewport: { width, height: 900 } });
  await withSessionOf(page, origin, api);
  await page.goto(`${origin}/duplicates/${SLUG}`);
  await sections(page).first().waitFor();
  await quiet(page);
  return page;
}

/** What the group's cards say happens to each photo, against what the rule does. */
async function expectFates(section: Locator, group: SimilarGroup, done: { keep: string[]; trash: string[]; stay: string[] }): Promise<void> {
  for (const [fate, ids] of Object.entries(done)) {
    for (const id of ids) {
      const name = nameOf(group, id);
      const card = section.locator("li[data-fate]").filter({ has: section.page().getByRole("button", { name: lookAt(name), exact: true }) });
      const word = { keep: "keep", trash: "trash", stay: "stay" }[fate];
      await until(`${name} to be shown as ${String(word)}`, async () => ((await card.getAttribute("data-fate")) === word ? true : undefined));
    }
  }
}

const dismiss = async (page: RecordingPage) => {
  await page.getByRole("button", { name: organiseWords.dismiss, exact: true }).click();
};

const undo = async (page: RecordingPage, said: string) => {
  await page.getByRole("button", { name: words.undo, exact: true }).click();
  await page.getByText(said, { exact: true }).waitFor({ timeout: 60000 });
};

// ---- the scenarios --------------------------------------------------------------

export async function duplicates(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  /** A server on a looked-at copy, `anna`, and what she is listed. */
  const onLooked = async (step: (origin: string, anna: Client, listed: SimilarPage) => Promise<void>) => {
    const server = await serve(ctx, await lookedData(ctx));
    try {
      const anna = await annaOf(server.url);
      await lookedAt(anna);
      const listed = await until("the six groups", async () => {
        const page = await groupsOf(anna);
        return page.total === GROUPS ? page : undefined;
      });
      await step(server.url, anna, listed);
    } finally {
      await server.stop();
    }
  };
  try {
    // Before the scenarios: a failed one ends the walk here.
    report.note("NOT TESTED  similar shots and cropped, bordered or turned copies: they need search, which this walk does not set up");
    await scenarios(report, [
      [
        "Duplicates: off, the page asks, and turned on the groups come without a reload",
        async () => {
          const server = await serve(ctx, freshPhotos(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, duplicates off");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await waitForAccount(page, WHO);
            await page.goto(`${server.url}/duplicates/${SLUG}`);
            await page.getByRole("heading", { name: words.askTitle, exact: true }).waitFor();
            if ((await read<SimilarSettings>(anna, "/api/admin/similar", similarSettings)).asked) throw new Error("the question counts as answered before it is");
            await page.getByRole("radio", { name: new RegExp(`^${words.speedFull}`) }).check();
            await page.evaluate(() => {
              (window as unknown as { __stayed: boolean }).__stayed = true;
            });
            await page.getByRole("button", { name: words.turnOn, exact: true }).click();
            await stateLine(page, words.upToDate).waitFor({ timeout: LOOKING });
            await lookedAt(anna);
            await sections(page).first().waitFor();
            await quiet(page);
            const shown = await sections(page).count();
            const subtitle = (await page.locator("[data-toolbar] h1 ~ *").allInnerTexts()).join(" ");
            if (!(await page.evaluate(() => (window as unknown as { __stayed?: boolean }).__stayed === true))) throw new Error("the page was loaded again");
            const total = (await groupsOf(anna)).total;
            if (total !== GROUPS) throw new Error(`the API lists ${total} groups, not ${GROUPS}`);
            await page.reload();
            await stateLine(page, words.upToDate).waitFor();
            await expectSections(page, GROUPS);
            await page.getByText(new RegExp(`^${say(words.groups, { count: GROUPS })}`)).waitFor();
            report.exercised("off, the page asked; turned on there it came to Up to date, and after a reload the page listed the six groups");
            // What a reload shows must have been there without one.
            if (shown !== total) throw new Error(`without a reload the page said "${words.upToDate}" and listed ${shown} of ${total} groups (under the title: "${subtitle}")`);
            page.expectClean();
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Duplicates: one group with each of the four choices, merged and not, undone, kept whole and cleared",
        () =>
          onLooked(async (origin, anna, listed) => {
            const page = await onDuplicates(browser, origin, anna, "one group");
            await expectSections(page, GROUPS);
            const beach = groupNamed(listed, "beach.jpg");
            const section = groupWith(page, "beach.jpg");
            const radios = [
              ["largest", words.ruleLargest],
              ["smallest", words.ruleSmallest],
              ["best", words.ruleBest],
              ["recommended", words.ruleRecommended],
            ] as const;
            for (const [rule, label] of radios) {
              await section.getByRole("radio", { name: label, exact: true }).check();
              await expectFates(section, beach, outcome(beach, rule)!);
            }
            report.exercised(
              `the four choices each showed what they keep of one group: ${radios.map(([rule]) => `${rule} ${nameOf(beach, beach.choices[rule])}`).join(", ")}`,
            );

            // Merged: what goes to the trash was in an album, and the kept photo is then in it.
            const done = outcome(beach, "recommended")!;
            const kept = done.keep[0]!;
            const album = await albumWith(anna, "Beach", done.trash[0]!);
            await section.getByRole("button", { name: say(words.moveN, { count: done.trash.length }), exact: true }).click();
            await expectTrash(anna, done.trash);
            await until("the kept photo to be in the album", async () => ((await albumsOf(anna, kept)).includes(album) ? true : undefined));
            await expectSections(page, GROUPS - 1);
            await undo(page, words.undoneMerged);
            await expectTrash(anna, []);
            await expectSections(page, GROUPS);
            if (!(await albumsOf(anna, kept)).includes(album)) throw new Error("Undo took back what the kept photo gained, which it leaves");
            await dismiss(page);
            report.exercised("merging put the kept photo into the trashed one's album; Undo brought the photos back and left the album");

            const forest = groupNamed(listed, "forest.jpg");
            const other = outcome(forest, "recommended")!;
            const second = await albumWith(anna, "Forest", other.trash[0]!);
            await quiet(page);
            const forestSection = groupWith(page, "forest.jpg");
            await forestSection.getByRole("checkbox", { name: words.merge, exact: true }).uncheck();
            await forestSection.getByRole("button", { name: say(words.moveN, { count: other.trash.length }), exact: true }).click();
            await expectTrash(anna, other.trash);
            if ((await albumsOf(anna, other.keep[0]!)).includes(second)) throw new Error("without Merge the kept photo was put into the album");
            await undo(page, words.undone);
            await expectTrash(anna, []);
            await expectSections(page, GROUPS);
            await dismiss(page);
            report.exercised("without Merge the kept photo stayed out of the album, and Undo put everything back");

            await groupWith(page, "harbour.jpg").getByRole("button", { name: words.keepAll, exact: true }).click();
            await expectSections(page, GROUPS - 1);
            await expectTrash(anna, []);
            await page.getByRole("button", { name: words.more, exact: true }).click();
            await page.getByRole("menuitem", { name: words.keptGroups, exact: true }).click();
            const clear = page.getByRole("button", { name: say(words.clearNamed, { count: 3 }), exact: true });
            await clear.waitFor();
            const keptList = await read<SimilarKept>(anna, `/api/v1/libraries/${SLUG}/similar/kept`, similarKept);
            if (keptList.total !== 1) throw new Error(`the API lists ${keptList.total} kept groups, not 1`);
            await clear.click();
            await page.getByText(say(words.cleared, { count: 1 }), { exact: true }).waitFor();
            await page.getByText(words.keptNone, { exact: true }).waitFor();
            await page.getByRole("main").getByRole("link", { name: words.title, exact: true }).click();
            await expectSections(page, GROUPS);
            report.exercised("Keep all photos took the group away, the page of kept groups had it, and Clear brought it back");
            page.expectClean();
          }),
      ],
      [
        "Duplicates: each button for many groups says what the API's list gives, does it, and is undone",
        () =>
          onLooked(async (origin, anna) => {
            const page = await onDuplicates(browser, origin, anna, "many groups");
            await expectSections(page, GROUPS);
            const buttons = [
              ["recommended", words.keepRecommended, words.askRecommended, true],
              ["largest", words.keepLargest, words.askLargest, true],
              ["smallest", words.keepSmallest, words.askSmallest, true],
              ["best", words.keepBest, words.askBest, false],
              ["raw", words.keepRaw, words.askRaw, true],
              ["all", words.keepAll, words.askAll, true],
            ] as const;
            for (const [rule, button, title, include] of buttons) {
              const listed = await until("the six groups again", async () => {
                const now = await groupsOf(anna);
                return now.total === GROUPS ? now : undefined;
              });
              const where = say(words.inAll, { count: GROUPS });
              const press = page.getByRole("button", { name: say(words.actsIn, { act: button, where }), exact: true });
              const dialog = page.getByRole("dialog");
              const without = planOf(listed, rule, false);
              const withThem = planOf(listed, rule, true);
              const goes = (plan: typeof without) => say(words.goes, { count: plan.trash.length, size: megabytes(plan.bytes) });
              const move = (plan: typeof without) => (rule === "all" ? words.keepAll : say(words.move, { count: plan.trash.length }));
              const expectNumbers = async (plan: typeof without) => {
                await page.getByRole("dialog", { name: say(title, { count: plan.groups }), exact: true }).waitFor();
                await dialog.getByRole("button", { name: move(plan), exact: true }).waitFor();
                if (rule === "all") return;
                await dialog.getByText(goes(plan)).waitFor();
                if (plan.stay > 0) await dialog.getByText(say(words.manyStay, { count: plan.stay }), { exact: true }).waitFor();
                if (rule === "raw" && plan.withoutRaw > 0) await dialog.getByText(say(words.manyNoRaw, { count: plan.withoutRaw }), { exact: true }).waitFor();
              };
              const boxes: string[] = [];
              if (without.sameSecond > 0) boxes.push(say(words.askSameSecond, { count: without.sameSecond }));
              if (without.rawPair > 0) boxes.push(say(words.askRawPair, { count: without.rawPair }));
              const tick = async () => {
                for (const box of boxes) await dialog.getByRole("checkbox", { name: new RegExp(`^${box}`) }).check();
              };

              await press.click();
              await expectNumbers(without);
              if (without.leftOut > 0) await dialog.getByText(say(words.leftOut, { count: without.leftOut }), { exact: true }).waitFor();
              if (boxes.length > 0) {
                await tick();
                await expectNumbers(withThem);
              }
              await dialog.getByRole("button", { name: common.cancel, exact: true }).click();
              await dialog.waitFor({ state: "detached" });
              await expectTrash(anna, []);
              if ((await groupsOf(anna)).total !== GROUPS) throw new Error(`Cancel of "${button}" changed the list`);

              const plan = include ? withThem : without;
              await press.click();
              await expectNumbers(without);
              if (include) await tick();
              await expectNumbers(plan);
              // Without Merge, so that Undo leaves the library as it was for the next button.
              if (rule !== "all") await dialog.getByRole("switch", { name: words.merge, exact: true }).uncheck();
              await dialog.getByRole("button", { name: move(plan), exact: true }).click();
              const said =
                rule === "all"
                  ? say(words.allKept, { count: plan.groups })
                  : `${say(words.settled, { count: plan.groups })} ${say(words.movedToTrash, { count: plan.trash.length })}`;
              await page.getByText(said, { exact: true }).waitFor({ timeout: 60000 });
              await expectTrash(anna, plan.trash);
              if (!include) {
                const left = await until("the groups left", async () => {
                  const now = await groupsOf(anna);
                  return now.total === GROUPS - plan.groups ? now : undefined;
                });
                if (plan.taken.some((group) => left.groups.some((one) => one.id === group.id))) throw new Error(`"${button}" left a group it took`);
                if (without.leftOut === 0 || left.groups.length < without.leftOut) throw new Error("no less certain group was left out");
              }
              await undo(page, words.undone);
              await expectTrash(anna, []);
              await expectSections(page, GROUPS);
              await dismiss(page);
              await quiet(page);
              report.exercised(
                `"${button}": ${without.groups} group(s) and ${without.leftOut} left out, ${withThem.groups} with the less certain ticked, ${plan.trash.length} to the trash, run ${include ? "with them" : "without them"} and undone`,
              );
            }
            page.expectClean();
          }),
      ],
      [
        "Duplicates: Compare zooms to the full size and keeps the other photo, and the keys alone settle a group",
        () =>
          onLooked(async (origin, anna, listed) => {
            const page = await onDuplicates(browser, origin, anna, "compare");
            await expectSections(page, GROUPS);
            const beach = groupNamed(listed, "beach.jpg");
            const small = beach.photos.find((photo) => photo.name === "beach-small.jpg")!;
            const kept = beach.photos.find((photo) => photo.asset_id === beach.choices.recommended)!;
            await groupWith(page, "beach.jpg").getByRole("button", { name: lookAt("beach-small.jpg"), exact: true }).click();
            const dialog = page.getByRole("dialog", { name: words.compareTwo, exact: true });
            await dialog.getByRole("button", { name: words.fullSize, exact: true }).click();
            for (const [side, photo] of [
              [words.left, kept],
              [words.right, small],
            ] as const) {
              const full = dialog.getByRole("figure", { name: side, exact: true }).locator("img[data-full]");
              await until(`the full size of ${photo.name ?? ""}`, async () =>
                (await full.count()) === 1 && (await full.evaluate((img: HTMLImageElement) => (img.complete ? img.naturalWidth : 0))) === photo.width ? true : undefined,
              );
            }
            await dialog.getByRole("figure", { name: words.right, exact: true }).getByRole("button", { name: words.keepThis, exact: true }).click();
            await dialog.getByRole("figure", { name: words.right, exact: true }).getByRole("button", { name: words.keepingThis, exact: true }).waitFor();
            await dialog.getByRole("button", { name: common.close, exact: true }).click();
            await dialog.waitFor({ state: "detached" });
            await expectFates(groupWith(page, "beach.jpg"), beach, { keep: [small.asset_id], trash: beach.photos.map((p) => p.asset_id).filter((id) => id !== small.asset_id), stay: [] });
            report.exercised("Compare showed both originals at their full size, and the other photo was chosen to be kept there");

            const forest = groupNamed(listed, "forest.jpg");
            const other = forest.photos.find((photo) => photo.asset_id !== forest.choices.recommended)!;
            const tabTo = async (name: string, within: string) => {
              for (let press = 0; press < 80; press++) {
                await page.keyboard.press("Tab");
                const there = await page.evaluate(
                  ({ name, within }) => {
                    const active = document.activeElement;
                    const text = (active?.getAttribute("aria-label") ?? active?.textContent ?? "").trim();
                    return text === name && active?.closest("section")?.querySelector(`[aria-label="${within}"]`) != null;
                  },
                  { name, within },
                );
                if (there) return;
              }
              throw new Error(`Tab did not reach "${name}"`);
            };
            await page.reload();
            await expectSections(page, GROUPS);
            await quiet(page);
            await tabTo(lookAt(other.name ?? ""), lookAt(other.name ?? ""));
            await page.keyboard.press("Enter");
            await dialog.waitFor();
            await page.keyboard.press("k");
            await dialog.getByRole("figure", { name: words.right, exact: true }).getByRole("button", { name: words.keepingThis, exact: true }).waitFor();
            await page.keyboard.press("Escape");
            await dialog.waitFor({ state: "detached" });
            const trash = forest.photos.map((photo) => photo.asset_id).filter((id) => id !== other.asset_id);
            await tabTo(say(words.moveN, { count: trash.length }), lookAt(other.name ?? ""));
            await page.keyboard.press("Enter");
            await expectTrash(anna, trash);
            await expectSections(page, GROUPS - 1);
            report.exercised("with the keys alone a photo was looked at large, chosen, and its group settled");
            page.expectClean();
          }),
      ],
      [
        "Duplicates: Administration changes the speed, and a library says how it stands",
        () =>
          onLooked(async (origin, anna) => {
            const page = await pageOf(browser, origin, "the administrator, duplicates settings");
            await withSessionOf(page, origin, anna);
            await page.goto(`${origin}/`);
            await waitForAccount(page, WHO);
            await toAdministration(page, words.title);
            const speed = page.getByRole("radiogroup", { name: words.speed, exact: true });
            for (const [value, label] of [
              ["paused", words.speedPaused],
              ["full", words.speedFull],
            ] as const) {
              // Not `check`: the page shows the choice a moment after the press, when the request is on its way.
              await speed.getByRole("radio", { name: label, exact: true }).click();
              await until(`the speed to be ${value}`, async () => ((await read<SimilarSettings>(anna, "/api/admin/similar", similarSettings)).speed === value ? true : undefined));
              await quiet(page);
              if (!(await speed.getByRole("radio", { name: label, exact: true }).isChecked())) throw new Error(`${label} is not the chosen speed`);
            }
            // With nothing left to look at, a paused library is up to date like any other.
            await stateLine(page, words.upToDate).waitFor();
            await page.getByRole("link", { name: say(words.foundCopies, { count: GROUPS }), exact: true }).waitFor();
            report.exercised(`the speed went to Paused and back to Full, and the library said "${words.upToDate}" with ${GROUPS} duplicates`);
            page.expectClean();
          }),
      ],
      [
        "Duplicates: on a phone nothing is wider than the screen, the buttons are one menu, and the row is under More",
        () =>
          onLooked(async (origin, anna) => {
            const page = await onDuplicates(browser, origin, anna, "a phone", 375);
            await expectSections(page, GROUPS);
            const notWider = async (what: string) => {
              const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
              if (over > 0) throw new Error(`${what} is ${over} px wider than the screen`);
            };
            await notWider("the Duplicates page");
            const where = say(words.inAll, { count: GROUPS });
            const named = say(words.actsIn, { act: words.keepRecommended, where });
            if (await page.getByRole("button", { name: named, exact: true }).isVisible()) throw new Error("the buttons stand side by side on a phone");
            await page.getByRole("button", { name: where, exact: true }).click();
            const item = page.getByRole("menuitem", { name: named, exact: true });
            await item.waitFor();
            await notWider("the menu of the buttons");
            await item.click();
            await page.getByRole("dialog").getByRole("button", { name: common.cancel, exact: true }).click();
            await page.goto(`${origin}/more`);
            await page.getByRole("main").getByRole("link", { name: new RegExp(`^${words.title}`) }).click();
            await expectSections(page, GROUPS);
            report.exercised("at 375 px the page was no wider than the screen, the buttons were one menu, and More led to it");
            page.expectClean();
          }),
      ],
    ]);
  } finally {
    await browser.close();
  }
}
