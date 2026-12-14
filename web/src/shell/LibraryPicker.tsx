import { Link } from "@tanstack/react-router";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useLibraries } from "../api/queries";
import { LeaveDialog } from "../sharing/LeaveDialog";
import { LibraryShareDialog } from "../sharing/LibraryShareDialog";
import type { Library } from "../api/shapes";
import { t } from "../i18n";
import { CheckIcon, ChevronDownIcon, PhotosIcon } from "../ui";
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

/**
 * The library shown, at the left of the toolbar above the photos. With two libraries or more it is a button that opens
 * their list under it (a disclosure of links: Escape, a press elsewhere or a choice closes it); with one, its name.
 * `short` (while the toolbar also holds the selection) leaves the name out below 1100 px: the button keeps it as its
 * name for a screen reader, and the one library's label goes. On a phone the button never shows the name.
 */
export function LibraryPill({ slug, short = false }: { slug: string; short?: boolean }) {
  const libraries = useLibraries().data ?? [];
  const current = libraries.find((library) => library.slug === slug);
  const [open, setOpen] = useState(false);
  const [dialog, setDialog] = useState<"share" | "leave" | null>(null);
  const list = useId();
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // Taken here: the selection, which Escape also clears, stays.
      event.preventDefault();
      setOpen(false);
      button.current?.focus();
    };
    const onPress = (event: PointerEvent) => {
      const target = event.target instanceof Node ? event.target : null;
      if (target !== null && (button.current?.contains(target) || panel.current?.contains(target))) return;
      setOpen(false);
    };
    // Before the frame's own listener, which clears the selection on an Escape not taken.
    window.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onPress);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onPress);
    };
  }, [open]);
  if (current === undefined) return null;
  // On a phone the button is its icon and chevron alone, as the mockup's (its label names the library).
  const name = (hidden: string) => (
    <span translate="no" className={`min-w-0 break-words${short ? " hidden wide:inline" : hidden}`}>
      {current.name}
    </span>
  );
  // An administrator's level is `owner` in every library, so the level alone says who may share and who may only leave.
  const action = current.level === "owner" ? "share" : current.level === "reader" || current.level === "writer" ? "leave" : null;
  // With one library the button offers only what can be done with it, not a choice of library.
  const label = libraries.length < 2 ? t("shell.libraryMenu", { name: current.name }) : t("shell.changeLibrary", { name: current.name });
  if (libraries.length < 2 && action === null) {
    return (
      <p className={`m-0 min-w-0 items-center gap-2.25 px-1 font-semibold [&>svg]:text-muted ${short ? "hidden wide:flex" : "flex"}`}>
        <PhotosIcon size={18} />
        {name("")}
      </p>
    );
  }
  return (
    <div className="relative min-w-0">
      <button
        ref={button}
        type="button"
        aria-label={label}
        title={label}
        aria-expanded={open}
        aria-controls={list}
        onClick={() => setOpen((was) => !was)}
        className="flex min-h-11 max-w-65 min-w-0 items-center gap-2.25 rounded-xl bg-field py-1 pr-2.5 pl-3 text-left font-semibold hover:bg-hover rail:min-h-8.5 [&>svg]:text-muted"
      >
        <PhotosIcon size={18} />
        {name(" hidden rail:inline")}
        <ChevronDownIcon size={14} />
      </button>
      <div
        ref={panel}
        id={list}
        hidden={!open}
        className="absolute top-full left-0 mt-1.5 w-max max-w-[min(20rem,calc(100vw-2rem))] min-w-56 rounded-xl border border-line bg-surface p-1.5 shadow-panel"
      >
        {libraries.length >= 2 ? <LibraryList libraries={libraries} current={current} onPick={() => setOpen(false)} /> : null}
        {action !== null ? (
          <div className={libraries.length >= 2 ? "mt-1.5 border-t border-line pt-1.5" : ""}>
            <button
              type="button"
              className={`${row} w-full text-left`}
              onClick={() => {
                setOpen(false);
                setDialog(action);
              }}
            >
              {action === "share" ? t("shell.shareLibrary") : t("shell.leaveLibrary")}
            </button>
          </div>
        ) : null}
      </div>
      {dialog === "share" ? <LibraryShareDialog library={current} onClose={() => setDialog(null)} /> : null}
      {dialog === "leave" ? <LeaveDialog kind="library" slug={current.slug} name={current.name} onClose={() => setDialog(null)} /> : null}
    </div>
  );
}
