import { type FormEvent, useState } from "react";
import { useAccounts, useChangeGroup, useMakeGroup, useRemoveGroup } from "../../api/queries";
import type { Group } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog, Field, inputClass } from "../../ui";

const sameSet = (a: string[], b: string[]): boolean => a.length === b.length && a.every((id) => b.includes(id));

/** Makes a group, or renames, fills and removes one. */
export function GroupDialog({ group, onClose }: { group?: Group; onClose: () => void }) {
  const accounts = useAccounts();
  const make = useMakeGroup();
  const change = useChangeGroup();
  const remove = useRemoveGroup();
  const first = (group?.members ?? []).map((member) => member.account_id);
  const [name, setName] = useState(group?.name ?? "");
  const [members, setMembers] = useState<string[]>(first);
  const [asking, setAsking] = useState(false);
  const failed = make.error ?? change.error;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const clean = name.trim();
    if (group === undefined) {
      make.mutate({ name: clean, members }, { onSuccess: onClose });
      return;
    }
    const body: { id: string; name?: string; members?: string[] } = { id: group.group_id };
    if (clean !== group.name) body.name = clean;
    if (!sameSet(members, first)) body.members = members;
    if (body.name === undefined && body.members === undefined) {
      onClose();
      return;
    }
    change.mutate(body, { onSuccess: onClose });
  };

  if (group !== undefined && asking) {
    return (
      <Dialog title={t("groups.edit", { name: group.name })} onClose={onClose}>
        <div className="mt-4 flex min-w-0 flex-col gap-3.5">
          <p className="break-words">{t("groups.removeAsk", { name: group.name })}</p>
          <ErrorText error={remove.error} />
          <div className="flex flex-wrap justify-end gap-3">
            <Button onClick={() => setAsking(false)}>{t("invite.cancel")}</Button>
            <Button variant="bad" disabled={remove.isPending} onClick={() => remove.mutate(group.group_id, { onSuccess: onClose })}>
              {t("groups.remove")}
            </Button>
          </div>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog title={group === undefined ? t("groups.newGroup") : t("groups.edit", { name: group.name })} onClose={onClose}>
      <form onSubmit={submit} className="mt-4 flex flex-col gap-3.5">
        <Field label={t("groups.name")}>
          {(props) => (
            <input {...props} className={inputClass} value={name} onChange={(event) => setName(event.target.value)} minLength={1} maxLength={64} autoComplete="off" required />
          )}
        </Field>
        <fieldset className="flex min-w-0 flex-col gap-2">
          <legend className="font-semibold">{t("groups.who")}</legend>
          {(accounts.data ?? [])
            .filter((account) => !account.removed)
            .map((account) => (
              <label key={account.account_id} className="flex min-h-11 min-w-0 items-center gap-3">
                <input
                  type="checkbox"
                  className="size-5 shrink-0"
                  checked={members.includes(account.account_id)}
                  onChange={(event) => setMembers(event.target.checked ? [...members, account.account_id] : members.filter((id) => id !== account.account_id))}
                />
                <span translate="no" className="break-words">
                  {account.name}
                </span>
              </label>
            ))}
        </fieldset>
        <ErrorText error={failed} />
        <div className="flex flex-wrap justify-end gap-3">
          {group !== undefined && (
            <Button variant="bad" onClick={() => setAsking(true)}>
              {t("groups.remove")}
            </Button>
          )}
          <Button onClick={onClose}>{t("invite.cancel")}</Button>
          <Button type="submit" variant="go" disabled={make.isPending || change.isPending}>
            {group === undefined ? t("groups.make") : t("groups.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
