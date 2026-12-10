import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
import notices from "../generated/notices.txt?url";
import { useFlagged, useSession } from "../api/queries";
import { BackIcon } from "../ui";
import { formatNumber, t } from "../i18n";
import { navActive, navInactive } from "./SideNav";
import { useCurrentLibrary } from "./useCurrentLibrary";

const link = "flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5";
// The section is what is current, whichever library the address names.
const here = { includeSearch: false };

/** The sections of the administrators, in the order they are offered. */
const ADMINISTRATORS = [
  ["server", "shell.server"],
  ["libraries", "shell.libraries"],
  ["watched-folders", "shell.watchedFolders"],
  ["accounts", "shell.accounts"],
  ["backup", "shell.backup"],
  ["maintenance", "shell.maintenance"],
] as const;

/** Whether this person may manage the server: an administrator, or anyone when login is off. */
export function useAdministrator(): boolean {
  const session = useSession().data;
  const account = session?.account;
  return account ? account.role === "administrator" : session?.no_login === true && !session.setup;
}

/** The links to the settings sections that this person is offered. */
export function SettingsLinks() {
  const session = useSession().data;
  const library = useCurrentLibrary();
  const account = session?.account;
  const readable = library !== undefined && library.level !== "reader";
  const flagged = useFlagged(library?.slug ?? "", { enabled: readable });
  const flaggedTotal = (flagged.data?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (flagged.data?.other ?? 0);
  const administrator = useAdministrator();
  const search = { library: library?.slug };
  return (
    <ul className="flex flex-col gap-1">
      {account ? (
        <>
          <li>
            <Link to="/settings/$section" params={{ section: "account" }} search={search} activeOptions={here} className={link} activeProps={navActive} inactiveProps={navInactive}>
              {t("shell.yourAccount")}
            </Link>
          </li>
          <li>
            <Link to="/settings/$section" params={{ section: "devices" }} search={search} activeOptions={here} className={link} activeProps={navActive} inactiveProps={navInactive}>
              {t("shell.devices")}
            </Link>
          </li>
        </>
      ) : null}
      {readable && flaggedTotal > 0 ? (
        <li>
          <Link to="/settings/$section" params={{ section: "time-zones" }} search={search} activeOptions={here} className={`group ${link}`} activeProps={navActive} inactiveProps={navInactive}>
            <span className="min-w-0 flex-1 break-words">{t("shell.timeZones")}</span>
            <span data-format className="text-muted group-aria-[current=page]:text-tint-ink">
              {formatNumber(flaggedTotal)}
            </span>
          </Link>
        </li>
      ) : null}
      {administrator
        ? ADMINISTRATORS.map(([section, name], index) => (
            <li key={section}>
              {index === 0 ? <h2 className="px-3.5 pt-4 pb-1 text-sm font-semibold text-muted">{t("shell.administratorsOnly")}</h2> : null}
              <Link to="/settings/$section" params={{ section }} search={search} activeOptions={here} className={link} activeProps={navActive} inactiveProps={navInactive}>
                {t(name)}
              </Link>
            </li>
          ))
        : null}
    </ul>
  );
}

/** The link to the licences of what the page is made of. */
export function NoticesLink() {
  return (
    <a href={notices} target="_blank" rel="noopener" className="flex min-h-11 items-center rounded px-3.5 text-sm text-muted hover:bg-hover">
      {t("shell.notices")}
    </a>
  );
}

/** A settings screen with the settings links beside it (on a phone, a way back to More). */
export function SettingsFrame({ children }: { children: ReactNode }) {
  const library = useCurrentLibrary();
  const back = (
    <>
      <BackIcon />
      <span className="min-w-0 break-words">{t("shell.photos")}</span>
    </>
  );
  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 rail:flex-row rail:gap-8 rail:p-6">
      <Link to="/more" className={`${link} self-start hover:bg-hover rail:hidden`}>
        <BackIcon />
        <span className="min-w-0 break-words">{t("shell.more")}</span>
      </Link>
      <nav aria-label={t("shell.settings")} className="hidden w-56 flex-none flex-col gap-1 rail:flex">
        {library ? (
          <Link to="/photos/$slug" params={{ slug: library.slug }} className={`${link} hover:bg-hover`}>
            {back}
          </Link>
        ) : (
          <Link to="/" className={`${link} hover:bg-hover`}>
            {back}
          </Link>
        )}
        <SettingsLinks />
        <NoticesLink />
      </nav>
      <div className="min-w-0 flex-1">{children}</div>
    </div>
  );
}
