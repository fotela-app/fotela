import type { ReactNode } from "react";

/**
 * What is said about a collection under its title: each fact its own element, with a dot drawn before every one but the
 * first. A fact is text, or an element for text that is not to be translated (a name). In the toolbar it is one line,
 * cut where it does not fit; with `wrap` (under the toolbar, on a phone) it takes the lines it needs.
 */
export function CollectionFacts({ facts, wrap = false }: { facts: ReadonlyArray<ReactNode>; wrap?: boolean }) {
  const said = facts.filter((one) => one !== null && one !== undefined && one !== false && one !== "");
  if (said.length === 0) return null;
  // A line that is cut says the whole of it in its tooltip, where every fact is text.
  const whole = !wrap && said.every((one) => typeof one === "string") ? said.join(" · ") : undefined;
  return (
    <p data-format data-facts title={whole} className={`m-0 ${wrap ? "text-sm break-words text-muted" : "truncate"}`}>
      {said.map((fact, index) => (
        // The facts are in an order the screen fixes, and are not moved.
        // oxlint-disable-next-line react/no-array-index-key
        <span key={index} className="not-first:before:px-1 not-first:before:content-['·']">
          {fact}
        </span>
      ))}
    </p>
  );
}

/** The facts' place under the toolbar on a phone, whose toolbar has no room for them. */
export const FACTS = "px-3.5 max-rail:pt-1 rail:px-5";
