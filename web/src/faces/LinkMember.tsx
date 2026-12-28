// Who a person in photos is: the members of the family, filtered by what is typed, or someone new made from it.
import { useId, useState } from "react";
import { useFamily, useMakeMember, useOp } from "../api/queries";
import type { NamedPerson } from "../api/shapes";
import { t } from "../i18n";
import { Avatar } from "../screens/family/Avatar";
import { relationWord } from "../screens/family/relation";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog, inputClass } from "../ui";

export function LinkMember({ slug, person, onClose }: { slug: string; person: NamedPerson; onClose(): void }) {
  const id = useId();
  const family = useFamily();
  const make = useMakeMember();
  const op = useOp(slug);
  const [text, setText] = useState("");
  const wanted = text.trim().toLocaleLowerCase();
  const members = (family.data?.members ?? []).filter((one) => wanted === "" || one.name.toLocaleLowerCase().includes(wanted));
  const typed = text.trim();
  const isNew = typed !== "" && !(family.data?.members ?? []).some((one) => one.name.toLocaleLowerCase() === wanted);
  const busy = op.isPending || make.isPending;
  async function link(memberId: string) {
    try {
      await op.mutateAsync({ op: "person.link", args: { person_id: person.person_id, member_id: memberId } });
    } catch {
      return; // the error shows under the list
    }
    onClose();
  }
  async function linkNew() {
    let memberId: string | undefined;
    try {
      memberId = (await make.mutateAsync({ name: typed }))?.member.member_id;
    } catch {
      return; // the error shows under the list
    }
    if (memberId !== undefined) await link(memberId);
  }
  const row = "flex min-h-11 w-full min-w-0 cursor-pointer items-center gap-3 rounded-[7px] border-0 px-2.25 py-0.75 text-left text-base hover:bg-hover rail:pointer-fine:min-h-9.5";
  return (
    <Dialog title={t("faces.whoIs", { name: person.name })} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-3">
        <label htmlFor={`${id}-filter`} className="font-semibold">
          {t("faces.filter")}
        </label>
        <input id={`${id}-filter`} autoComplete="off" autoFocus translate="no" className={inputClass} value={text} onChange={(event) => setText(event.target.value)} />
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {members.map((member) => {
            const word = relationWord(member.relation, member.gender);
            const current = person.member?.member_id === member.member_id;
            return (
              <li key={member.member_id}>
                <button
                  type="button"
                  disabled={busy}
                  aria-current={current ? "true" : undefined}
                  onClick={() => void link(member.member_id)}
                  className={`${row} ${current ? "bg-tint text-tint-ink" : "bg-transparent text-ink"}`}
                >
                  <Avatar name={member.name} memberId={member.member_id} picture={member.has_picture} />
                  <span translate="no" className="min-w-0 flex-1 break-words">
                    {member.name}
                  </span>
                  <span className="text-xs text-muted">{[word, member.has_account ? null : t("faces.noAccount")].filter((part) => part !== null).join(t("family.dot"))}</span>
                </button>
              </li>
            );
          })}
          {isNew ? (
            <li>
              <button type="button" disabled={busy} onClick={() => void linkNew()} className={`${row} bg-transparent text-ink`}>
                <span className="min-w-0 flex-1 break-words">{t("faces.someoneNew", { name: typed })}</span>
              </button>
            </li>
          ) : null}
        </ul>
        <ErrorText error={op.error ?? make.error} />
        <div className="flex justify-end">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
        </div>
      </div>
    </Dialog>
  );
}
