// @vitest-environment node
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import * as licences from "./check-licences.mjs";
import * as strings from "./check-strings.mjs";
import { notices, ownLicence } from "./notices.mjs";

const component = (jsx) => `export function A({ n, on }: { n: string; on: boolean }) { return ${jsx}; }`;

describe("the check of strings", () => {
  it.each([
    ["text", "<p>Hello</p>"],
    ["text in another script", "<p>照片</p>"],
    ["a string as a child", '<p>{"Hello"}</p>'],
    ["a template as a child", "<p>{`${n} photos`}</p>"],
    ["a choice of strings", '<p>{on ? "Yes" : n}</p>'],
    ["a string after &&", '<p>{on && "Yes"}</p>'],
    ["strings joined", '<p>{"by " + n}</p>'],
    ["a cast string", '<p>{"Yes" as string}</p>'],
    ["an accessible name", '<button aria-label="Close" />'],
    ["a title in braces", '<button title={"Close"} />'],
    ["a placeholder", '<input placeholder="Name" />'],
    ["a picture's text", '<img src="/a" alt="A cat" />'],
    ["a label passed to a part", '<Field label="Name" />'],
    ["a chosen accessible name", '<button aria-label={on ? "Open" : "Close"} />'],
    ["text in a fragment", "<>Hello</>"],
    ["a colour in brackets", '<p className="text-[#ff0000]">{n}</p>'],
    ["a colour in a template", "<p className={`p-2 bg-[rgb(1,2,3)] ${n}`}>{n}</p>"],
  ])("finds %s", (_, jsx) => {
    expect(strings.problems("src/a.tsx", component(jsx))).not.toEqual([]);
  });

  it.each([
    ["the catalogue", '<p aria-label={t("a.b")}>{t("a.c", { n })}</p>'],
    ["what is not a word", "<p>{n} · {1}</p>"],
    ["an empty picture text", '<img src="/a" alt="" />'],
    ["classes and other attributes", '<input className="p-2 w-[min(1rem,2rem)]" type="text" name="login" autoComplete="off" />'],
    ["a comparison", '<p>{n === "x" ? n : null}</p>'],
  ])("lets %s be", (_, jsx) => {
    expect(strings.problems("src/a.tsx", component(jsx))).toEqual([]);
  });

  it("says the line and refuses what it cannot read", () => {
    expect(strings.problems("src/a.tsx", `\n\n${component("<p>Hello</p>")}`)[0]).toMatch(/^3: /);
    expect(strings.problems("src/a.tsx", "const = ;")).toHaveLength(1);
  });

  it("holds the components to it, not the catalogue or the tests", () => {
    expect(["src/a.tsx", "src/ui/b.ts"].every(strings.held)).toBe(true);
    expect(["src/a.test.tsx", "src/i18n/en/common.ts", "walk/run.ts"].some(strings.held)).toBe(false);
  });
});

describe("the check of licences", () => {
  const deny = readFileSync(new URL("../../deny.toml", import.meta.url), "utf8");
  const entry = (license, more = {}) => ({ version: "1.0.0", license, resolved: "https://registry.npmjs.org/a", integrity: "sha512-x", ...more });
  const run = (packages, manifest = {}) => licences.problems(manifest, { packages: { "": {}, ...packages } }, deny);

  it("reads the bundle's list from deny.toml", () => {
    expect(licences.allowedByDeny(deny)).toContain("MIT");
    expect(licences.allowedByDeny(deny)).not.toContain("MPL-2.0");
    expect(() => licences.allowedByDeny("[bans]")).toThrow();
  });
  it("lets a build tool have a licence that may not ship", () => {
    expect(run({ "node_modules/a": entry("MPL-2.0", { dev: true }) })).toEqual([]);
    expect(run({ "node_modules/a": entry("MPL-2.0") })).toHaveLength(1);
    expect(run({ "node_modules/a": entry("MPL-2.0", { optional: true }) })).toHaveLength(1);
  });
  it("refuses a licence that is on neither list, or none", () => {
    expect(run({ "node_modules/a": entry("GPL-3.0", { dev: true }) })).toHaveLength(1);
    expect(run({ "node_modules/a": entry(undefined, { dev: true }) })).toHaveLength(1);
  });
  it("reads OR and AND", () => {
    expect(licences.satisfied("(MIT OR GPL-3.0)", ["MIT"])).toBe(true);
    expect(licences.satisfied("MIT AND GPL-3.0", ["MIT"])).toBe(false);
  });
  it("refuses a version range, another registry and a missing hash", () => {
    expect(run({}, { dependencies: { a: "^1.0.0" } })).toHaveLength(1);
    expect(run({ "node_modules/a": entry("MIT", { resolved: "git+ssh://x" }) })).toHaveLength(1);
    expect(run({ "node_modules/a": entry("MIT", { integrity: undefined }) })).toHaveLength(1);
  });
});

it("a tool whose own code is copied into what ships is held to the bundle's list", () => {
  const deny = readFileSync(new URL("../../deny.toml", import.meta.url), "utf8");
  const entry = { version: "1.0.0", license: "MPL-2.0", dev: true, resolved: "https://registry.npmjs.org/a", integrity: "sha512-x" };
  expect(licences.problems({}, { packages: { "node_modules/vite": entry } }, deny)).toHaveLength(1);
});

it("a tool's notice leaves out what the tool itself bundles", () => {
  expect(ownLicence("MIT License\n\n# Licenses of bundled dependencies\nother")).toBe("MIT License\n\n");
});

it("a notice names the package, its version and its licence, and holds the text", () => {
  const text = notices([{ name: "a", version: "1.2.3", licence: "MIT", text: "Permission is hereby granted" }]);
  expect(text).toContain("a 1.2.3 (MIT)");
  expect(text).toContain("Permission is hereby granted");
});
