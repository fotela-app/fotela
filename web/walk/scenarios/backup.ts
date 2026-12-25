// The backup screen, as an administrator reaches it through the settings: the folder is set and a backup made, and a wrong password is refused.
import { existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { join } from "node:path";
import { backup as words } from "../../src/i18n/en/backup.ts";
import { restore as restoreWords } from "../../src/i18n/en/restore.ts";
import { jobs as jobWords } from "../../src/i18n/en/jobs.ts";
import { shell as shellWords } from "../../src/i18n/en/shell.ts";
import type { RecordingPage } from "../browser.ts";
import type { Locator } from "playwright-core";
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
  await dialog.getByLabel(jobWords.yourPassword, { exact: true }).fill(own);
  await dialog.getByRole("button", { name: words.save, exact: true }).click();
}

/** Tab until the control has the focus, as someone without a mouse does. */
async function tabTo(page: RecordingPage, what: string, control: Locator): Promise<void> {
  for (let n = 0; n < 60; n++) {
    if (await control.evaluate((element) => element === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error(`Tab does not reach ${what}`);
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
        "An administrator puts back a missing photo, and copies a backup to a new folder, with the keyboard alone",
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
            const dialog = page.getByRole("dialog", { name: restoreWords.title, exact: true });
            await tabTo(page, "Restore…", open);
            await page.keyboard.press("Enter");
            await dialog.waitFor();
            if (!(await dialog.evaluate((element) => element.contains(document.activeElement)))) throw new Error("the focus is not in the dialog");
            await page.keyboard.press("Escape");
            await dialog.waitFor({ state: "detached" });
            if (!(await open.evaluate((element) => element === document.activeElement))) throw new Error("the focus did not go back to the button");
            await page.keyboard.press("Enter");
            await tabTo(page, "the button that looks", dialog.getByRole("button", { name: restoreWords.look, exact: true }));
            await page.keyboard.press("Enter");
            const put = page.getByRole("button", { name: restoreWords.putBack.one, exact: true });
            await put.waitFor({ timeout: 60_000 });
            if (existsSync(original)) throw new Error("looking put the file back already");
            await tabTo(page, "the button that puts back", put);
            await page.keyboard.press("Enter");
            await page.getByRole("heading", { name: restoreWords.backDone.one, exact: true }).waitFor({ timeout: 60_000 });
            if (!readFileSync(original).equals(bytes)) throw new Error("the file that was put back has other bytes");
            await tabTo(page, "Done", page.getByRole("button", { name: restoreWords.done, exact: true }));
            await page.keyboard.press("Enter");

            const copy = join(ctx.dir, `copy-of-${Date.now()}`);
            await tabTo(page, "Restore…", open);
            await page.keyboard.press("Enter");
            await tabTo(page, "the two ways", dialog.getByLabel(restoreWords.back, { exact: true }));
            await page.keyboard.press("ArrowDown");
            await tabTo(page, "the folder", dialog.getByLabel(restoreWords.dir, { exact: true }));
            await page.keyboard.type(copy);
            await tabTo(page, "the password", dialog.getByLabel(jobWords.yourPassword, { exact: true }));
            await page.keyboard.type(PASSWORD);
            await page.keyboard.press("Enter");
            await page.getByRole("heading", { name: restoreWords.copyReady, exact: true }).waitFor({ timeout: 120_000 });
            if (!existsSync(join(copy, "instance.json"))) throw new Error("the copy is no data directory");
            report.exercised("a missing photo was put back byte for byte, and a backup was copied to a new folder, both from the page with the keyboard alone");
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
            if ((await dialog.getByLabel(jobWords.yourPassword, { exact: true }).inputValue()) !== "") {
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
