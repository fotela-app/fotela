// Every word a person reads comes from the catalogue (`src/i18n`), and every
// colour is one of the theme's. Reads the sources with Vite's parser, because
// TypeScript 7 has none to call.
import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parseSync } from "vite";

/** Attributes whose value a person reads or hears. */
const SPOKEN = new Set(["aria-label", "aria-description", "aria-roledescription", "aria-valuetext", "title", "alt", "placeholder", "label", "hint"]);
const LETTER = /\p{L}/u;
const BRACKET_COLOUR = /\[(#|rgb|hsl|hwb|lab|lch|oklab|oklch|color:|color\()/;

/** The text of a string literal or of a template's fixed parts, else null. */
function literal(node) {
  if (!node) return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "TemplateLiteral") return node.quasis.map((q) => q.value.cooked ?? "").join("");
  return null;
}

/** Every literal an expression may come to: `a ? "x" : "y"`, `a && "x"`, `"x" + y`. */
function literals(node) {
  if (!node) return [];
  switch (node.type) {
    case "ConditionalExpression":
      return [...literals(node.consequent), ...literals(node.alternate)];
    case "LogicalExpression":
    case "BinaryExpression":
      return node.type === "BinaryExpression" && node.operator !== "+" ? [] : [...literals(node.left), ...literals(node.right)];
    case "TSAsExpression":
    case "TSNonNullExpression":
    case "TSSatisfiesExpression":
    case "ParenthesizedExpression":
      return literals(node.expression);
    default: {
      const text = literal(node);
      return text === null ? [] : [text];
    }
  }
}

/** What is wrong in one file, as `line: message`. */
export function problems(name, source) {
  const { program, errors } = parseSync(name, source);
  if (errors.length) return [`1: cannot be parsed: ${errors[0].message}`];
  const found = [];
  const say = (node, message) => found.push(`${source.slice(0, node.start).split("\n").length}: ${message}`);
  const visit = (node) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach(visit);
    if (node.type === "JSXText" && LETTER.test(node.value)) say(node, `text outside the catalogue: ${JSON.stringify(node.value.trim())}`);
    if (node.type === "JSXElement" || node.type === "JSXFragment") {
      for (const child of node.children) {
        if (child.type !== "JSXExpressionContainer") continue;
        for (const text of literals(child.expression)) {
          if (LETTER.test(text)) say(child, `text outside the catalogue: ${JSON.stringify(text)}`);
        }
      }
    }
    if (node.type === "JSXAttribute" && node.name.type === "JSXIdentifier") {
      const value = node.value?.type === "JSXExpressionContainer" ? node.value.expression : node.value;
      for (const text of literals(value)) {
        if (SPOKEN.has(node.name.name) && LETTER.test(text)) say(node, `${node.name.name} outside the catalogue: ${JSON.stringify(text)}`);
      }
    }
    const text = literal(node);
    if (text !== null && BRACKET_COLOUR.test(text)) say(node, `a colour that is not the theme's: ${JSON.stringify(text)}`);
    for (const key of Object.keys(node)) if (key !== "parent") visit(node[key]);
  };
  visit(program);
  return found;
}

/** Whether a file is held to this: the components, not the catalogue or the tests. */
export const held = (file) => /^src\/.*\.tsx?$/.test(file) && !/\.test\.tsx?$/.test(file) && !file.startsWith("src/i18n/");

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  process.chdir(fileURLToPath(new URL("..", import.meta.url)));
  const files = process.argv.slice(2).length ? process.argv.slice(2) : globSync("src/**/*.{ts,tsx}");
  let count = 0;
  for (const file of files.map((f) => f.replaceAll("\\", "/")).filter(held)) {
    for (const problem of problems(file, readFileSync(file, "utf8"))) {
      console.error(`${file}:${problem}`);
      count += 1;
    }
  }
  process.exit(count ? 1 : 0);
}
