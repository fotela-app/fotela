// Administration: a library created, a folder watched and no longer watched, a
// verify followed until it ends, and the server moved to another port with the page following it there to keep it.
import { mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";
import type { Jobs } from "../../src/api/shapes.ts";
import { admin as adminWords } from "../../src/i18n/en/admin.ts";
import { backup as backupWords } from "../../src/i18n/en/backup.ts";
import { common } from "../../src/i18n/en/common.ts";
import { jobs as jobsWords } from "../../src/i18n/en/jobs.ts";
import { libraries as librariesWords } from "../../src/i18n/en/libraries.ts";
import { login as loginWords } from "../../src/i18n/en/login.ts";
import { maintenance as maintenanceWords } from "../../src/i18n/en/maintenance.ts";
import { moving as movingWords } from "../../src/i18n/en/moving.ts";
import { server as serverWords } from "../../src/i18n/en/server.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import { viewer as viewerWords } from "../../src/i18n/en/viewer.ts";
import { watched as watchedWords } from "../../src/i18n/en/watched.ts";
import type { RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { freePort, madeUpTakeout } from "../server.ts";
import {
  addMember,
  browse,
  byDesign,
  type Client,
  client,
  type Ctx,
  fotela,
  freshData,
  logIn,
  pageOf,
  PASSWORD,
  quiet,
  say,
  scenarios,
  serve,
  serveSaved,
  setUpAdministrator,
  succeeded,
  toAdministration,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const WHO = "Anna";

/** From the front page to one of the pages of administration. */
async function reach(page: RecordingPage, origin: string, section: string, title = section): Promise<void> {
  await page.goto(`${origin}/`);
  await waitForAccount(page, WHO);
  await toAdministration(page, section);
  await page.getByRole("heading", { name: title, level: 1, exact: true }).waitFor();
}

/** Counts the page's reads of one path of the server. */
function countReads(page: RecordingPage, path: string): () => number {
  let count = 0;
  page.on("request", (request) => {
    if (request.method() === "GET" && new URL(request.url()).pathname === path) count += 1;
  });
  return () => count;
}

/** Whether a new connection to the port is refused: nothing listens there any more. */
function refused(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = connect(port, "127.0.0.1");
    socket.once("connect", () => {
      socket.destroy();
      resolve(false);
    });
    socket.once("error", () => resolve(true));
  });
}

/** Waits until no job runs and the last of `kind` has ended; its answer. */
export async function jobEnded(api: Client, kind: keyof Jobs["last"]): Promise<Jobs> {
  return until(
    `the ${kind} to end`,
    async () => {
      const jobs = succeeded(await api.get("/api/admin/jobs"), "jobs") as Jobs;
      return jobs.running === undefined && jobs.last[kind] !== undefined ? jobs : undefined;
    },
    60000,
  );
}

export async function adminConsole(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    const designed = await byDesign(ctx);
    await scenarios(report, [
      [
        "An administrator creates a library in Administration → Libraries",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, libraries");
            await withSessionOf(page, server.url, anna);
            await reach(page, server.url, shellWords.libraries);
            await quiet(page);
            await page.getByRole("button", { name: librariesWords.create, exact: true }).click();
            const dialog = page.getByRole("dialog", { name: librariesWords.dialogTitle, exact: true });
            await dialog.getByLabel(librariesWords.slug, { exact: true }).fill("pets");
            await dialog.getByLabel(librariesWords.name, { exact: true }).fill("Pets");
            await dialog.getByRole("button", { name: librariesWords.save, exact: true }).click();
            await dialog.waitFor({ state: "detached" });
            await page.getByText(say(librariesWords.created, { name: "Pets" }), { exact: true }).waitFor();
            await page.getByRole("main").getByText("Pets", { exact: true }).waitFor();
            const listed = succeeded(await anna.get("/api/v1/libraries"), "libraries") as { libraries: { slug: string; name: string }[] };
            if (!listed.libraries.some((one) => one.slug === "pets" && one.name === "Pets")) throw new Error("the library created on the page is not listed by the server");
            report.exercised("a library was created through the page and the server lists it");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An old address leads to the page's new place, and a member finds nothing in administration",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, old addresses");
            await withSessionOf(page, server.url, anna);
            const moved: [string, string, string][] = [
              ["/settings/server", "/admin/address", adminWords.address],
              ["/settings/libraries", "/admin/libraries", shellWords.libraries],
              ["/settings/watched-folders", "/admin/imports", adminWords.imports],
              ["/settings/from-another-service", "/admin/imports", adminWords.imports],
              ["/settings/search", "/admin/search", shellWords.search],
              ["/settings/backup", "/admin/backup", shellWords.backup],
              ["/settings/maintenance", "/admin/maintenance", adminWords.checks],
              ["/settings/devices", "/settings/account", shellWords.yourAccount],
              ["/settings/accounts", "/family", shellWords.familyAndFriends],
            ];
            for (const [old, now, title] of moved) {
              await page.goto(`${server.url}${old}`);
              await page.getByRole("heading", { name: title, level: 1, exact: true }).waitFor();
              if (new URL(page.url()).pathname !== now) throw new Error(`${old} leads to ${page.url()}, not to ${now}`);
              await quiet(page);
            }
            page.expectClean(designed);
            await addMember(anna, "ben", "Ben", ["family"]);
            const ben = client(server.url);
            succeeded(await ben.post("/api/v1/session", { login: "ben", password: PASSWORD }), "ben's login");
            const member = await pageOf(browser, server.url, "a member at administration");
            await withSessionOf(member, server.url, ben);
            await member.goto(`${server.url}/`);
            await waitForAccount(member, "Ben");
            if ((await member.getByRole("link", { name: new RegExp(`^${adminWords.title}`) }).count()) > 0) throw new Error("a member is offered administration");
            for (const path of ["/admin", "/admin/backup", "/admin/libraries/family", "/admin/imports/last"]) {
              await quiet(member);
              await member.goto(`${server.url}${path}`);
              await member.getByText(common.notFound, { exact: true }).waitFor();
            }
            await quiet(member);
            member.expectClean(designed);
            report.exercised(`${moved.length} old addresses led to where the page is now, and a member found nothing at four of administration's`);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator watches a folder and then stops watching it, in Administration → Imports",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, watched folders");
            await withSessionOf(page, server.url, anna);
            await reach(page, server.url, adminWords.imports);
            await page.getByText(watchedWords.none, { exact: true }).waitFor();
            const folder = realpathSync(mkdtempSync(join(ctx.dir, "drop-")));
            await page.getByRole("button", { name: watchedWords.add, exact: true }).click();
            const dialog = page.getByRole("dialog", { name: watchedWords.dialogTitle, exact: true });
            await dialog.getByLabel(watchedWords.dir, { exact: true }).fill(folder);
            await dialog.getByLabel(jobsWords.yourPassword, { exact: true }).fill(PASSWORD);
            await dialog.getByRole("button", { name: watchedWords.save, exact: true }).click();
            await dialog.waitFor({ state: "detached" });
            // The watcher reads watch.json after the answer: the page reads the list again until it shows the folder.
            await page.getByRole("main").getByText(folder, { exact: true }).waitFor({ timeout: 15000 });
            await page.getByRole("main").getByText(watchedWords.keeps).waitFor();
            await page.getByRole("button", { name: watchedWords.edit, exact: true }).click();
            await page.getByRole("dialog", { name: watchedWords.editTitle, exact: true }).getByRole("button", { name: watchedWords.removeAsk, exact: true }).click();
            const asked = page.getByRole("dialog", { name: watchedWords.removeTitle, exact: true });
            await asked.getByRole("button", { name: watchedWords.remove, exact: true }).click();
            await asked.waitFor({ state: "detached" });
            await page.getByText(watchedWords.none, { exact: true }).waitFor({ timeout: 15000 });
            const left = succeeded(await anna.get("/api/watch"), "watch") as { folders: unknown[] };
            if (left.folders.length !== 0) throw new Error("the server still watches a folder the page stopped watching");
            report.exercised("a folder was watched through the page, shown once the watcher had it, and no longer watched");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator looks through a Google Takeout, imports it and finds its album, in Administration → Imports",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, moving in");
            await withSessionOf(page, server.url, anna);
            const reads = countReads(page, "/api/admin/migrate");
            await reach(page, server.url, adminWords.imports);
            const journal = async () => (succeeded(await anna.get("/api/admin/server"), "server") as { libraries: { slug: string; assets: number; journal_seq: number }[] }).libraries.find((one) => one.slug === "family");
            const before = await journal();
            const look = async (folder: string) => {
              const dialog = page.getByRole("dialog", { name: say(movingWords.dialogTitle, { service: "Google Photos" }), exact: true });
              await dialog.getByLabel(movingWords.folder, { exact: true }).fill(folder);
              await dialog.getByLabel(movingWords.library, { exact: true }).selectOption("family");
              await dialog.getByLabel(jobsWords.yourPassword, { exact: true }).fill(PASSWORD);
              await dialog.getByRole("button", { name: movingWords.look, exact: true }).click();
              await dialog.waitFor({ state: "detached" });
            };
            await page.getByRole("button", { name: movingWords.choose, exact: true }).click();
            await look(realpathSync(mkdtempSync(join(ctx.dir, "plain-"))));
            await page.getByRole("heading", { name: movingWords.refused, exact: true }).waitFor();
            if (new URL(page.url()).pathname !== "/admin/imports/last") throw new Error(`the import is at ${page.url()}, not on its own page`);
            await page.getByRole("button", { name: movingWords.chooseAnother, exact: true }).click();
            await look(madeUpTakeout(ctx.dir));
            // A check counts a file it has not opened as new: the two photos and the one that is none.
            await page.getByRole("heading", { name: say(movingWords.canComeIn, { count: 3 }), exact: true }).waitFor();
            const looked = await journal();
            if (looked?.assets !== before?.assets || looked?.journal_seq !== before?.journal_seq) throw new Error("the look through the export changed the library");
            await page.getByRole("button", { name: movingWords.import, exact: true }).click();
            await page.getByRole("heading", { name: say(movingWords.came, { count: 2 }), exact: true }).waitFor();
            await page.getByText("clip.mts").waitFor();
            const after = await journal();
            if (after?.assets !== (before?.assets ?? 0) + 2) throw new Error(`the library has ${after?.assets} photos after ${before?.assets} and two that came in`);
            const ended = reads();
            await page.waitForTimeout(3000);
            if (reads() !== ended) throw new Error("the page still reads the import after it ended");
            await page.getByRole("link", { name: movingWords.show, exact: true }).click();
            const albums = succeeded(await anna.get("/api/v1/libraries/family/albums"), "albums");
            if (!JSON.stringify(albums).includes('"Moved"')) throw new Error("the album of the export is not in the library");
            report.exercised("a folder that is no export was refused; a made-up Takeout was looked through with nothing written, then imported without the password again: two photos and their album");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator verifies the libraries, and the page stops asking once the verify has ended",
        async () => {
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, maintenance");
            await withSessionOf(page, server.url, anna);
            const reads = countReads(page, "/api/admin/jobs");
            await reach(page, server.url, adminWords.checks);
            await quiet(page);
            const before = reads();
            await page.getByRole("button", { name: maintenanceWords.fullStart, exact: true }).click();
            const last = page.getByRole("heading", { name: maintenanceWords.lastVerify, exact: true }).locator("xpath=ancestor::section[1]");
            await last.getByText(jobsWords.completed, { exact: true }).waitFor({ timeout: 60000 });
            const jobs = await jobEnded(anna, "verify");
            if (jobs.last.verify?.ok !== true) throw new Error(`the verify did not complete cleanly: ${jobs.last.verify?.summary ?? "no summary"}`);
            await last.getByText(jobs.last.verify.summary, { exact: true }).waitFor();
            if (reads() <= before) throw new Error("the page did not read the jobs again after starting the verify");
            const ended = reads();
            await page.waitForTimeout(5000);
            if (reads() !== ended) throw new Error(`the page read the jobs ${reads() - ended} more time(s) after the verify had ended`);
            report.exercised(`a full verify was started on the page and shown as complete; the jobs were read ${ended - before} time(s) while it ran, none in the 5 s after`);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "Where whoever runs the server has fixed everything, an administrator sees each setting and is offered no change",
        async () => {
          const data = freshData(ctx);
          writeFileSync(join(data, "config.toml"), '[fixed]\nsettings = ["all"]\n');
          const server = await serve(ctx, data);
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, everything fixed");
            await withSessionOf(page, server.url, anna);
            const main = page.getByRole("main");
            // Without restic the backup's page says only that.
            const { supported } = succeeded(await anna.get("/api/backup"), "backup") as { supported: boolean };
            if (!supported) report.note("no restic: the backup's page was not walked with everything fixed");
            const sections: [string, string, string[]][] = [
              [adminWords.address, adminWords.address, [serverWords.change]],
              [adminWords.imports, adminWords.imports, [watchedWords.add, movingWords.choose]],
              [shellWords.libraries, librariesWords.title, [librariesWords.create]],
              ...(supported ? ([[shellWords.backup, backupWords.title, [backupWords.setFolder]]] as [string, string, string[]][]) : []),
            ];
            for (const [section, title, buttons] of sections) {
              await reach(page, server.url, section, title);
              await main.getByText(jobsWords.fixed, { exact: true }).first().waitFor();
              await quiet(page);
              for (const name of buttons) if ((await main.getByRole("button", { name, exact: true }).count()) > 0) throw new Error(`${title} still offers "${name}"`);
            }
            const hides = async (hidden: string[]) => {
              const said = await main.innerText();
              for (const one of hidden) if (said.includes(one)) throw new Error(`${page.url()} still says "${one}"`);
            };
            await reach(page, server.url, adminWords.system);
            await main.getByText(serverWords.computerHidden, { exact: true }).waitFor();
            await hides([data, serverWords.resources, serverWords.memory, serverWords.dataDir]);
            await page.getByRole("navigation", { name: adminWords.title, exact: true }).getByRole("link", { name: adminWords.overview, exact: true }).click();
            await main.getByRole("heading", { name: adminWords.keptHere, exact: true }).waitFor();
            await hides([data, serverWords.disk, adminWords.notFotelas]);
            report.exercised(`with everything fixed, ${sections.length} sections said who set it and offered no change, and the overview and the system's page showed what fotela keeps and nothing of the computer`);
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "While whoever runs the server has it look only, a photo opens, a change says why not, and it goes on afterwards",
        async () => {
          if (process.platform === "win32") return report.note("NOT TESTED: the operator's socket is for Linux and macOS");
          const data = freshData(ctx);
          const configure = (lookOnly: boolean) =>
            writeFileSync(join(data, "config.toml"), `[operator]\nsocket = ${JSON.stringify(join(ctx.dir, "look.sock"))}\nlook_only = ${lookOnly}\n`);
          configure(true);
          const server = await serve(ctx, data);
          try {
            // The account is made while changes are taken, and then nothing is.
            configure(false);
            fotela(ctx, data, ["operator", "reload"]);
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            configure(true);
            fotela(ctx, data, ["operator", "reload"]);
            const page = await pageOf(browser, server.url, "look only");
            await withSessionOf(page, server.url, anna);
            await page.goto(`${server.url}/`);
            await page.getByText(shellWords.lookOnly, { exact: true }).waitFor();
            // One click selects it.
            await page.locator("[data-asset]").first().dblclick();
            const favourite = page.getByRole("button", { name: viewerWords.favouriteOn, exact: true });
            await favourite.click();
            await page.getByText(/nothing can be changed for now/).waitFor();
            configure(false);
            fotela(ctx, data, ["operator", "reload"]);
            await favourite.click();
            await page.getByRole("button", { name: viewerWords.favouriteOff, exact: true }).waitFor();
            await quiet(page);
            await page.goto(`${server.url}/`);
            await page.locator("[data-asset]").first().waitFor();
            await quiet(page);
            if ((await page.getByText(shellWords.lookOnly, { exact: true }).count()) > 0) throw new Error("the page still says that nothing can be changed");
            page.expectClean([...designed, { path: /\/ops$/, status: 503 }]);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator moves the server to another port and the page follows it there",
        async () => {
          const server = await serveSaved(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, moving");
            await withSessionOf(page, server.url, anna);
            await reach(page, server.url, adminWords.address);
            await quiet(page);
            const listening = page.getByRole("heading", { name: serverWords.listening, exact: true }).locator("xpath=ancestor::section[1]");
            await listening.getByText(serverWords.fromSaved, { exact: true }).first().waitFor();
            const old = new URL(server.url);
            const port = await freePort();
            const there = `http://127.0.0.1:${port}`;
            await page.getByRole("button", { name: serverWords.change, exact: true }).click();
            const dialog = page.getByRole("dialog", { name: serverWords.dialogTitle, exact: true });
            await dialog.getByText(serverWords.undoNote, { exact: true }).waitFor();
            await dialog.getByLabel(serverWords.listen, { exact: true }).fill(`127.0.0.1:${port}`);
            await dialog.getByText(serverWords.portNote, { exact: true }).waitFor();
            await dialog.getByLabel(jobsWords.yourPassword, { exact: true }).fill(PASSWORD);
            // The page's records are bound to where it is; past the move, what goes where is checked here instead.
            page.expectClean(designed);
            let answered = false;
            const late: string[] = [];
            page.on("response", (response) => {
              if (response.request().method() === "POST" && new URL(response.url()).pathname === "/api/admin/listen" && response.status() === 200) answered = true;
            });
            page.on("request", (request) => {
              if (answered && new URL(request.url()).origin === old.origin) late.push(`${request.method()} ${request.url()}`);
            });
            await dialog.getByRole("button", { name: serverWords.save, exact: true }).click();
            await page.waitForURL(`${there}/admin/address`, { timeout: 15000 });
            // The session cookie is named for the port: at the new one, the person logs in again.
            await page.getByRole("button", { name: loginWords.logIn, exact: true }).waitFor();
            if (!answered) throw new Error("the page moved without an answer of 200 to the change");
            if (await refused(Number(old.port))) throw new Error(`port ${old.port} was let go before the change was kept`);
            const loggingIn = Date.now();
            await logIn(page, "anna", PASSWORD);
            await waitForAccount(page, WHO);
            await quiet(page);
            if (page.url() !== `${there}/admin/address`) throw new Error(`after logging in again the page is at ${page.url()}, not at ${there}/admin/address`);
            // There, the change waits to be kept; once it is, the old port is let go.
            const waiting = page.getByRole("region", { name: serverWords.keepTitle, exact: true });
            await waiting.getByText(`127.0.0.1:${port}`, { exact: true }).waitFor();
            await waiting.getByRole("button", { name: serverWords.keep, exact: true }).click();
            await waiting.waitFor({ state: "detached" });
            const keptAfter = Math.round((Date.now() - loggingIn) / 100) / 10;
            if (!(await refused(Number(old.port)))) throw new Error(`port ${old.port} still takes new connections after the change was kept`);
            if (late.length > 0) throw new Error(`the page sent ${late.length} request(s) to where the server was, after the answer:\n  ${late.join("\n  ")}`);
            await listening.getByText(`127.0.0.1:${port}`, { exact: true }).waitFor();
            await listening.getByText(serverWords.fromSaved, { exact: true }).first().waitFor();
            const left = page.recorder.unexpected(designed).filter((line) => !line.startsWith(`request elsewhere: ${there}/`));
            if (left.length > 0) throw new Error(`${left.length} thing(s) went wrong after the move:\n  ${left.join("\n  ")}`);
            report.exercised(
              `the server was moved from port ${old.port} to ${port} on the page; the page went there at once and sent nothing more to the old port, which still served until the change was kept there after logging in again (${keptAfter} s from the login form, by the walk) and refuses since; the page shows the new address as saved`,
            );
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

