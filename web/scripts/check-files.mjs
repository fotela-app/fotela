// Type-check everything, report only the files named, then lint them: several
// people may be writing other files in this tree at the same time.
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("..", import.meta.url)));
const files = process.argv.slice(2);
const missing = files.filter((f) => !existsSync(f));
if (!files.length || missing.length) {
  console.error(files.length ? `no such file: ${missing.join(", ")}` : "name the files to check");
  process.exit(2);
}
const bin = (name) => `node_modules/.bin/${name}`;
let failed = false;

const types = spawnSync(bin("tsc"), ["--noEmit", "--pretty", "false"], { encoding: "utf8" });
if (types.error) throw types.error;
// An error's first line starts with its file; the lines that explain it are indented.
let mine = false;
for (const line of `${types.stdout}${types.stderr}`.split("\n")) {
  if (!/^\s/.test(line)) mine = files.some((f) => line.startsWith(`${f}(`)) || line.startsWith("error ");
  if (mine && line) {
    console.error(line);
    failed = true;
  }
}
const lint = spawnSync(bin("oxlint"), ["--deny-warnings", ...files], { stdio: "inherit" });
const strings = spawnSync(process.execPath, ["scripts/check-strings.mjs", ...files], { stdio: "inherit" });
process.exit(failed || lint.status || strings.status ? 1 : 0);
