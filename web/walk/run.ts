// node walk/run.ts [--bin <path>] [--only <names>] [--except <names>] [--headed] [--channel <name>]
// <names>: walks (and `contract`) separated by commas. CI walks the page in two legs, one
// `--only` some walks and the other `--except` them, so a walk added later is in the second.
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { contract } from "./contract.ts";
import { makeReport } from "./report.ts";
import { cleanUp, inTempFolder, makeSamples, repoRoot } from "./server.ts";

export type Options = { bin: string; only?: string[]; except?: string[]; headed: boolean; channel?: string };

function parse(argv: string[]): Options {
  const options: Options = { bin: join(repoRoot, "target", "debug", "fotela"), headed: false };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    const value = () => {
      const next = argv[++i];
      if (next === undefined) throw new Error(`${flag} needs a value`);
      return next;
    };
    if (flag === "--bin") options.bin = resolve(value());
    else if (flag === "--only") options.only = value().split(",");
    else if (flag === "--except") options.except = value().split(",");
    else if (flag === "--channel") options.channel = value();
    else if (flag === "--headed") options.headed = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.only !== undefined && options.except !== undefined) throw new Error("--only and --except do not go together");
  return options;
}

/** Whether the walk (or `contract`) called `name` is to be run. */
function chosen(options: Options, name: string): boolean {
  if (options.only !== undefined) return options.only.includes(name);
  return !(options.except ?? []).includes(name);
}

for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.on(signal, () => {
    cleanUp();
    process.exit(130);
  });
}

async function main(): Promise<number> {
  const options = parse(process.argv.slice(2));
  const report = makeReport();
  if (!existsSync(options.bin)) throw new Error(`no such binary: ${options.bin}`);
  await inTempFolder(async (dir) => {
    let walks: { name: string; run(...args: unknown[]): Promise<void> }[] = [];
    const file = join(import.meta.dirname, "walks.ts");
    if (existsSync(file)) {
      const specifier = "./walks.ts";
      walks = ((await import(specifier)) as { walks: typeof walks }).walks;
      report.note(`${walks.length} walk(s) registered`);
    } else {
      report.note("no walks.ts yet: only the contract is run");
    }
    // A name that is no walk would leave out nothing, or run nothing, without a word.
    const known = new Set(["contract", ...walks.map((walk) => walk.name)]);
    const unknown = [...(options.only ?? []), ...(options.except ?? [])].filter((name) => !known.has(name));
    if (unknown.length > 0) throw new Error(`no such walk: ${unknown.join(", ")}`);
    makeSamples(dir);
    if (chosen(options, "contract")) await contract(report, dir, options.bin);
    for (const walk of walks) {
      if (!chosen(options, walk.name)) continue;
      await report.check(walk.name, () => walk.run(report, dir, options));
    }
  });
  return report.exitCode();
}

main().then(
  (code) => process.exit(code),
  (error) => {
    console.error(`FAILED  ${error instanceof Error ? error.message : String(error)}`);
    cleanUp();
    process.exit(1);
  },
);
