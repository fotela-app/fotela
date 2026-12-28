import { Link, type LinkProps } from "@tanstack/react-router";
import type { ReactNode } from "react";
import notices from "../generated/notices.txt?url";
import { useSession } from "../api/queries";
import { BackIcon, circle, PageBack } from "../ui";
import { t } from "../i18n";

/** Whether this person may manage the server: an administrator, or anyone when login is off. */
export function useAdministrator(): boolean {
  const session = useSession().data;
  const account = session?.account;
  return account ? account.role === "administrator" : session?.no_login === true && !session.setup;
}

/** The link to the licences of what the page is made of. */
export function NoticesLink() {
  return (
    <a href={notices} target="_blank" rel="noopener" className="flex min-h-11 items-center rounded-[7px] px-2 text-xs rail:pointer-fine:min-h-7 text-muted underline-offset-3 hover:text-ink hover:underline">
      {t("shell.notices")}
    </a>
  );
}

/** Where the way back leads on a phone, named by the place: More, administration or the person's account settings. */
const BACK = {
  more: { link: { to: "/more" }, name: "shell.more" },
  overview: { link: { to: "/admin", search: (search) => search }, name: "admin.title" },
  account: { link: { to: "/settings/$section", params: { section: "account" }, search: (search) => search }, name: "shell.yourAccount" },
} as const satisfies Record<string, { link: LinkProps; name: string }>;

/** Around a settings screen: on a phone, which has no sidebar, its toolbar leads back a level. */
export function SettingsFrame({ back, children }: { back: keyof typeof BACK; children: ReactNode }) {
  const { link, name } = BACK[back];
  return (
    <PageBack
      value={
        <Link {...link} aria-label={t(name)} title={t(name)} className={`${circle} rail:hidden`}>
          <BackIcon size={18} />
        </Link>
      }
    >
      {children}
    </PageBack>
  );
}
