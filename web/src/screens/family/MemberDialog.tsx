import { type FormEvent, useState } from "react";
import { useChangeMember, useFamily, useMakeMember, useRelate, useRemoveMember } from "../../api/queries";
import type { FamilyMember } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog, Field, inputClass } from "../../ui";
import { factOf, firstOther, othersOf, RelateSentence, roleIn, type Role, sendRole, useHasAccount } from "./RelateForm";

/** A person without an account: made, changed, related and removed. */
export function MemberDialog({ member, onClose }: { member?: FamilyMember; onClose: () => void }) {
  const family = useFamily();
  const make = useMakeMember();
  const change = useChangeMember();
  const relate = useRelate();
  const remove = useRemoveMember();
  const [name, setName] = useState(member?.name ?? "");
  const [gender, setGender] = useState(member?.gender ?? "");
  const [memorial, setMemorial] = useState(member?.memorial ?? false);
  const hasAccount = useHasAccount();
  const others = othersOf(family.data, member?.member_id);
  // `null` until chosen: then whoever the sentence starts with.
  const [picked, setOther] = useState<string | null>(null);
  const other = picked ?? firstOther(hasAccount, others);
  // `null` until chosen: what the facts say between the member and the other.
  const [chosen, setChosen] = useState<Role | null>(null);
  const role = chosen ?? (member === undefined || other === "" ? "" : roleIn(family.data, member.member_id, other === "me" ? (family.data?.me ?? "me") : other).role);
  const [made, setMade] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const failed = make.error ?? change.error ?? relate.error;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const clean = name.trim();
    const said = gender === "female" || gender === "male" ? gender : null;
    try {
      if (member === undefined) {
        // Made once: a second press after a refusal goes on from the member already made.
        let id = made;
        if (id === null) {
          const answer = await make.mutateAsync(said === null ? { name: clean } : { name: clean, gender: said });
          if (answer === null) return;
          id = answer.member.member_id;
          setMade(id);
        }
        if (role !== "" && other !== "") await relate.mutateAsync(factOf(role, id, other));
        if (memorial) await change.mutateAsync({ id, memorial: true });
      } else {
        const fields: { id: string; name?: string; gender?: "female" | "male" | null; memorial?: boolean } = { id: member.member_id };
        if (clean !== member.name) fields.name = clean;
        if (said !== (member.gender ?? null)) fields.gender = said;
        if (memorial !== member.memorial) fields.memorial = memorial;
        if (Object.keys(fields).length > 1) await change.mutateAsync(fields);
        if (other !== "") await sendRole(relate, family.data, member.member_id, other, role);
      }
    } catch {
      return; // `failed` says why
    }
    onClose();
  };

  if (member !== undefined && asking) {
    return (
      <Dialog title={t("relate.title")} onClose={onClose}>
        <div className="mt-4 flex min-w-0 flex-col gap-3.5">
          <p className="break-words">{t("relate.removeAsk", { name: member.name })}</p>
          <ErrorText error={remove.error} />
          <div className="flex flex-wrap justify-end gap-3">
            <Button onClick={() => setAsking(false)}>{t("common.cancel")}</Button>
            <Button variant="bad" disabled={remove.isPending} onClick={() => remove.mutate(member.member_id, { onSuccess: onClose })}>
              {t("relate.remove")}
            </Button>
          </div>
        </div>
      </Dialog>
    );
  }

  const busy = make.isPending || change.isPending || relate.isPending;
  return (
    <Dialog title={member === undefined ? t("relate.addSomeone") : t("relate.title")} onClose={onClose}>
      <form onSubmit={(event) => void submit(event)} className="mt-4 flex flex-col gap-3.5">
        <Field label={t("relate.name")}>
          {(props) => (
            <input {...props} className={inputClass} value={name} onChange={(event) => setName(event.target.value)} minLength={1} maxLength={64} autoComplete="off" required />
          )}
        </Field>
        <Field label={t("relate.gender")}>
          {(props) => (
            <select {...props} className={inputClass} value={gender} onChange={(event) => setGender(event.target.value)}>
              <option value="female">{t("relate.woman")}</option>
              <option value="male">{t("relate.man")}</option>
              <option value="">{t("relate.notSaid")}</option>
            </select>
          )}
        </Field>
        <div className="flex min-w-0 flex-col gap-1">
          <label className="flex min-h-11 min-w-0 items-center gap-3">
            <input type="checkbox" className="size-5" checked={memorial} onChange={(event) => setMemorial(event.target.checked)} />
            <span>{t("relate.memorial")}</span>
          </label>
          <p className="text-sm text-muted">{t("relate.memorialHint")}</p>
        </div>
        <RelateSentence
          name={name.trim()}
          others={others}
          me={hasAccount}
          other={other}
          role={role}
          onOther={(next) => {
            setOther(next);
            setChosen(null);
          }}
          onRole={setChosen}
        />
        <ErrorText error={failed} />
        <div className="flex flex-wrap justify-end gap-3">
          {member !== undefined && (
            <Button variant="bad" onClick={() => setAsking(true)}>
              {t("relate.remove")}
            </Button>
          )}
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={busy}>
            {t("relate.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
