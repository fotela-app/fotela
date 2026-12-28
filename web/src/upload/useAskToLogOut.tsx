import { useState, type ReactNode } from "react";
import { useLogOut } from "../api/queries";
import { t } from "../i18n";
import { Button, Dialog } from "../ui";
import { forget, useUploads } from "./uploads";

/** Logging out, asked about first while files are being sent: it would end that. */
export function useAskToLogOut(): { ask: () => void; dialog: ReactNode } {
  const logOut = useLogOut();
  const running = useUploads()?.running === true;
  const [asking, setAsking] = useState(false);
  const leave = () => {
    setAsking(false);
    forget();
    logOut.mutate();
  };
  return {
    ask: () => (running ? setAsking(true) : leave()),
    dialog: asking ? (
      <Dialog title={t("upload.logOutTitle")} onClose={() => setAsking(false)}>
        <div className="mt-4 flex flex-col gap-3.5">
          <p className="m-0">{t("upload.logOutAsk")}</p>
          <div className="flex flex-wrap justify-end gap-3">
            <Button onClick={() => setAsking(false)}>{t("common.cancel")}</Button>
            <Button variant="bad" onClick={leave}>
              {t("upload.logOut")}
            </Button>
          </div>
        </div>
      </Dialog>
    ) : null,
  };
}
