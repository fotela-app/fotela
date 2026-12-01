import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useSession } from "../api/queries";
import { SetUpDialog } from "../screens/SetUpDialog";
import { t } from "../i18n";
import { Button } from "../ui";
import { firstLetter } from "./LibraryPicker";
import { useCurrentLibrary } from "./useCurrentLibrary";

/** The bar at the top: the product's name, and who is here. */
export function TopBar() {
  const session = useSession().data;
  const library = useCurrentLibrary();
  const [settingUp, setSettingUp] = useState(false);
  const account = session?.account;
  return (
    <header className="sticky top-0 z-20 flex h-16 items-center gap-3 border-b border-line bg-surface px-4">
      <Link to="/" translate="no" className="inline-flex min-h-11 flex-none items-center text-lg font-semibold">
        {t("common.product")}
      </Link>
      <div className="min-w-0 flex-1" />
      {account ? (
        <Link
          to="/settings/$section"
          params={{ section: "account" }}
          search={{ library: library?.slug }}
          aria-label={t("shell.accountOf", { name: account.name })}
          title={t("shell.accountOf", { name: account.name })}
          className="inline-flex size-11 flex-none items-center justify-center rounded-full bg-accent font-semibold text-on-accent"
        >
          <span translate="no" aria-hidden="true">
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
