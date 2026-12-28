import { useState } from "react";
import { ApiError } from "../../api/client";
import { useInvitation, useWithdrawInvitation } from "../../api/queries";
import { formatEndDay, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog } from "../../ui";
import { QrCode } from "../../ui/QrCode";
import { LinkBox, linkFor } from "./LinkBox";

/** A live invitation shown again, with its link (an administrator's has none any more), and the way to take it back. */
export function InvitationPanel({ linkId, onClose }: { linkId: string; onClose: () => void }) {
  const read = useInvitation(linkId);
  const withdraw = useWithdrawInvitation();
  const [asking, setAsking] = useState(false);
  const answer = read.data;
  const live = answer !== undefined && answer.invitation.state === "live";
  const name = answer?.invitation.name ?? "";
  const title = answer ? t("invite.panelTitle", { name }) : t("invite.title");

  let body;
  if (read.isPending) {
    body = <output>{t("invite.loading")}</output>;
  } else if (!live) {
    const unreadable = read.isError && !(read.error instanceof ApiError && read.error.status === 404);
    body = (
      <>
        {unreadable ? <ErrorText error={read.error} /> : <p>{t("invite.noLonger")}</p>}
        <div className="flex flex-wrap justify-end gap-3">
          <Button variant="go" onClick={onClose}>
            {t("invite.done")}
          </Button>
        </div>
      </>
    );
  } else if (asking) {
    body = (
      <>
        <p>{t("invite.takeBackAsk", { name })}</p>
        <ErrorText error={withdraw.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={() => setAsking(false)}>{t("invite.cancel")}</Button>
          <Button variant="bad" disabled={withdraw.isPending} onClick={() => withdraw.mutate(linkId, { onSuccess: onClose })}>
            {t("invite.takeBack")}
          </Button>
        </div>
      </>
    );
  } else {
    const link = answer.token === undefined ? null : linkFor("join", answer.token);
    const ends = answer.invitation.ends;
    body = (
      <>
        {link === null ? (
          <p>{t("invite.linkGone")}</p>
        ) : (
          <>
            <div className="flex justify-center">
              <QrCode text={link} label={t("invite.qrLabel")} />
            </div>
            <LinkBox link={link} />
          </>
        )}
        <p className="text-muted">{ends ? t("invite.worksUntil", { date: formatEndDay(ends) ?? ends }) : t("invite.worksOnce")}</p>
        <div className="flex flex-wrap justify-end gap-3">
          <Button variant="bad" onClick={() => setAsking(true)}>
            {t("invite.takeBack")}
          </Button>
          <Button variant="go" onClick={onClose}>
            {t("invite.done")}
          </Button>
        </div>
      </>
    );
  }
  return (
    <Dialog title={title} onClose={onClose}>
      <div className="mt-4 flex min-w-0 flex-col gap-3.5">{body}</div>
    </Dialog>
  );
}
