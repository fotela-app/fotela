import { catalogue as english } from "./en/index";
import type { Messages } from "./en/index";

const ACCENTS: Record<string, string> = {
  a: "á", e: "é", i: "í", o: "ó", u: "ú", A: "Á", E: "É", I: "Í", O: "Ó", U: "Ú",
};

function madeUp(text: string): string {
  const body = text
    .split(/(\{[^}]*\})/)
    .map((piece) => (piece.startsWith("{") && piece.endsWith("}") ? piece : piece.replace(/[aeiouAEIOU]/g, (v) => ACCENTS[v] ?? v)))
    .join("");
  return `⟦${body}${"~".repeat(Math.max(2, Math.ceil(text.length * 0.4)))}⟧`;
}

function convert(message: unknown): unknown {
  if (typeof message === "string") return madeUp(message);
  const forms: Record<string, unknown> = {};
  for (const [form, text] of Object.entries(message as Record<string, string>)) forms[form] = madeUp(text);
  return forms;
}

function convertAll(messages: Record<string, Record<string, unknown>>): Record<string, Record<string, unknown>> {
  const out: Record<string, Record<string, unknown>> = {};
  for (const [area, items] of Object.entries(messages)) {
    out[area] = {};
    for (const [name, message] of Object.entries(items)) out[area][name] = convert(message);
  }
  return out;
}

export const catalogue: { language: string; messages: Messages } = {
  language: "de-DE",
  messages: convertAll(english.messages as unknown as Record<string, Record<string, unknown>>) as unknown as Messages,
};
