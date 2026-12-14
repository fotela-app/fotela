import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useAccounts, useFamily, useInvitations, useLibraries, useSession } from "../../api/queries";
import type { FamilyMember, Invitation, Library, ManagedAccount } from "../../api/shapes";
import { formatDay, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { LoadingPage } from "../../shell/states";
import { Button } from "../../ui";
import { InvitationPanel } from "./InvitationPanel";
import { InviteDialog } from "./InviteDialog";
import { relationWord } from "./relation";

const rowClass = "flex min-w-0 items-center gap-3 border-b border-line py-3";
const pill = "rounded-full bg-tint px-2 text-sm text-tint-ink";

/** The first letters of the first two words of a name, in capitals. */
function initials(name: string): string {
  return name
    .split(/\s+/)
    .filter((word) => word !== "")
    .slice(0, 2)
    .map((word) => Array.from(word)[0]!.toUpperCase())
    .join("");
}

function Avatar({ name }: { name: string }) {
  return (
    <span aria-hidden="true" translate="no" className="flex size-10 shrink-0 items-center justify-center rounded-full bg-tint text-sm font-semibold text-tint-ink">
      {initials(name)}
    </span>
  );
}

function Row({ name, nameId, own, line, state }: { name: string; nameId?: string; own?: boolean; line: string; state?: string | null }) {
  return (
    <>
      <Avatar name={name} />
      <div className="min-w-0 flex-1">
        <p className="break-words">
          <span id={nameId} translate="no">
            {name}
          </span>
          {own ? <> {t("family.you")}</> : null}
        </p>
        {line !== "" && <p className="break-words text-sm text-muted">{line}</p>}
      </div>
      {state != null && <span className={`${pill} shrink-0`}>{state}</span>}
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
  if (account.ends !== undefined && Date.parse(account.ends) > Date.now() && !account.disabled) return t("family.ends", { date: formatDay(account.ends) ?? account.ends });
  if (account.disabled || account.ends !== undefined) return t("family.off");
  return null;
}

function WithoutAccount({ members }: { members: FamilyMember[] }) {
  if (members.length === 0) return null;
  return (
    <section className="flex w-full min-w-0 flex-col gap-1">
      <h2 className="text-lg font-semibold">{t("family.withoutAccount")}</h2>
      <p className="text-muted">{t("family.withoutAccountLead")}</p>
      <ul>
        {members.map((member) => {
          const parts = [relationWord(member.relation, member.gender), member.memorial ? t("family.inMemory") : null].filter((part): part is string => part !== null);
          return (
            <li key={member.member_id} className={rowClass}>
              <Row name={member.name} line={parts.join(t("family.dot"))} />
            </li>
          );
        })}
      </ul>
    </section>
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

  const accountRow = (account: ManagedAccount) => {
    const member = members.find((candidate) => candidate.account_id === account.account_id);
    const relation = relationWord(member?.relation, member?.gender);
    const line = [relation, seesLine(account, known)].filter((part): part is string => part !== null).join(t("family.dot"));
    return (
      <li key={account.account_id}>
        <Link to="/family/$accountId" params={{ accountId: account.account_id }} aria-labelledby={`name-${account.account_id}`} className={`${rowClass} hover:bg-tint`}>
          <Row name={account.name} nameId={`name-${account.account_id}`} own={account.account_id === ownId} line={line} state={accountState(account)} />
        </Link>
      </li>
    );
  };

  return (
    <>
      <Button variant="go" onClick={() => setInviting(true)}>
        {t("family.invite")}
      </Button>
      <ul className="w-full min-w-0">
        {live.map((invitation) => (
          <li key={invitation.link_id}>
            <button type="button" onClick={() => setOpened(invitation.link_id)} className={`${rowClass} w-full text-left hover:bg-tint`}>
              <Row
                name={invitation.name}
                line={seesLine(invitation, known)}
                state={invitation.ends !== undefined ? t("family.invited", { date: formatDay(invitation.ends) ?? invitation.ends }) : t("family.invitedOpen")}
              />
            </button>
          </li>
        ))}
        {present.map(accountRow)}
        {gone.map(accountRow)}
      </ul>
      <WithoutAccount members={members.filter((member) => !member.has_account)} />
      {inviting && <InviteDialog onClose={() => setInviting(false)} />}
      {opened !== null && <InvitationPanel linkId={opened} onClose={() => setOpened(null)} />}
    </>
  );
}

/** The people a member is connected to, with nothing to press. */
function MemberList() {
  const family = useFamily();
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
  return (
    <>
      {connected.length > 0 && (
        <ul className="w-full min-w-0">
          {connected.map((member) => (
            <li key={member.member_id} className={rowClass}>
              <Row name={member.name} line={relationWord(member.relation, member.gender) ?? ""} />
            </li>
          ))}
        </ul>
      )}
      {connected.length === 0 && without.length === 0 && <p>{t("family.nobody")}</p>}
      <WithoutAccount members={without} />
    </>
  );
}

export function Family() {
  const session = useSession();
  const administrator = useAdministrator();
  if (session.data === undefined) return session.isError ? <main className="p-4"><ErrorText error={session.error} /></main> : <LoadingPage />;
  return (
    <main className="flex min-w-0 flex-col items-start gap-4 p-4">
      <div className="min-w-0">
        <h1 className="break-words text-2xl font-semibold">{t("family.title")}</h1>
        {administrator && <p className="break-words text-muted">{t("family.lead")}</p>}
      </div>
      <div className="flex w-full min-w-0 flex-col items-start gap-4">{administrator ? <AdministratorList /> : <MemberList />}</div>
    </main>
  );
}
