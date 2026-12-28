import { type FormEvent, useState } from "react";
import { useRemoveAccount } from "../../api/queries";
import type { Library, ManagedAccount } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog, Field, inputClass } from "../../ui";

/** Whether an account can still be used: not removed, not turned off, not ended. */
export const usable = (account: ManagedAccount, now: number = Date.now()): boolean =>
  !account.removed && !account.disabled && (account.ends === undefined || Date.parse(account.ends) > now);

/** Removes an account, asking who owns each library only it owned. */
export function RemoveDialog({
  account,
  accounts,
  libraries,
  viewerId,
  onClose,
  onRemoved,
}: {
  account: ManagedAccount;
  accounts: ManagedAccount[];
  libraries: Library[];
  viewerId: string | undefined;
  onClose: () => void;
  onRemoved: () => void;
}) {
  const remove = useRemoveAccount();
  const others = accounts.filter((other) => other.account_id !== account.account_id);
  const orphans = account.grants
    .filter((grant) => grant.level === "owner")
    .map((grant) => grant.library)
    .filter((slug) => !others.some((other) => !other.removed && other.grants.some((grant) => grant.library === slug && grant.level === "owner")));
  const candidates = others.filter((other) => usable(other)).sort((a, b) => Number(b.account_id === viewerId) - Number(a.account_id === viewerId));
  const viewerThere = candidates.some((other) => other.account_id === viewerId);
  const [chosen, setChosen] = useState<Record<string, string>>(() => Object.fromEntries(orphans.map((slug) => [slug, viewerThere && viewerId !== undefined ? viewerId : ""])));
  const complete = orphans.every((slug) => (chosen[slug] ?? "") !== "");

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!complete) return;
    const new_owners = orphans.map((library) => ({ library, account_id: chosen[library] ?? "" }));
    remove.mutate({ id: account.account_id, ...(new_owners.length > 0 ? { new_owners } : {}) }, { onSuccess: onRemoved });
  };

  return (
    <Dialog title={t("person.removeAsk", { name: account.name })} onClose={onClose}>
      <form onSubmit={submit} className="mt-4 flex flex-col gap-3.5">
        <p>{t("person.removeLead")}</p>
        {orphans.map((slug) => {
          const library = libraries.find((candidate) => candidate.slug === slug)?.name ?? slug;
          return (
            <Field key={slug} label={t("person.newOwner", { library })}>
              {(props) => (
                <select {...props} className={inputClass} value={chosen[slug] ?? ""} onChange={(event) => setChosen({ ...chosen, [slug]: event.target.value })}>
                  <option value="">{t("person.choose")}</option>
                  {candidates.map((other) => (
                    <option key={other.account_id} value={other.account_id} translate="no">
                      {other.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          );
        })}
        <p className="text-muted">{t("person.removeStays")}</p>
        <ErrorText error={remove.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="bad" disabled={!complete || remove.isPending}>
            {t("person.removeNow", { name: account.name })}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
