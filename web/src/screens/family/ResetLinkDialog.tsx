import { useEffect, useRef } from "react";
import { useMakeResetLink } from "../../api/queries";
import { formatInstant, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog } from "../../ui";
import { LinkBox, linkFor } from "./LinkBox";

/** Makes a reset link for a person, once, and shows it once. */
export function ResetLinkDialog({ accountId, name, onClose }: { accountId: string; name: string; onClose: () => void }) {
  const make = useMakeResetLink();
  const { mutate } = make;
  const sent = useRef(false);
  useEffect(() => {
    if (sent.current) return;
    sent.current = true;
    mutate(accountId);
  }, [accountId, mutate]);
  // No reset() on unmount: under StrictMode it would drop the answer of the one request sent. The mutation has
  // gcTime 0, so the token leaves the cache when the dialog closes.
  const answer = make.data;
  return (
    <Dialog title={t("invite.resetTitle", { name })} onClose={onClose}>
      <div className="mt-4 flex min-w-0 flex-col gap-4">
        {make.isError ? <ErrorText error={make.error} /> : null}
        {answer == null && !make.isError ? <output>{t("invite.resetMaking")}</output> : null}
        {answer != null ? (
          <>
            <p>{t("invite.resetLead")}</p>
            <LinkBox link={linkFor("reset", answer.token)} />
            <p className="text-muted">{t("invite.resetNote", { date: formatInstant(answer.ends) })}</p>
            <p className="font-semibold">{t("invite.resetOnce")}</p>
          </>
        ) : null}
        <div className="flex flex-wrap justify-end gap-3">
          <Button variant="go" onClick={onClose}>
            {t("invite.done")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
