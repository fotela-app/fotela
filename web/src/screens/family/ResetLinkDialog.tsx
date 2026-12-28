import { type FormEvent, useState } from "react";
import { useMakeResetLink } from "../../api/queries";
import type { ResetLink } from "../../api/shapes";
import { formatInstant, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog } from "../../ui";
import { useOwnPassword } from "../console/parts";
import { LinkBox, linkFor } from "./LinkBox";

/** Makes a reset link for a person, with the administrator's own password, and shows it once. */
export function ResetLinkDialog({ accountId, name, onClose }: { accountId: string; name: string; onClose: () => void }) {
  const make = useMakeResetLink();
  const password = useOwnPassword();
  const [made, setMade] = useState<ResetLink | null>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const current = password.current();
    if (current !== null) password.send(make, { accountId, ...current }, setMade);
  };
  return (
    <Dialog title={t("invite.resetTitle", { name })} onClose={onClose}>
      {made !== null ? (
        <div className="mt-4 flex min-w-0 flex-col gap-3.5">
          <p>{t("invite.resetLead")}</p>
          <LinkBox link={linkFor("reset", made.token)} />
          <p className="text-muted">{t("invite.resetNote", { date: formatInstant(made.ends) })}</p>
          <p className="font-semibold">{t("invite.shownOnce")}</p>
          <div className="flex flex-wrap justify-end gap-3">
            <Button variant="go" onClick={onClose}>
              {t("invite.done")}
            </Button>
          </div>
        </div>
      ) : (
        <form onSubmit={submit} className="mt-4 flex min-w-0 flex-col gap-3.5">
          <p>{t("invite.resetAsk")}</p>
          {password.field}
          <ErrorText error={password.error} />
          <div className="flex flex-wrap justify-end gap-3">
            <Button onClick={onClose}>{t("invite.cancel")}</Button>
            <Button type="submit" variant="go" disabled={make.isPending}>
              {t("invite.resetMake")}
            </Button>
          </div>
        </form>
      )}
    </Dialog>
  );
}
