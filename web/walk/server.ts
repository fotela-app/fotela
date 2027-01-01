// The real fotela binary on a synthetic library, in a folder that is removed at the end.
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { homedir, tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";

export const repoRoot = resolve(import.meta.dirname, "..", "..");

// A sign-in wait is held 3 s, not 25 s, so a walk that waits for a "still waiting" answer is quick.
// A guest's file is taken however full this computer's disk is.
const TUNING = "durable=0,password_memory_kib=64,password_passes=1,sign_in_wait_ms=3000,guest_floor_bytes=0";

/** Reads the pretty-printed JSON a server announces itself with, up to its line `}`. Gives its `url` once the line has come, in however many chunks. */
export function announcementReader(): { push(chunk: string): { url: string } | null } {
  let text = "";
  return {
    push(chunk) {
      text += chunk;
      const end = /^\}[ \t]*\r?$/m.exec(text);
      if (end === null) return null;
      const json = text.slice(0, end.index + 1);
      let said: unknown;
      try {
        said = JSON.parse(json);
      } catch {
        throw new Error(`the server's announcement is not JSON: ${json}`);
      }
      const url = (said as { url?: unknown } | null)?.url;
      if (typeof url !== "string") throw new Error(`the server's announcement has no url: ${json}`);
      return { url };
    },
  };
}

// ---- folders and servers still to be cleaned up ----------------------------

const folders = new Set<string>();
const running = new Set<{ kill(): void }>();

/** Removes the folders and kills the servers that are left. Also called on a signal. */
export function cleanUp(): void {
  for (const server of running) server.kill();
  running.clear();
  for (const folder of folders) rmSync(folder, { recursive: true, force: true });
  folders.clear();
}

/** Runs `fn` in a new temp folder, removed afterwards whatever happens. */
export async function inTempFolder<T>(fn: (dir: string) => Promise<T>): Promise<T> {
  const dir = mkdtempSync(join(tmpdir(), "fotela-walk-"));
  folders.add(dir);
  try {
    return await fn(dir);
  } finally {
    cleanUp();
  }
}

function environment(extra: Record<string, string>): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) if (value !== undefined) env[key] = value;
  env.PATH = `${join(homedir(), ".cargo", "bin")}${delimiter}${env.PATH ?? ""}`;
  return { ...env, ...extra };
}

/** Runs a program to its end; throws when it fails, else gives what it printed. */
function run(command: string, args: string[], env: Record<string, string>, cwd?: string): string {
  const done = spawnSync(command, args, { env, cwd, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (done.error) throw done.error;
  if (done.status !== 0) {
    throw new Error(`${command} ${args.join(" ")} exited ${done.status}\n${done.stdout}${done.stderr}`);
  }
  return done.stdout;
}

/** Writes the made-up photos to `<dir>/samples`: from `FOTELA_SAMPLES` when that names a folder, else with the example program. */
export function makeSamples(dir: string): string {
  const samples = join(dir, "samples");
  const given = process.env.FOTELA_SAMPLES;
  if (given !== undefined && given !== "") {
    cpSync(given, samples, { recursive: true });
  } else {
    run("cargo", ["run", "-q", "-p", "fotela", "--example", "sample_photos", "--", samples], environment({}), repoRoot);
  }
  if (!existsSync(join(samples, "family"))) throw new Error(`no family/ folder in ${samples}`);
  return samples;
}

/** A port no program listens on now, for a server to be told to listen on. */
export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const probe = createServer();
    probe.once("error", reject);
    probe.listen(0, "127.0.0.1", () => {
      const address = probe.address();
      probe.close(() => (typeof address === "object" && address !== null ? resolve(address.port) : reject(new Error("no port"))));
    });
  });
}

/** Saves in `data`'s `config.toml` that `serve` listens on a free port of this computer, as `fotela listen set` does; the port. */
export async function savePort(data: string, bin: string): Promise<number> {
  const port = await freePort();
  run(bin, ["listen", "set", "--port", String(port)], environment({ FOTELA_DATA: data, FOTELA_DEBUG_TUNING: TUNING }));
  return port;
}

/** A new data directory under `dir` with both libraries filled in; its path. */
export function makeData(dir: string, bin: string): string {
  const samples = join(dir, "samples");
  const data = mkdtempSync(join(dir, "data-"));
  const env = environment({ FOTELA_DATA: data, FOTELA_DEBUG_TUNING: TUNING });
  const steps = [
    ["init", data],
    ["library", "create", "family"],
    ["library", "create", "trips"],
    ["import", join(samples, "family"), "--library", "family"],
    ["import", join(samples, "flagged"), "--library", "family"],
    ["takeout", join(samples, "takeout"), "--library", "family", "--apply"],
  ];
  for (const step of steps) run(bin, step, env);
  return data;
}

/** A new data directory under `dir` with one library, `big`, of `count` made-up photos (the example program's, built in release); its path. */
export function makeLarge(dir: string, bin: string, count: number): string {
  const folder = join(dir, "large");
  // A debug build, as the binary walked is: it writes the same bytes as a release build, 5200 photos in
  // about 3 s, and a release build of fotela took more than two minutes of the walk in CI.
  const said = run("cargo", ["run", "-q", "-p", "fotela", "--example", "large_library", "--", folder, String(count)], environment({}), repoRoot);
  const wrote = JSON.parse(said.trim().split("\n").at(-1) ?? "") as { photos: number; clips: number };
  if (wrote.photos !== count) throw new Error(`the example wrote ${wrote.photos} photos, not ${count}`);
  const data = mkdtempSync(join(dir, "big-data-"));
  const env = environment({ FOTELA_DATA: data, FOTELA_DEBUG_TUNING: TUNING });
  for (const step of [["init", data], ["library", "create", "big"]]) run(bin, step, env);
  // The import's own count: every file written is a new asset, none skipped, failed or the same as another.
  const imported = JSON.parse(run(bin, ["import", folder, "--library", "big", "--json"], env)) as {
    assets: number;
    duplicates: number;
    skipped: unknown[];
    failed: unknown[];
  };
  const files = wrote.photos + wrote.clips;
  if (imported.assets !== files || imported.duplicates !== 0 || imported.skipped.length > 0 || imported.failed.length > 0) {
    throw new Error(`the import of ${files} files made ${imported.assets} assets (${imported.duplicates} duplicates, ${imported.skipped.length} skipped, ${imported.failed.length} failed)`);
  }
  rmSync(folder, { recursive: true, force: true });
  return data;
}

/**
 * A new data directory under `dir` with one library, `family`, of the made-up photos that have copies among them (the
 * `similar_photos` example's); its path.
 */
export function makeSimilar(dir: string, bin: string): string {
  const folder = join(mkdtempSync(join(dir, "similar-")), "photos");
  const said = run("cargo", ["run", "-q", "-p", "fotela", "--example", "similar_photos", "--", folder], environment({}), repoRoot);
  const wrote = JSON.parse(said.trim().split("\n").at(-1) ?? "") as { files: number };
  const data = mkdtempSync(join(dir, "similar-data-"));
  const env = environment({ FOTELA_DATA: data, FOTELA_DEBUG_TUNING: TUNING });
  for (const step of [["init", data], ["library", "create", "family"]]) run(bin, step, env);
  const imported = JSON.parse(run(bin, ["import", folder, "--library", "family", "--json"], env)) as { assets: number };
  if (imported.assets !== wrote.files) throw new Error(`the import of ${wrote.files} files made ${imported.assets} assets`);
  return data;
}

export type Running = {
  url: string;
  stop(): Promise<void>;
  kill(): void;
  /** What the server wrote to stderr so far. */
  stderr(): string;
};

/**
 * Starts `serve --json` on `data`, with `args` after it, on a free port unless one is given; with `null`, where
 * `config.toml` says. `tuning`: more of it, as `name=number`.
 */
export async function start(data: string, bin: string, args: string[] = [], port: number | null = 0, tuning?: string): Promise<Running> {
  const child: ChildProcess = spawn(bin, ["serve", ...(port === null ? [] : ["--port", String(port)]), "--json", ...args], {
    env: environment({ FOTELA_DATA: data, FOTELA_DEBUG_TUNING: tuning === undefined ? TUNING : `${TUNING},${tuning}` }),
    stdio: ["ignore", "pipe", "pipe"],
  });
  let errors = "";
  child.stderr?.setEncoding("utf8");
  child.stderr?.on("data", (chunk: string) => {
    errors += chunk;
  });
  const exited = new Promise<void>((resolve) => {
    if (child.exitCode !== null || child.signalCode !== null) resolve();
    child.once("close", () => resolve());
  });
  const handle = {
    url: "",
    kill() {
      child.kill("SIGKILL");
    },
    async stop() {
      running.delete(handle);
      child.kill("SIGTERM");
      const timer = setTimeout(() => child.kill("SIGKILL"), 15000);
      await exited;
      clearTimeout(timer);
    },
    stderr: () => errors,
  };
  running.add(handle);
  try {
    handle.url = await new Promise<string>((resolve, reject) => {
      const reader = announcementReader();
      child.stdout?.setEncoding("utf8");
      child.stdout?.on("data", (chunk: string) => {
        try {
          const said = reader.push(chunk);
          if (said !== null) resolve(said.url);
        } catch (error) {
          reject(error);
        }
      });
      void exited.then(() => reject(new Error(`the server exited before announcing itself\n${errors}`)));
      child.once("error", reject);
    });
  } catch (error) {
    handle.kill();
    await exited;
    running.delete(handle);
    throw error;
  }
  return handle;
}

/**
 * A made-up Google Takeout, unpacked: two photos no library has, one of them in the album "Moved" and in a year's folder,
 * an edited copy, and a file that is no photo; and `more` files that are none, for a run that lasts.
 */
export function madeUpTakeout(dir: string, more = 0): string {
  const root = realpathSync(mkdtempSync(join(dir, "takeout-")));
  const photo = (name: string) => Buffer.concat([readFileSync(join(dir, "samples", "family", "big", name)), Buffer.from("moved in")]);
  const put = (path: string, bytes: Buffer | string) => {
    const file = join(root, "Takeout", "Google Photos", path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, bytes);
  };
  const said = (title: string) =>
    JSON.stringify({ title, description: "At the lake", favorited: true, photoTakenTime: { timestamp: "1562241600" }, creationTime: { timestamp: "1600000000" }, people: [{ name: "Mia" }] });
  put("Moved/metadata.json", JSON.stringify({ title: "Moved", description: "" }));
  for (const folder of ["Moved", "Photos from 2019"]) {
    put(`${folder}/moved-1.jpg`, photo("wide.jpg"));
    put(`${folder}/moved-1.jpg.json`, said("moved-1.jpg"));
  }
  put("Photos from 2019/moved-2.jpg", photo("tall.jpg"));
  put("Photos from 2019/moved-2.jpg.json", said("moved-2.jpg"));
  put("Photos from 2019/moved-2-edited.jpg", photo("turned.jpg"));
  put("Photos from 2019/clip.mts", "no film at all");
  for (let n = 0; n < more; n++) put(`Photos from 2019/note-${n}.txt`, `note ${n}`);
  return root;
}
