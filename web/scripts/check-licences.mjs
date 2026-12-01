// The licences of the npm packages. What ships in the page keeps to the list
// of `deny.toml`; what only runs during the build may also have the licences
// below. A new licence is the user's decision, not a line to add quietly.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { COPIED_IN } from "./notices.mjs";

/** Accepted by the user on 2026-11-30, for build tools only. */
export const BUILD_ONLY = ["MPL-2.0", "ISC", "BSD-3-Clause", "BSD-2-Clause", "BlueOak-1.0.0", "0BSD"];

/** The `allow` list of `[licenses]` in deny.toml. */
export function allowedByDeny(toml) {
  const list = /^\[licenses\]\s*\nallow = \[([^\]]*)\]/m.exec(toml);
  if (!list) throw new Error("deny.toml has no [licenses] allow list where it is expected");
  return [...list[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
}

/** Whether a licence expression is satisfied by `allowed`: OR needs one side, AND both. */
export function satisfied(expression, allowed) {
  const inner = expression.trim().replace(/^\((.*)\)$/, "$1");
  if (/ OR /.test(inner)) return inner.split(" OR ").some((part) => satisfied(part, allowed));
  if (/ AND /.test(inner)) return inner.split(" AND ").every((part) => satisfied(part, allowed));
  return allowed.includes(inner);
}

/** What is wrong with a manifest and its lock file. */
export function problems(manifest, lock, deny) {
  const found = [];
  for (const kind of ["dependencies", "devDependencies"]) {
    for (const [name, version] of Object.entries(manifest[kind] ?? {})) {
      if (!/^\d+\.\d+\.\d+$/.test(version)) found.push(`${name} is not at an exact version: ${version}`);
    }
  }
  const bundle = allowedByDeny(deny);
  const build = [...bundle, ...BUILD_ONLY];
  for (const [path, entry] of Object.entries(lock.packages)) {
    if (path === "") continue;
    const name = `${path.replace(/^.*node_modules\//, "")}@${entry.version}`;
    if (entry.resolved && !entry.resolved.startsWith("https://registry.npmjs.org/")) found.push(`${name} does not come from the npm registry: ${entry.resolved}`);
    if (!entry.integrity && !entry.inBundle) found.push(`${name} has no integrity hash`);
    const ships = (!entry.dev && !entry.devOptional) || COPIED_IN.some((tool) => path === `node_modules/${tool}`);
    if (!entry.license) found.push(`${name} has no licence`);
    else if (!satisfied(entry.license, ships ? bundle : build)) found.push(`${name} is ${entry.license}, which is not allowed for ${ships ? "what ships" : "a build tool"}`);
  }
  return found;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
  const lock = JSON.parse(read("../package-lock.json"));
  const found = problems(JSON.parse(read("../package.json")), lock, read("../../deny.toml"));
  for (const problem of found) console.error(problem);
  if (!found.length) console.log(`${Object.keys(lock.packages).length - 1} packages, all with an allowed licence`);
  process.exit(found.length ? 1 : 0);
}
