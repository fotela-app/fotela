// node walk/run.ts [--bin <path>] [--only <name>] [--headed] [--channel <name>]
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { contract } from "./contract.ts";
import { makeReport } from "./report.ts";
import { cleanUp, inTempFolder, makeSamples, repoRoot } from "./server.ts";

export type Options = { bin: string; only?: string; headed: boolean; channel?: string };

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
    else if (flag === "--only") options.only = value();
    else if (flag === "--channel") options.channel = value();
    else if (flag === "--headed") options.headed = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  return options;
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
    makeSamples(dir);
    if (options.only === undefined || options.only === "contract") await contract(report, dir, options.bin);
    let walks: { name: string; run(...args: unknown[]): Promise<void> }[] = [];
    const file = join(import.meta.dirname, "walks.ts");
    if (existsSync(file)) {
      const specifier = "./walks.ts";
      walks = ((await import(specifier)) as { walks: typeof walks }).walks;
      report.note(`${walks.length} walk(s) registered`);
    } else {
      report.note("no walks.ts yet: only the contract was run");
    }
    for (const walk of walks) {
      if (options.only !== undefined && options.only !== walk.name) continue;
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
