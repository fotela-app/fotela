import { Link, useRouterState } from "@tanstack/react-router";
import { useEffect, useRef, type ReactNode } from "react";
import { useSession } from "../api/queries";
import { t } from "../i18n";
import { Mark, showSidebar, SidebarIcon, toggleSidebar, useSidebar } from "../ui";
import { firstLetter } from "./LibraryPicker";
import { useCurrentLibrary } from "./useCurrentLibrary";

/**
 * The sidebar's box, fixed at the left of the window: the mark, the product's name and the button that hides it, then
 * its rows, which scroll, then `foot`. From 900 px it stands beside the page (`Frame` leaves it the room); from 600 to
 * 900 it opens over the page, and a link followed, Escape or a press outside closes it. A phone has tabs instead.
 */
export function Sidebar({ children, foot }: { children: ReactNode; foot?: ReactNode }) {
  const { shown, room } = useSidebar();
  // The path alone: the timeline writes its place into the rest of the address by itself.
  const path = useRouterState({ select: (state) => state.location.pathname });
  const over = shown && !room;
  const box = useRef<HTMLElement>(null);
  // A link followed closes it, the one to the page shown too, which changes no path.
  useEffect(() => {
    const aside = box.current;
    if (aside === null) return;
    const followed = (event: MouseEvent) => {
      if (event.target instanceof Element && event.target.closest("a") !== null) showSidebar(false, false);
    };
    aside.addEventListener("click", followed);
    return () => aside.removeEventListener("click", followed);
  }, []);
  // Each page arrived at, and the room for it beside the page, closes what was open over the page.
  useEffect(() => showSidebar(false, false), [path, room]);
  useEffect(() => {
    if (!over) return;
    const onKey = (event: KeyboardEvent) => {
      // An open dialog is over the sidebar, and takes Escape for itself.
      if (event.key !== "Escape" || event.defaultPrevented || document.querySelector("dialog[open]") !== null) return;
      // Taken here: the selection, which Escape also clears, stays.
      event.preventDefault();
      toggleSidebar(false, false);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [over]);
  return (
    <>
      {over ? <div aria-hidden="true" onPointerDown={() => showSidebar(false, false)} className="fixed inset-0 z-40 bg-scrim/40 max-rail:hidden" /> : null}
      <aside
        data-sidebar
        ref={box}
        // `visibility` is in the transition only on the way out: shown, it takes the focus at once.
        className={`fixed inset-y-0 left-0 z-40 hidden w-59 flex-col border-r-[0.5px] border-line bg-sidebar duration-280 ease-[cubic-bezier(0.2,0.8,0.2,1)] rail:flex ${shown ? "transition-[translate]" : "invisible -translate-x-full transition-[translate,visibility]"} ${over ? "shadow-panel" : ""}`}
      >
        <div className="flex h-13 flex-none items-center gap-2 pr-2.5 pl-4.5">
          <Link to="/" className="mr-auto flex min-w-0 items-center gap-2 no-underline">
            <Mark size={22} />
            <span translate="no" className="text-md font-bold tracking-[-0.01em]">
              {t("common.product")}
            </span>
          </Link>
          <button
            type="button"
            data-hide-sidebar
            aria-label={t("shell.hideSidebar")}
            title={t("shell.hideSidebar")}
            aria-expanded={true}
            onClick={() => toggleSidebar(false, room)}
            className="inline-flex size-11 flex-none items-center justify-center rounded-full hover:bg-hover rail:pointer-fine:size-8"
          >
            <SidebarIcon size={18} />
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2.5 pt-1 pb-4 [scrollbar-width:thin]">{children}</div>
        {foot === undefined ? null : <div className="flex-none px-2.5 pb-2.5">{foot}</div>}
      </aside>
    </>
  );
}

/** The person's picture: the first letter of their name. `large` is that of a row of More. */
export function AccountPicture({ name, large = false }: { name: string; large?: boolean }) {
  return (
    <span translate="no" aria-hidden="true" className={`inline-flex flex-none items-center justify-center rounded-full bg-accent font-semibold text-on-accent ${large ? "size-10 text-md" : "size-7"}`}>
      {firstLetter(name)}
    </span>
  );
}

/** Who is here, leading to their settings; without an account, the way to set accounts up, or that login is off. */
export function AccountRow() {
  const session = useSession().data;
  const library = useCurrentLibrary();
  const account = session?.account;
  // Time zones is a page under the account's settings, though not by its address.
  const own = useRouterState({ select: (state) => ["/settings/account", "/settings/time-zones"].includes(state.location.pathname) });
  if (account) {
    const name = t("shell.accountOf", { name: account.name });
    return (
      <Link
        to="/settings/$section"
        params={{ section: "account" }}
        search={{ library: library?.slug }}
        aria-label={name}
        title={name}
        aria-current={own ? "page" : undefined}
        className="group flex min-h-11 min-w-0 items-center gap-2.25 rounded-[9px] px-2 py-1 no-underline hover:bg-hover aria-[current=page]:bg-pressed aria-[current=page]:font-semibold"
      >
        <AccountPicture name={account.name} />
        <span className="min-w-0 leading-tight">
          <span translate="no" className="block truncate">
            {account.name}
          </span>
          <span className="block text-xs font-normal text-muted group-aria-[current=page]:text-ink">{t("shell.yourAccount")}</span>
        </span>
      </Link>
    );
  }
  if (session?.setup) {
    return (
      <Link to="/welcome" className="flex min-h-11 items-center justify-center rounded-full bg-pressed px-3 text-center font-medium no-underline hover:bg-[linear-gradient(var(--hover),var(--hover))] rail:pointer-fine:min-h-8">
        {t("shell.setUp")}
      </Link>
    );
  }
  return session?.no_login ? <span className="block min-w-0 px-2 py-1 break-words text-muted">{t("shell.loginOff")}</span> : null;
}
