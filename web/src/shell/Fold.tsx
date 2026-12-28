import { useId, type ReactNode } from "react";
import { t } from "../i18n";
import { NextIcon } from "../ui";
import { setFolded, useFolded } from "./sections";

/**
 * A section of the sidebar that folds from its heading, as in macOS Photos: what was folded stays so (`sections.ts`),
 * the current page's row among it too. `menu` stands beside the heading's button. `fresh`: something in the section is
 * new, which the heading says while its rows cannot.
 */
export function Fold({ id, label, fresh, menu, children }: { id: string; label: string; fresh?: boolean; menu?: ReactNode; children: ReactNode }) {
  const folded = useFolded(id);
  const rows = useId();
  const freshId = useId();
  const said = folded && fresh === true;
  return (
    <div className="flex flex-col">
      <div className="group/head flex items-center pt-3 pb-0.5">
        <h2 className="m-0 min-w-0 flex-1 text-xs font-semibold text-muted">
          <button
            type="button"
            title={label}
            aria-expanded={!folded}
            aria-controls={rows}
            aria-describedby={said ? freshId : undefined}
            onClick={() => setFolded(id, !folded)}
            className="flex min-h-11 w-full min-w-0 items-center gap-1.5 rounded-[6px] border-0 bg-transparent pr-1.5 pl-2 text-left font-semibold hover:text-ink focus-visible:-outline-offset-2 rail:pointer-fine:min-h-5.5"
          >
            <span className="min-w-0 truncate">{label}</span>
            {said ? <span aria-hidden="true" className="size-2 flex-none rounded-full bg-accent" /> : null}
          </button>
        </h2>
        {said ? (
          <span id={freshId} aria-hidden="true" className="sr-only">
            {t("shell.sharedNew")}
          </span>
        ) : null}
        {menu}
        {/* The arrows of all sections stand in one column, after the menu. A press on one is a press on the heading's button. */}
        <span
          aria-hidden="true"
          onClick={() => setFolded(id, !folded)}
          className="flex min-h-11 w-6 flex-none cursor-default items-center justify-center text-muted rail:pointer-fine:min-h-5.5"
        >
          <span
            className={`flex transition-[rotate,opacity] duration-220 ${folded ? "" : "rotate-90 opacity-0 group-focus-within/head:opacity-100 group-hover/head:opacity-100 pointer-coarse:opacity-100"}`}
          >
            <NextIcon size={12} />
          </span>
        </span>
      </div>
      <div
        id={rows}
        className={`grid grid-cols-[minmax(0,1fr)] transition-[grid-template-rows] duration-240 ease-[cubic-bezier(0.2,0.8,0.2,1)] ${folded ? "grid-rows-[0fr]" : "grid-rows-[1fr]"}`}
      >
        {/* Folded, Tab and a screen reader pass the rows by, once they have slid away. Open, nothing is said here: a
            hidden sidebar hides them. */}
        <div className={`flex min-h-0 flex-col overflow-hidden transition-[visibility] duration-0 ${folded ? "delay-240" : ""}`} style={folded ? { visibility: "hidden" } : undefined}>
          {children}
        </div>
      </div>
    </div>
  );
}
