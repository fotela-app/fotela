import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useAccounts, useFamily, useGroups, useInvitations, useLibraries, useOwnMember, useSession } from "../../api/queries";
import type { FamilyMember, Group, Invitation, Library, ManagedAccount } from "../../api/shapes";
import { formatEndDay, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { LoadingPage } from "../../shell/states";
import { Button, Group as Section, NextIcon, PageBar, Rows } from "../../ui";
import { Avatar } from "./Avatar";
import { GroupDialog } from "./GroupDialog";
import { InvitationPanel } from "./InvitationPanel";
import { InviteDialog } from "./InviteDialog";
import { MemberDialog } from "./MemberDialog";
import { useHasAccount } from "./RelateForm";
import { relationWord } from "./relation";

/** A row that is pressed. Its focus ring goes inside it: the box of rows cuts off what is drawn outside. */
const press = "flex min-h-12 w-full min-w-0 items-center gap-3 px-3.5 py-2 hover:bg-hover focus-visible:rounded-[11px] focus-visible:-outline-offset-2";

/** One person in a list: the picture, the name with the relation beneath, the state, and an arrow when it opens something. */
function Row({ name, nameId, own, line, state, member, arrow = false }: { name: string; nameId?: string; own?: boolean; line: string; state?: string | null; member?: FamilyMember; arrow?: boolean }) {
  return (
    <>
      <Avatar name={name} memberId={member?.member_id} picture={member?.has_picture} size={28} />
      <div className="min-w-0 flex-1">
        <p className="break-words font-semibold">
          <span id={nameId} translate="no">
            {name}
          </span>
          {own ? <> {t("family.you")}</> : null}
        </p>
        {line !== "" && <p className="break-words text-xs text-muted">{line}</p>}
        {state != null && <p className="break-words text-sm text-muted">{state}</p>}
      </div>
      {arrow ? <NextIcon size={14} /> : null}
    </>
  );
}

/** What an account or an invitation can see. */
function seesLine(account: Pick<ManagedAccount, "role" | "grants">, libraries: Library[]): string {
  if (account.role === "administrator") return t("family.administratorSees");
  if (account.grants.length === 0) return t("family.noLibrary");
  if (account.grants.length > 1) return t("family.libraryCount", { count: account.grants.length });
  const grant = account.grants[0]!;
  const library = libraries.find((candidate) => candidate.slug === grant.library)?.name ?? grant.library;
  return grant.level === "owner" ? t("family.owner", { library }) : grant.level === "writer" ? t("family.canAdd", { library }) : t("family.canView", { library });
}

function accountState(account: ManagedAccount): string | null {
  if (account.removed) return t("family.removed");
  if (account.ends !== undefined && Date.parse(account.ends) > Date.now() && !account.disabled) return t("family.ends", { date: formatEndDay(account.ends) ?? account.ends });
  if (account.disabled || account.ends !== undefined) return t("family.off");
  return null;
}

function WithoutAccount({ members, canAdd }: { members: FamilyMember[]; canAdd: boolean }) {
  const family = useFamily();
  const own = useOwnMember();
  const hasAccount = useHasAccount();
  // `null` is a new person; a member is that person.
  const [opened, setOpened] = useState<FamilyMember | null | undefined>(undefined);
  if (members.length === 0 && !canAdd) return null;
  const add = async () => {
    // A person with no member of their own gets one first: the people they add are related to it. Without an account
    // (an open server, --no-login) there is no own member to make.
    if (hasAccount && family.data?.me === undefined) {
      try {
        await own.mutateAsync();
      } catch {
        return; // `own.error` says why
      }
    }
    setOpened(null);
  };
  return (
    <Section title={t("family.withoutAccount")}>
      <p className="px-1 text-sm text-muted">{t("family.withoutAccountLead")}</p>
      {members.length > 0 && (
        <Rows list>
          {members.map((member) => {
            const parts = [relationWord(member.relation, member.gender), member.memorial ? t("family.inMemory") : null].filter((part): part is string => part !== null);
            return (
              <li key={member.member_id} className="flex min-h-12 min-w-0">
                <button type="button" onClick={() => setOpened(member)} className={`${press} text-left`}>
                  <Row name={member.name} member={member} line={parts.join(t("family.dot"))} arrow />
                </button>
              </li>
            );
          })}
        </Rows>
      )}
      {canAdd && (
        <div className="flex min-w-0 flex-col items-start gap-2">
          <Button onClick={() => void add()} disabled={own.isPending}>
            {t("relate.addWithout")}
          </Button>
          <ErrorText error={own.error} />
        </div>
      )}
      {opened !== undefined && <MemberDialog member={opened ?? undefined} onClose={() => setOpened(undefined)} />}
    </Section>
  );
}

const toggle = "rounded-full border border-line px-3 py-1 min-h-11 rail:pointer-fine:min-h-8";

/** The group buttons above the list; pressing one shows only its members. */
function Filters({ total, selected, onSelect, administrator }: { total: number; selected: string | null; onSelect: (id: string | null) => void; administrator: boolean }) {
  const groups = useGroups();
  const [editing, setEditing] = useState<Group | null | undefined>(undefined);
  const all = groups.data ?? [];
  if (all.length === 0 && !administrator) return null;
  const current = all.find((group) => group.group_id === selected);
  const style = (pressed: boolean) => `${toggle} ${pressed ? "bg-tint text-tint-ink" : ""}`;
  return (
    <>
      <fieldset aria-label={t("groups.filterLabel")} className="flex min-w-0 flex-wrap gap-2">
        <button type="button" aria-pressed={current === undefined} className={style(current === undefined)} onClick={() => onSelect(null)}>
          {t("groups.everyone")} <span data-format>{total}</span>
        </button>
        {all.map((group) => (
          <button key={group.group_id} type="button" aria-pressed={current === group} className={style(current === group)} onClick={() => onSelect(group.group_id)}>
            <span translate="no">{group.name}</span> <span data-format>{group.members.length}</span>
          </button>
        ))}
        {administrator && (
          <button type="button" className={toggle} onClick={() => setEditing(null)}>
            {t("groups.newGroup")}
          </button>
        )}
      </fieldset>
      {current !== undefined && (
        <div className="flex min-w-0 flex-wrap items-center gap-3">
          <p className="min-w-0 break-words text-sm text-muted">{t("groups.note", { name: current.name })}</p>
          {administrator && <Button onClick={() => setEditing(current)}>{t("groups.editGroup")}</Button>}
        </div>
      )}
      {editing !== undefined && <GroupDialog group={editing ?? undefined} onClose={() => setEditing(undefined)} />}
    </>
  );
}

/** Everyone with an account and every live invitation, for an administrator. */
function AdministratorList() {
  const accounts = useAccounts();
  const invitations = useInvitations();
  const libraries = useLibraries();
  const family = useFamily();
  const session = useSession();
  const [inviting, setInviting] = useState(false);
  const [opened, setOpened] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const groups = useGroups();

  const failed = [accounts, invitations, family].find((read) => read.isError && read.data === undefined);
  if (failed) {
    return (
      <>
        <ErrorText error={failed.error} />
        <Button onClick={() => void failed.refetch()}>{t("common.tryAgain")}</Button>
      </>
    );
  }
  if (accounts.data === undefined || invitations.data === undefined || family.data === undefined) return <output className="text-muted">{t("common.loading")}</output>;

  const ownId = session.data?.account?.account_id;
  const known = libraries.data ?? [];
  const live = invitations.data.filter((invitation: Invitation) => invitation.state === "live").sort((a, b) => Date.parse(b.created) - Date.parse(a.created));
  const present = accounts.data.filter((account) => !account.removed);
  const gone = accounts.data.filter((account) => account.removed);
  const members = family.data.members;
  const chosen = (groups.data ?? []).find((group) => group.group_id === selected);
  const inGroup = (id: string) => chosen === undefined || chosen.members.some((member) => member.account_id === id);
  const without = members.filter((member) => !member.has_account);

  const accountRow = (account: ManagedAccount) => {
    const member = members.find((candidate) => candidate.account_id === account.account_id);
    const relation = relationWord(member?.relation, member?.gender);
    const line = [relation, seesLine(account, known)].filter((part): part is string => part !== null).join(t("family.dot"));
    return (
      <li key={account.account_id} className="flex min-h-12 min-w-0">
        <Link to="/family/$accountId" params={{ accountId: account.account_id }} aria-labelledby={`name-${account.account_id}`} className={press}>
          <Row name={account.name} member={member} nameId={`name-${account.account_id}`} own={account.account_id === ownId} line={line} state={accountState(account)} arrow />
        </Link>
      </li>
    );
  };

  const rows = [
    ...(chosen === undefined
      ? live.map((invitation) => (
          <li key={invitation.link_id} className="flex min-h-12 min-w-0">
            <button type="button" onClick={() => setOpened(invitation.link_id)} className={`${press} text-left`}>
              <Row
                name={invitation.name}
                line={seesLine(invitation, known)}
                state={invitation.ends !== undefined ? t("family.invited", { date: formatEndDay(invitation.ends) ?? invitation.ends }) : t("family.invitedOpen")}
                arrow
              />
            </button>
          </li>
        ))
      : []),
    ...present.filter((account) => inGroup(account.account_id)).map(accountRow),
    ...gone.filter((account) => inGroup(account.account_id)).map(accountRow),
  ];

  return (
    <>
      <div className="flex min-w-0 flex-col items-start gap-3">
        <Button variant="go" onClick={() => setInviting(true)}>
          {t("family.invite")}
        </Button>
        <Filters total={accounts.data.length + without.length} selected={selected} onSelect={setSelected} administrator />
      </div>
      {rows.length > 0 && (
        <Section>
          <Rows list>{rows}</Rows>
        </Section>
      )}
      {chosen === undefined && <WithoutAccount members={without} canAdd />}
      {inviting && <InviteDialog onClose={() => setInviting(false)} />}
      {opened !== null && <InvitationPanel linkId={opened} onClose={() => setOpened(null)} />}
    </>
  );
}

/** The people a member is connected to, with nothing to press. */
function MemberList() {
  const family = useFamily();
  const groups = useGroups();
  const [selected, setSelected] = useState<string | null>(null);
  if (family.isError && family.data === undefined) {
    return (
      <>
        <ErrorText error={family.error} />
        <Button onClick={() => void family.refetch()}>{t("common.tryAgain")}</Button>
      </>
    );
  }
  if (family.data === undefined) return <output className="text-muted">{t("common.loading")}</output>;
  const { me, members } = family.data;
  const connected = members.filter((member) => member.has_account && member.member_id !== me);
  const without = members.filter((member) => !member.has_account);
  const chosen = (groups.data ?? []).find((group) => group.group_id === selected);
  const shown = chosen === undefined ? connected : connected.filter((member) => chosen.members.some((inside) => inside.account_id === member.account_id));
  return (
    <>
      <div className="flex min-w-0 flex-col items-start gap-3">
        <Filters total={connected.length + without.length} selected={selected} onSelect={setSelected} administrator={false} />
      </div>
      {shown.length > 0 && (
        <Section>
          <Rows list>
            {shown.map((member) => (
              <li key={member.member_id} className="flex min-h-12 min-w-0 items-center gap-3 px-3.5 py-2">
                <Row name={member.name} member={member} line={relationWord(member.relation, member.gender) ?? ""} />
              </li>
            ))}
          </Rows>
        </Section>
      )}
      {connected.length === 0 && without.length === 0 && <p className="px-1 text-muted">{t("family.nobody")}</p>}
      {chosen === undefined && <WithoutAccount members={without} canAdd={me !== undefined} />}
    </>
  );
}

export function Family() {
  const session = useSession();
  const administrator = useAdministrator();
  if (session.data === undefined) return session.isError ? <main className="p-4"><ErrorText error={session.error} /></main> : <LoadingPage />;
  return (
    <main>
      <PageBar heading={{ title: t("family.title") }} />
      <div className="mx-auto flex w-full max-w-160 min-w-0 flex-col gap-5.5 px-3.5 pt-2 pb-10 rail:px-6">
        {administrator && <p className="break-words text-muted">{t("family.lead")}</p>}
        {administrator ? <AdministratorList /> : <MemberList />}
      </div>
    </main>
  );
}
