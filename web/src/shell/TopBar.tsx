import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useSession } from "../api/queries";
import { SetUpDialog } from "../screens/SetUpDialog";
import { t } from "../i18n";
import { Button, Mark } from "../ui";
import { firstLetter } from "./LibraryPicker";
import { useCurrentLibrary } from "./useCurrentLibrary";

/**
 * The bar at the top, 56 px high (`BAR` in `screens/timeline/place.ts`): the mark and the product's name, and who is here.
 * Over the rail the mark stands alone, centred on the icons below it.
 */
export function TopBar() {
  const session = useSession().data;
  const library = useCurrentLibrary();
  const [settingUp, setSettingUp] = useState(false);
  const account = session?.account;
  return (
    <header className="sticky top-0 z-20 flex h-14 items-center gap-3 bg-surface pr-2.75">
      <Link
        to="/"
        className="flex h-full flex-none items-center gap-2.25 px-5 rail:w-18 rail:justify-center rail:px-0 wide:w-62 wide:justify-start wide:px-5"
      >
        <Mark />
        <span translate="no" className="text-lg font-bold tracking-[-0.015em] rail:max-wide:sr-only wide:text-[1.1875rem]">
          {t("common.product")}
        </span>
      </Link>
      <div className="min-w-0 flex-1" />
      {account ? (
        <Link
          to="/settings/$section"
          params={{ section: "account" }}
          search={{ library: library?.slug }}
          aria-label={t("shell.accountOf", { name: account.name })}
          title={t("shell.accountOf", { name: account.name })}
          className="inline-flex size-11 flex-none items-center justify-center rounded-full"
        >
          <span translate="no" aria-hidden="true" className="inline-flex size-8 items-center justify-center rounded-full bg-accent font-semibold text-on-accent">
            {firstLetter(account.name)}
          </span>
        </Link>
      ) : session?.setup ? (
        <Button className="min-w-0" onClick={() => setSettingUp(true)}>{t("shell.setUp")}</Button>
      ) : session?.no_login ? (
        <span className="min-w-0 break-words text-muted">{t("shell.loginOff")}</span>
      ) : null}
      {settingUp ? <SetUpDialog onClose={() => setSettingUp(false)} /> : null}
    </header>
  );
}
