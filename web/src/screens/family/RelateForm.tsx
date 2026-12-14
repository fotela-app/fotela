import { type FormEvent, useState } from "react";
import { useFamily, useRelate, useSession } from "../../api/queries";
import type { Family, FamilyMember } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Field, inputClass } from "../../ui";

export type Kind = "parent" | "partner" | "sibling" | "friend" | "relative";
/** What a member is to another, as the sentence says it; "" is not set. */
export type Role = "" | "parent" | "child" | Exclude<Kind, "parent">;

/** The kinds a person chooses from, in the order they are shown. */
export const ROLES: Exclude<Role, "">[] = ["parent", "child", "partner", "sibling", "relative", "friend"];

/** What `member` is to `other` by the facts: "parent" when they are `other`'s parent, "child" when `other`'s child. */
export function roleIn(family: Family | undefined, member: string, other: string): { role: Role; fact?: Family["relations"][number] } {
  const fact = family?.relations.find((one) => (one.a === member && one.b === other) || (one.a === other && one.b === member));
  if (fact === undefined) return { role: "" };
  if (fact.kind === "parent") return { role: fact.a === member ? "parent" : "child", fact };
  return { role: fact.kind as Role, fact };
}

/** The fact that says `role` of `member` to `other`, in the server's terms: `parent` has the parent as `a`. */
export function factOf(role: Exclude<Role, "">, member: string, other: string): { kind: Kind; a: string; b: string } {
  if (role === "parent") return { kind: "parent", a: member, b: other };
  if (role === "child") return { kind: "parent", a: other, b: member };
  return { kind: role, a: member, b: other };
}

/**
 * Whether "You" is someone to relate to: only a session with an account has a member of its own (an open server, or
 * one started with --no-login, has none, and the server refuses "me" there).
 */
export function useHasAccount(): boolean {
  return useSession().data?.account !== undefined;
}

/** Who a sentence starts relating to: "me" with an account, else the first other member, else "" (no one). */
export function firstOther(hasAccount: boolean, others: FamilyMember[]): string {
  return hasAccount ? "me" : (others[0]?.member_id ?? "");
}

/** The two selects of the sentence, each with its own label; nothing when there is no one to relate to. */
export function RelateSentence({
  name,
  others,
  other,
  role,
  onOther,
  onRole,
  me = true,
}: {
  name: string;
  others: FamilyMember[];
  other: string;
  role: Role;
  onOther: (other: string) => void;
  onRole: (role: Role) => void;
  /** Whether "You" is offered. */
  me?: boolean;
}) {
  if (other === "") return null;
  return (
    <div className="flex min-w-0 flex-wrap items-end gap-3">
      <Field label={t("relate.other")}>
        {(props) => (
          <select {...props} className={`${inputClass} w-auto`} value={other} onChange={(event) => onOther(event.target.value)}>
            {me ? <option value="me">{t("relate.you")}</option> : null}
            {others.map((one) => (
              <option key={one.member_id} value={one.member_id} translate="no">
                {one.name}
              </option>
            ))}
          </select>
        )}
      </Field>
      <Field label={t(other === "me" ? "relate.asYour" : "relate.as", { name })}>
        {(props) => (
          <select {...props} className={`${inputClass} w-auto`} value={role} onChange={(event) => onRole(event.target.value as Role)}>
            <option value="parent">{t("relate.parent")}</option>
            <option value="child">{t("relate.child")}</option>
            <option value="partner">{t("relate.partner")}</option>
            <option value="sibling">{t("relate.sibling")}</option>
            <option value="relative">{t("relate.relative")}</option>
            <option value="friend">{t("relate.friend")}</option>
            <option value="">{t("relate.notSet")}</option>
          </select>
        )}
      </Field>
    </div>
  );
}

/** The members the viewer may name as the other end: everyone but `member` and the viewer's own (that is "You"). */
export function othersOf(family: Family | undefined, member?: string): FamilyMember[] {
  return (family?.members ?? []).filter((one) => one.member_id !== member && one.member_id !== family?.me);
}

/**
 * Makes the facts say `role` of `member` to `other` ("me" or a member id): nothing when they already do, otherwise the
 * fact there taken back first, then the new one said unless `role` is "".
 */
export async function sendRole(
  relate: ReturnType<typeof useRelate>,
  family: Family | undefined,
  member: string,
  other: string,
  role: Role,
): Promise<void> {
  const there = roleIn(family, member, other === "me" ? (family?.me ?? "me") : other);
  if (role === there.role) return;
  if (there.fact !== undefined) await relate.mutateAsync({ kind: there.fact.kind as Kind, a: there.fact.a, b: there.fact.b, remove: true });
  if (role !== "") await relate.mutateAsync(factOf(role, member, other));
}

/** Says how `member` is related to one other person, or takes it back. */
export function RelateForm({ member, onDone }: { member: FamilyMember; onDone?: () => void }) {
  const family = useFamily();
  const relate = useRelate();
  const hasAccount = useHasAccount();
  const others = othersOf(family.data, member.member_id);
  // `null` until chosen: then whoever the sentence starts with.
  const [picked, setOther] = useState<string | null>(null);
  const other = picked ?? firstOther(hasAccount, others);
  const [chosen, setChosen] = useState<Role | null>(null);
  const target = other === "me" ? (family.data?.me ?? "me") : other;
  const there = roleIn(family.data, member.member_id, target);
  const role = chosen ?? there.role;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (other === "") return;
    try {
      await sendRole(relate, family.data, member.member_id, other, role);
    } catch {
      return; // `relate.error` says why
    }
    onDone?.();
  };

  return (
    <form onSubmit={(event) => void submit(event)} className="flex min-w-0 flex-col gap-3">
      <RelateSentence
        name={member.name}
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
      <ErrorText error={relate.error} />
      <div>
        <Button type="submit" disabled={relate.isPending}>
          {t("relate.save")}
        </Button>
      </div>
    </form>
  );
}
