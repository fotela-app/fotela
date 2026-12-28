import { Link } from "@tanstack/react-router";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useLibraries } from "../api/queries";
import { LeaveDialog } from "../sharing/LeaveDialog";
import { LibraryShareDialog } from "../sharing/LibraryShareDialog";
import type { Library } from "../api/shapes";
import { t } from "../i18n";
import { capsule, CheckIcon, menuItem, menuPanel, PhotosIcon, UpDownIcon, word } from "../ui";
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

/** The libraries as a list, the current one with a check mark: rows of a page, or of a menu. */
export function LibraryList({ libraries, current, look = "page", onPick }: { libraries: Library[]; current: Library | undefined; look?: "page" | "menu"; onPick?: () => void }) {
  return (
    <ul className="flex flex-col">
      {libraries.map((library) => (
        <li key={library.slug}>
          <LibraryLink slug={library.slug} className={look === "menu" ? menuItem : row} onClick={onPick}>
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
 * The library shown, in the toolbar above the photos: a button that opens the list of libraries under it, with two or
 * more, and what can be done with this one (a disclosure: Escape, a press elsewhere or a choice closes it); its name
 * where neither is there. Its name is drawn where the toolbar has room; its label always says it.
 */
export function LibraryPill({ slug }: { slug: string }) {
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
  const name = (
    <span translate="no" className="hidden max-w-40 min-w-0 truncate @min-[760px]:inline">
      {current.name}
    </span>
  );
  // An administrator's level is `owner` in every library, so the level alone says who may share and who may only leave.
  const action = current.level === "owner" ? "share" : current.level === "reader" || current.level === "writer" ? "leave" : null;
  // With one library the button offers only what can be done with it, not a choice of library.
  const label = libraries.length < 2 ? t("shell.libraryMenu", { name: current.name }) : t("shell.changeLibrary", { name: current.name });
  if (libraries.length < 2 && action === null) {
    return (
      <p title={current.name} className={`${capsule} m-0 gap-1.5 px-2.5`}>
        <PhotosIcon size={18} />
        {name}
        <span className="sr-only @min-[760px]:hidden">{current.name}</span>
      </p>
    );
  }
  return (
    <div className="relative flex-none">
      <button
        ref={button}
        type="button"
        aria-label={label}
        title={label}
        aria-expanded={open}
        aria-controls={list}
        onClick={() => setOpen((was) => !was)}
        className={`${word} min-w-11 gap-1.5 px-2.5 rail:min-w-0`}
      >
        <PhotosIcon size={18} />
        {name}
        <span className="max-rail:hidden">
          <UpDownIcon size={12} />
        </span>
      </button>
      <div
        ref={panel}
        id={list}
        hidden={!open}
        className={`${menuPanel} absolute top-full right-0 mt-1.5 w-max max-w-[min(20rem,calc(100vw-2rem))]`}
      >
        {libraries.length >= 2 ? <LibraryList libraries={libraries} current={current} look="menu" onPick={() => setOpen(false)} /> : null}
        {action !== null ? (
          <div className={libraries.length >= 2 ? "mt-1.25 border-t border-line pt-1.25" : ""}>
            <button
              type="button"
              className={menuItem}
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
