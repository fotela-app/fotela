import { Link } from "@tanstack/react-router";
import { useState, type ReactNode } from "react";
import type { Library } from "../api/shapes";
import { t } from "../i18n";
import { CheckIcon, Dialog } from "../ui";
import { useUndated } from "./useCurrentLibrary";

/** The first letter of a name, whatever script it is in. */
export function firstLetter(name: string): string {
  return Array.from(name.trim())[0] ?? "";
}

/** A link to a library, in the timeline the person is looking at. */
export function LibraryLink({
  slug,
  className,
  children,
  onClick,
}: {
  slug: string;
  className: string;
  children: ReactNode;
  onClick?: () => void;
}) {
  const undated = useUndated();
  return undated ? (
    <Link to="/no-date/$slug" params={{ slug }} className={className} onClick={onClick}>
      {children}
    </Link>
  ) : (
    <Link to="/photos/$slug" params={{ slug }} className={className} onClick={onClick}>
      {children}
    </Link>
  );
}

const row = "flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5 hover:bg-hover";

/** The libraries as a list, the current one with a check mark. */
export function LibraryList({ libraries, current, onPick }: { libraries: Library[]; current: Library | undefined; onPick?: () => void }) {
  return (
    <ul className="flex flex-col gap-1">
      {libraries.map((library) => (
        <li key={library.slug}>
          <LibraryLink slug={library.slug} className={row} onClick={onPick}>
            <span className="inline-flex size-5 flex-none items-center justify-center">
              {library.slug === current?.slug ? (
                <>
                  <CheckIcon />
                  <span className="sr-only">{t("shell.showing")}</span>
                </>
              ) : null}
            </span>
            <span translate="no" className="min-w-0 flex-1 break-words">
              {library.name}
            </span>
          </LibraryLink>
        </li>
      ))}
    </ul>
  );
}

/** At rail width: one button with the library's first letter, which opens the list. */
export function LibraryPicker({ libraries, current }: { libraries: Library[]; current: Library | undefined }) {
  const [open, setOpen] = useState(false);
  const name = current?.name ?? "";
  const label = t("shell.changeLibrary", { name });
  return (
    <>
      <button
        type="button"
        aria-label={label}
        title={label}
        onClick={() => setOpen(true)}
        className="flex min-h-11 w-full items-center justify-center rounded border border-line bg-surface hover:bg-hover"
      >
        <span translate="no" className="font-semibold">
          {firstLetter(name)}
        </span>
      </button>
      {open ? (
        <Dialog title={t("shell.libraries")} onClose={() => setOpen(false)}>
          <LibraryList libraries={libraries} current={current} onPick={() => setOpen(false)} />
        </Dialog>
      ) : null}
    </>
  );
}
