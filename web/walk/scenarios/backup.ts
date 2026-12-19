// The backup screen, as an administrator reaches it through the settings: the folder is set and a backup made, and a wrong password is refused.
import { existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { join } from "node:path";
import { backup as words } from "../../src/i18n/en/backup.ts";
import { restore as restoreWords } from "../../src/i18n/en/restore.ts";
import { jobs as jobWords } from "../../src/i18n/en/jobs.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { RecordingPage } from "../browser.ts";
import { NotTested, type Report } from "../report.ts";
import {
  browse,
  byDesign,
  type Ctx,
  freshData,
  pageOf,
  PASSWORD,
  quiet,
  say,
  scenarios,
  serve,
  setUpAdministrator,
  until,
  waitForAccount,
  withSessionOf,
} from "../walks.ts";

const WHO = "Anna";
const FOLDER_PATH = /^\/api\/backup\/folder$/;

/** Whether the folder named by FOTELA_BACKUP_TOOL_DIR holds restic. */
function resticHere(): boolean {
  const dir = process.env.FOTELA_BACKUP_TOOL_DIR;
  return dir !== undefined && dir !== "" && (existsSync(join(dir, "restic")) || existsSync(join(dir, "restic.exe")));
}

/** From the front page, through the account's settings, to the backup screen. */
async function reachBackup(page: RecordingPage, origin: string): Promise<void> {
  await page.goto(`${origin}/`);
  await waitForAccount(page, WHO);
  await page.getByRole("link", { name: say(shellWords.accountOf, { name: WHO }) }).click();
  await page.getByRole("link", { name: shellWords.backup, exact: true }).click();
  await page.getByRole("button", { name: words.setFolder, exact: true }).waitFor();
}

/** The folder dialog is filled in with a folder and the administrator's own password, and sent. */
async function sendFolder(page: RecordingPage, folder: string, own: string): Promise<void> {
  await page.getByRole("button", { name: words.setFolder, exact: true }).click();
  const dialog = page.getByRole("dialog", { name: words.dialogTitle, exact: true });
  await dialog.getByLabel(words.dir, { exact: true }).fill(folder);
  await dialog.getByLabel(words.yourPassword, { exact: true }).fill(own);
  await dialog.getByRole("button", { name: words.save, exact: true }).click();
}

/** The first original of the family library, by its path in the data directory. */
function anOriginal(data: string): string {
  const root = join(data, "originals", "family");
  const found = readdirSync(root, { recursive: true, encoding: "utf8" }).find((name) => name.endsWith(".jpg") && !name.startsWith("."));
  if (found === undefined) throw new Error("the sample library has no original");
  return join(root, found);
}

export async function backup(report: Report, ctx: Ctx): Promise<void> {
  if (!resticHere()) {
    if (process.env.FOTELA_TEST_BACKUP === "works") {
      throw new Error("FOTELA_TEST_BACKUP=works, but no restic is in FOTELA_BACKUP_TOOL_DIR");
    }
    throw new NotTested("no restic");
  }
  const browser = await browse(ctx);
  try {
    const designed = await byDesign(ctx);
    await scenarios(report, [
      [
        "An administrator sets the folder and backs up",
        async () => {
          const folder = mkdtempSync(join(ctx.dir, "backup-"));
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator");
            await withSessionOf(page, server.url, anna);
            await reachBackup(page, server.url);
            await quiet(page);
            await sendFolder(page, folder, PASSWORD);
            await page.getByRole("dialog", { name: words.dialogTitle, exact: true }).waitFor({ state: "detached" });
            // The server keeps the folder as the file system names it (on macOS /var is /private/var).
            await page.getByText(realpathSync(folder), { exact: true }).waitFor();
            await page.getByRole("button", { name: words.backUpNow, exact: true }).click();
            await until(
              "the last backup to be shown as complete",
              async () => ((await page.getByText(words.complete, { exact: true }).count()) > 0 ? true : undefined),
              60000,
            );
            if (readdirSync(folder).length === 0) throw new Error("the backup folder is still empty after a complete backup");
            report.exercised("the backup folder was set through the page and a backup was shown as complete");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "An administrator puts back a missing photo, and copies a backup to a new folder",
        async () => {
          const folder = mkdtempSync(join(ctx.dir, "backup-"));
          const data = freshData(ctx);
          const server = await serve(ctx, data);
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, restoring");
            await withSessionOf(page, server.url, anna);
            await reachBackup(page, server.url);
            await quiet(page);
            await sendFolder(page, folder, PASSWORD);
            await page.getByText(restoreWords.empty, { exact: true }).waitFor();
            await page.getByRole("button", { name: words.backUpNow, exact: true }).click();
            const open = page.getByRole("button", { name: restoreWords.open, exact: true });
            await open.and(page.locator(":enabled")).waitFor({ timeout: 60_000 });

            const original = anOriginal(data);
            const bytes = readFileSync(original);
            rmSync(original);
            await open.click();
            const dialog = page.getByRole("dialog", { name: restoreWords.title, exact: true });
            await dialog.getByRole("button", { name: restoreWords.look, exact: true }).click();
            const put = page.getByRole("button", { name: restoreWords.putBack.one, exact: true });
            await put.waitFor({ timeout: 60_000 });
            if (existsSync(original)) throw new Error("looking put the file back already");
            await put.click();
            await page.getByRole("heading", { name: restoreWords.backDone.one, exact: true }).waitFor({ timeout: 60_000 });
            if (!readFileSync(original).equals(bytes)) throw new Error("the file that was put back has other bytes");
            await page.getByRole("button", { name: restoreWords.done, exact: true }).click();

            const copy = join(ctx.dir, `copy-of-${Date.now()}`);
            await open.click();
            await dialog.getByLabel(restoreWords.copy, { exact: true }).check();
            await dialog.getByLabel(restoreWords.dir, { exact: true }).fill(copy);
            await dialog.getByLabel(jobWords.yourPassword, { exact: true }).fill(PASSWORD);
            await dialog.getByRole("button", { name: restoreWords.make, exact: true }).click();
            await page.getByRole("heading", { name: restoreWords.copyReady, exact: true }).waitFor({ timeout: 120_000 });
            if (!existsSync(join(copy, "instance.json"))) throw new Error("the copy is no data directory");
            report.exercised("a missing photo was put back byte for byte, and a backup was copied to a new folder, both from the page");
            page.expectClean(designed);
          } finally {
            await server.stop();
          }
        },
      ],
      [
        "A wrong password is refused in the folder dialog and the folder stays empty",
        async () => {
          const folder = mkdtempSync(join(ctx.dir, "backup-"));
          const server = await serve(ctx, freshData(ctx));
          try {
            const anna = await setUpAdministrator(server.url, "anna", WHO);
            const page = await pageOf(browser, server.url, "the administrator, wrong password");
            await withSessionOf(page, server.url, anna);
            let refusals = 0;
            page.on("response", (response) => {
              if (response.request().method() === "POST" && new URL(response.url()).pathname === "/api/backup/folder" && response.status() === 403) {
                refusals++;
              }
            });
            await reachBackup(page, server.url);
            await quiet(page);
            await sendFolder(page, folder, "not the password");
            const dialog = page.getByRole("dialog", { name: words.dialogTitle, exact: true });
            await dialog.getByText("the password is wrong", { exact: true }).waitFor();
            if ((await dialog.getByLabel(words.yourPassword, { exact: true }).inputValue()) !== "") {
              throw new Error("the wrong password is still in its field");
            }
            if (refusals !== 1) throw new Error(`the folder was refused ${refusals} times, not once`);
            if (readdirSync(folder).length !== 0) throw new Error("the backup folder was written to after a wrong password");
            report.exercised("a wrong password is refused once in the dialog and nothing is written to the folder");
            page.expectClean([...designed, { path: FOLDER_PATH, status: 403 }]);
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
