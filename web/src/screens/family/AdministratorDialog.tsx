import type { FormEvent } from "react";
import { useChangeAccount } from "../../api/queries";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog } from "../../ui";
import { useOwnPassword } from "../console/parts";

/** Asked before a member becomes an administrator, with the administrator's own password. */
export function AdministratorDialog({ accountId, name, onClose }: { accountId: string; name: string; onClose: () => void }) {
  const change = useChangeAccount();
  const password = useOwnPassword();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const current = password.current();
    if (current !== null) password.send(change, { id: accountId, role: "administrator", ...current }, onClose);
  };
  return (
    <Dialog title={t("person.makeAdminTitle", { name })} onClose={onClose}>
      <form onSubmit={submit} className="mt-4 flex min-w-0 flex-col gap-3.5">
        <p>{t("person.makeAdminLead")}</p>
        {password.field}
        <ErrorText error={password.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={change.isPending}>
            {t("person.makeAdmin")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
