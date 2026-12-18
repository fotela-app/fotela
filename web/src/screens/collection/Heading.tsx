import type { ReactNode } from "react";

/** A round button of a collection's heading: as large as a finger on a phone, the pill's height beside it on a larger screen. */
export const headingTool =
  "inline-flex size-11 flex-none cursor-pointer items-center justify-center rounded-full border-0 bg-transparent p-0 text-ink no-underline hover:bg-hover aria-expanded:bg-hover rail:size-9";

/** A labelled button of a collection's heading (Share, New album), in the library pill's shape. `go` is the accent's. */
export function headingAction(variant: "plain" | "go" = "plain"): string {
  const look = variant === "go" ? "bg-accent text-on-accent enabled:hover:brightness-110" : "bg-field text-ink enabled:hover:bg-hover";
  return `inline-flex min-h-11 flex-none cursor-pointer items-center gap-2 rounded-xl border-0 px-3.5 text-base font-semibold disabled:cursor-default disabled:opacity-45 rail:min-h-9 ${look}`;
}

/**
 * The heading of a collection (an album, the albums, a tag, the favourites, a person), under the toolbar's row where the dated
 * timeline has its dates, in the same large bold type: `back` (a round link to the list it is in) at the left, `lead`
 * (a person's face), the title, then `aside` (a count) and at the right `actions`. One line, so that the toolbar keeps its height: a title too
 * long for it ends in an ellipsis, and the whole of it is its tooltip. What is said about the collection goes under
 * the toolbar, in the grid's `title`, and scrolls away.
 */
export function CollectionHeading({
  title,
  translate = true,
  back,
  lead,
  aside,
  actions,
}: {
  title: string;
  /** False for a name a person gave (an album's, a tag's), which the browser is not to translate. */
  translate?: boolean;
  back?: ReactNode;
  lead?: ReactNode;
  aside?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="flex min-w-0 items-center gap-1 pb-2 rail:pb-3">
      {back === undefined ? null : <div className="-ml-2.5 flex-none rail:-ml-2">{back}</div>}
      {lead === undefined ? null : <div className="mr-2 flex flex-none items-center">{lead}</div>}
      {/* The title and what follows it on one baseline. */}
      <div className="flex min-w-0 items-baseline gap-3">
        <h1
          translate={translate ? undefined : "no"}
          title={title}
          className="m-0 min-w-0 truncate text-[21px] leading-9 font-bold tracking-[-0.02em] rail:text-[28px]"
        >
          {title}
        </h1>
        {aside === undefined ? null : <div className="flex-none text-muted">{aside}</div>}
      </div>
      {actions === undefined ? null : <div className="ml-auto flex flex-none items-center gap-1 pl-3 rail:gap-2">{actions}</div>}
    </div>
  );
}

/**
 * What is said about a collection under its heading: each fact its own element, with a dot drawn before every one but
 * the first. A fact that wraps to a new line has its dot there too, but in the room left of the line, which is cut off.
 * A fact is text, or an element for text that is not to be translated (a name).
 */
export function CollectionFacts({ facts }: { facts: ReadonlyArray<ReactNode> }) {
  const said = facts.filter((one) => one !== null && one !== undefined && one !== false && one !== "");
  if (said.length === 0) return null;
  return (
    <div className="overflow-hidden pb-3">
      <p data-format data-facts className="m-0 -ml-5 flex min-w-0 flex-wrap text-sm text-muted">
        {said.map((fact, index) => (
          <span
            // The facts are in an order the screen fixes, and are not moved.
            // oxlint-disable-next-line react/no-array-index-key
            key={index}
            className="relative min-w-0 pl-5 break-words before:absolute before:left-0 before:w-5 before:text-center before:opacity-60 before:content-['·']"
          >
            {fact}
          </span>
        ))}
      </p>
    </div>
  );
}
