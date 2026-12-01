// The licence texts of the packages that ship in the page, which their
// licences ask to go with it: written for the bundle to link to.
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/**
 * Build tools that put some of themselves into what ships: Tailwind its base
 * styles, Vite its preload helper, Rolldown the runtime of its modules.
 */
export const COPIED_IN = ["tailwindcss", "vite", "rolldown"];

/** A tool's own licence, without those of what the tool itself bundles and does not ship here. */
export const ownLicence = (text) => text.split(/^# Licenses of bundled dependencies/m)[0];

/** The text for `packages`, a list of { name, version, licence, text }. */
export function notices(packages) {
  const parts = packages.map((p) => `${p.name} ${p.version} (${p.licence})\n\n${p.text.trim()}\n`);
  return `The page of fotela contains the following software.\n\n${parts.join(`\n${"-".repeat(72)}\n\n`)}`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  process.chdir(fileURLToPath(new URL("..", import.meta.url)));
  const lock = JSON.parse(readFileSync("package-lock.json", "utf8"));
  const packages = [];
  for (const [path, entry] of Object.entries(lock.packages)) {
    const copied = COPIED_IN.some((name) => path === `node_modules/${name}`);
    if (path === "" || ((entry.dev || entry.devOptional) && !copied)) continue;
    if (!existsSync(path)) throw new Error(`${path} is not installed: run npm ci --ignore-scripts`);
    const file = readdirSync(path).find((f) => /^(licen[cs]e|copying)(\..*)?$/i.test(f));
    if (!file) throw new Error(`${path} has no licence text`);
    packages.push({
      name: path.replace(/^.*node_modules\//, ""),
      version: entry.version,
      licence: entry.license,
      text: ownLicence(readFileSync(`${path}/${file}`, "utf8")),
    });
  }
  const found = COPIED_IN.filter((name) => !packages.some((p) => p.name === name));
  if (found.length) throw new Error(`not among the packages: ${found.join(", ")}`);
  mkdirSync("src/generated", { recursive: true });
  writeFileSync("src/generated/notices.txt", notices(packages));
}
