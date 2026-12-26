import { Link } from "@tanstack/react-router";
import { type FormEvent, type ReactNode, useId, useState } from "react";
import {
  useAccountDevices,
  useAccounts,
  useAlbums,
  useChangeAccount,
  useFamily,
  useLibraries,
  useOp,
  useRevokeAccountDevice,
  useSession,
} from "../../api/queries";
import type { FamilyMember, Library, ManagedAccount } from "../../api/shapes";
import { formatDates, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { endAfterDays, localDay, startOfLocalDay, tomorrowDay } from "../../sharing/ends";
import { useAdministrator } from "../../shell/SettingsFrame";
import { ErrorPage, LoadingPage, NotFound } from "../../shell/states";
import { Button, Field, inputClass } from "../../ui";
import { AdministratorDialog } from "./AdministratorDialog";
import { Avatar } from "./Avatar";
import { InPhotos } from "./InPhotos";
import { RelateForm } from "./RelateForm";
import { relationWord } from "./relation";
import { RemoveDialog, usable } from "./RemoveDialog";
import { ResetLinkDialog } from "./ResetLinkDialog";

/** A day of an instant, as the language writes it. */
const day = (instant: string): string => formatDates(instant.slice(0, 10), instant.slice(0, 10)) || instant;
/** An end is an instant: its day on the browser's calendar. */
const endDay = (instant: string): string => {
  const local = localDay(Date.parse(instant));
  return formatDates(local, local) || instant;
};

function Section({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className="grid min-w-0 gap-3 border-t border-line pt-5 sm:grid-cols-[11rem_minmax(0,1fr)]">
      <h2 id={id} className="text-base font-semibold">
        {title}
      </h2>
      <div className="flex min-w-0 flex-col gap-4">{children}</div>
    </section>
  );
}

/** A line with what it is and what it does on the left, and its control on the right (below it when narrow). */
function Row({ title, hint, children }: { title: string; hint?: string; children?: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-wrap items-start justify-between gap-3">
      <div className="min-w-0 flex-1 basis-56">
        <p className="font-semibold">{title}</p>
        {hint ? <p className="text-sm text-muted">{hint}</p> : null}
      </div>
      <div className="flex min-w-0 flex-col items-start gap-2">{children}</div>
    </div>
  );
}

function Head({ account, relation, member }: { account: ManagedAccount; relation: string | null; member?: FamilyMember }) {
  const line = [relation, account.role === "administrator" ? t("person.administrator") : t("person.member"), t("person.joined", { date: day(account.created) })]
    .filter((part): part is string => part !== null)
    .join(" · ");
  return (
    <div className="flex min-w-0 items-center gap-4">
      <Avatar name={account.name} memberId={member?.member_id} picture={member?.has_picture} size={56} />
      <div className="min-w-0">
        <h1 className="break-words text-2xl font-semibold">
          <span translate="no">{account.name}</span>
          {account.removed ? null : (
            <small translate="no" className="ml-2 text-base font-normal text-muted">
              {account.login}
            </small>
          )}
        </h1>
        <p className="break-words text-muted">{line}</p>
      </div>
    </div>
  );
}

/** What the person is to the viewer, and the way to say it again. */
function Relationship({ account, member }: { account: ManagedAccount; member?: FamilyMember }) {
  const [changing, setChanging] = useState(false);
  if (member === undefined) return <p>{t("relate.notInFamily", { name: account.name })}</p>;
  const word = relationWord(member.relation, member.gender);
  return (
    <>
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-3">
        <p className="min-w-0 flex-1 basis-56 break-words">{word === null ? t("relate.notSet") : t("person.isYour", { name: member.name, word })}</p>
        {!changing && <Button onClick={() => setChanging(true)}>{t("person.change")}</Button>}
      </div>
      {changing && (
        <>
          <RelateForm member={member} onDone={() => setChanging(false)} />
          <div>
            <Button onClick={() => setChanging(false)}>{t("common.cancel")}</Button>
          </div>
        </>
      )}
    </>
  );
}

function LevelSelect({ label, value, onChange, disabled }: { label: string; value: string; onChange: (level: string) => void; disabled?: boolean }) {
  return (
    <select aria-label={label} className={`${inputClass} w-auto`} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)}>
      <option value="reader">{t("person.canView")}</option>
      <option value="writer">{t("person.canAdd")}</option>
    </select>
  );
}

function Grants({ account, libraries }: { account: ManagedAccount; libraries: Library[] }) {
  const change = useChangeAccount();
  const [pick, setPick] = useState("");
  const [level, setLevel] = useState("reader");
  const name = (slug: string) => libraries.find((library) => library.slug === slug)?.name ?? slug;
  const send = (grants: { library: string; level: string }[]) => change.mutate({ id: account.account_id, grants });
  const available = libraries.filter((library) => !account.grants.some((grant) => grant.library === library.slug));
  const chosen = available.find((library) => library.slug === pick)?.slug ?? available[0]?.slug;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {account.grants.map((grant) => (
        <div key={grant.library} className="flex min-w-0 flex-wrap items-center justify-between gap-3">
          <span translate="no" className="min-w-0 flex-1 basis-40 break-words font-semibold">
            {name(grant.library)}
          </span>
          {grant.level === "owner" ? (
            <span className="text-muted">{t("person.owner")}</span>
          ) : (
            <>
              <LevelSelect
                label={t("person.accessTo", { library: name(grant.library) })}
                value={grant.level}
                disabled={change.isPending}
                onChange={(next) => send(account.grants.map((one) => (one.library === grant.library ? { ...one, level: next } : one)))}
              />
              <Button
                disabled={change.isPending}
                aria-label={t("person.stopNamed", { library: name(grant.library) })}
                onClick={() => send(account.grants.filter((one) => one.library !== grant.library))}
              >
                {t("person.stop")}
              </Button>
            </>
          )}
        </div>
      ))}
      {chosen !== undefined ? (
        <div className="flex min-w-0 flex-col gap-2">
          <h3 className="text-base font-semibold">{t("person.shareAnother")}</h3>
          <div className="flex min-w-0 flex-wrap items-center gap-3">
            <select aria-label={t("person.libraryToShare")} className={`${inputClass} w-auto`} value={chosen} onChange={(event) => setPick(event.target.value)}>
              {available.map((library) => (
                <option key={library.slug} value={library.slug} translate="no">
                  {library.name}
                </option>
              ))}
            </select>
            <LevelSelect label={t("person.levelToShare")} value={level} onChange={setLevel} />
            <Button disabled={change.isPending} onClick={() => send([...account.grants, { library: chosen, level }])}>
              {t("person.share")}
            </Button>
          </div>
        </div>
      ) : null}
      <ErrorText error={change.error} />
    </div>
  );
}

/** The albums of one library that are shown to this account. */
function AlbumsOf({ library, accountId }: { library: Library; accountId: string }) {
  const albums = useAlbums(library.slug);
  const op = useOp(library.slug);
  const shown = (albums.data ?? []).filter((album) => album.people.some((one) => one.account_id === accountId));
  if (shown.length === 0) return null;
  return (
    <>
      {shown.map((album) => (
        <div key={album.album_id} className="flex min-w-0 flex-wrap items-center justify-between gap-3">
          <div className="min-w-0 flex-1 basis-40">
            <p translate="no" className="break-words font-semibold">
              {album.title}
            </p>
            <p className="break-words text-sm text-muted">{t("person.albumIn", { library: library.name })}</p>
          </div>
          <span className="text-muted">{t("person.canView")}</span>
          <Button
            disabled={op.isPending}
            aria-label={t("person.stopAlbum", { title: album.title })}
            onClick={() => op.mutate({ op: "album.revoke", args: { album_id: album.album_id, account_id: accountId } })}
          >
            {t("person.stop")}
          </Button>
          <ErrorText error={op.error} />
        </div>
      ))}
    </>
  );
}

function Devices({ accountId }: { accountId: string }) {
  const devices = useAccountDevices(accountId);
  const revoke = useRevokeAccountDevice(accountId);
  const list = devices.data;
  if (list === undefined) return devices.isError ? <ErrorText error={devices.error} /> : <output className="text-muted">{t("common.loading")}</output>;
  return (
    <>
      {list.length === 0 ? <p className="text-muted">{t("person.noDevices")}</p> : null}
      {list.map((device) => (
        <div key={device.device_id} className="flex min-w-0 flex-wrap items-center justify-between gap-3">
          <div className="min-w-0 flex-1 basis-40">
            <p translate="no" className="break-words font-semibold">
              {device.name}
            </p>
            <p className="break-words text-sm text-muted">
              {device.last_used !== undefined
                ? t("person.addedUsed", { added: day(device.created), used: day(device.last_used) })
                : t("person.added", { added: day(device.created) })}
            </p>
          </div>
          <Button
            disabled={revoke.isPending && revoke.variables === device.device_id}
            aria-label={t("person.signOutNamed", { name: device.name })}
            onClick={() => revoke.mutate(device.device_id)}
          >
            {t("person.signOut")}
          </Button>
        </div>
      ))}
      <ErrorText error={revoke.error} />
    </>
  );
}

function NameRow({ account }: { account: ManagedAccount }) {
  const change = useChangeAccount();
  const [name, setName] = useState(account.name);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const next = name.trim();
    if (next === account.name || next.length === 0) return;
    change.mutate({ id: account.account_id, name: next });
  };
  return (
    <form onSubmit={submit} className="flex min-w-0 flex-col gap-2">
      <Field label={t("person.name")}>
        {(props) => <input {...props} className={inputClass} value={name} onChange={(event) => setName(event.target.value)} minLength={1} maxLength={64} autoComplete="off" required />}
      </Field>
      <div>
        <Button type="submit" disabled={change.isPending}>
          {t("common.save")}
        </Button>
      </div>
      <ErrorText error={change.error} />
    </form>
  );
}

function EndsRow({ account, locked }: { account: ManagedAccount; locked: boolean }) {
  const change = useChangeAccount();
  const [choosing, setChoosing] = useState(false);
  const [date, setDate] = useState("");
  const [tomorrow] = useState(() => tomorrowDay());
  const send = (ends: string | null) => change.mutate({ id: account.account_id, ends }, { onSuccess: () => setChoosing(false) });
  const choice = choosing ? "date" : account.ends !== undefined ? "current" : "never";
  const pick = (value: string) => {
    if (value === "never") send(null);
    else if (value === "week") send(endAfterDays(7));
    else if (value === "month") send(endAfterDays(30));
    else if (value === "date") setChoosing(true);
  };
  return (
    <Row title={t("person.ends")} hint={t("person.endsHint")}>
      <select aria-label={t("person.ends")} className={`${inputClass} w-auto`} value={choice} disabled={locked || change.isPending} onChange={(event) => pick(event.target.value)}>
        {account.ends !== undefined ? <option value="current">{t("person.endsOn", { date: endDay(account.ends) })}</option> : null}
        <option value="never">{t("person.never")}</option>
        <option value="week">{t("person.inAWeek")}</option>
        <option value="month">{t("person.inAMonth")}</option>
        <option value="date">{t("person.onADate")}</option>
      </select>
      {choosing ? (
        <div className="flex min-w-0 flex-wrap items-center gap-3">
          <input aria-label={t("person.endDate")} type="date" className={`${inputClass} w-auto`} min={tomorrow} value={date} onChange={(event) => setDate(event.target.value)} />
          <Button disabled={date === "" || change.isPending} onClick={() => send(startOfLocalDay(date))}>
            {t("common.save")}
          </Button>
        </div>
      ) : null}
      <ErrorText error={change.error} />
    </Row>
  );
}

function RoleRow({ account, locked }: { account: ManagedAccount; locked: boolean }) {
  const change = useChangeAccount();
  // The select stays on the role the account has until the dialog's change is made.
  const [promoting, setPromoting] = useState(false);
  return (
    <Row title={t("person.role")} hint={t("person.roleHint")}>
      <select
        aria-label={t("person.role")}
        className={`${inputClass} w-auto`}
        value={account.role}
        disabled={locked || change.isPending}
        onChange={(event) => {
          if (event.target.value === "administrator") setPromoting(true);
          else change.mutate({ id: account.account_id, role: event.target.value });
        }}
      >
        <option value="member">{t("person.member")}</option>
        <option value="administrator">{t("person.administrator")}</option>
      </select>
      <ErrorText error={change.error} />
      {promoting ? <AdministratorDialog accountId={account.account_id} name={account.name} onClose={() => setPromoting(false)} /> : null}
    </Row>
  );
}

function TurnRow({ account, locked }: { account: ManagedAccount; locked: boolean }) {
  const change = useChangeAccount();
  return (
    <Row title={account.disabled ? t("person.turnOn") : t("person.turnOff")} hint={account.disabled ? t("person.turnOnHint") : t("person.turnOffHint")}>
      <Button disabled={(locked && !account.disabled) || change.isPending} onClick={() => change.mutate({ id: account.account_id, disabled: !account.disabled })}>
        {account.disabled ? t("person.turnOn") : t("person.turnOff")}
      </Button>
      <ErrorText error={change.error} />
    </Row>
  );
}

const hasEnded = (account: ManagedAccount): boolean => account.ends !== undefined && Date.parse(account.ends) <= Date.now();

/** `account` is an administrator, and no other administrator counts as the server counts one: usable and with no end,
 * so that time alone never leaves the server without one. */
const onlyAdministrator = (account: ManagedAccount, accounts: ManagedAccount[]): boolean =>
  account.role === "administrator" &&
  !accounts.some((other) => other.account_id !== account.account_id && other.role === "administrator" && usable(other) && other.ends === undefined);

export function FamilyPerson({ accountId }: { accountId: string }) {
  const administrator = useAdministrator();
  const session = useSession();
  const accounts = useAccounts({ enabled: administrator });
  const libraries = useLibraries();
  const family = useFamily({ enabled: administrator });
  const [resetting, setResetting] = useState(false);
  const [removing, setRemoving] = useState(false);

  if (session.data === undefined) return <LoadingPage />;
  if (!administrator) return <NotFound />;
  const list = accounts.data;
  if (list === undefined) return accounts.isError ? <ErrorPage error={accounts.error} onRetry={() => void accounts.refetch()} /> : <LoadingPage />;
  const account = list.find((one) => one.account_id === accountId);
  const service = session.data.sign_in?.name;
  if (account === undefined) return <NotFound />;

  const known = libraries.data ?? [];
  const viewerId = session.data.account?.account_id;
  const own = account.account_id === viewerId;
  const only = onlyAdministrator(account, list);
  const member = family.data?.members.find((one) => one.account_id === accountId);
  const relation = member ? relationWord(member.relation, member.gender) : null;
  const back = (
    <Link to="/family" className="inline-flex min-h-11 items-center text-muted hover:underline">
      {t("person.back")}
    </Link>
  );

  if (account.removed) {
    return (
      <main className="flex min-w-0 flex-col gap-6 p-4">
        {back}
        <Head account={account} relation={relation} member={member} />
        <p>{t("person.removedNote", { name: account.name })}</p>
      </main>
    );
  }

  const ended = hasEnded(account);
  return (
    <main className="flex min-w-0 flex-col gap-6 p-4">
      {back}
      <Head account={account} relation={relation} member={member} />
      {only ? <p role="note">{t("person.onlyAdmin", { name: account.name })}</p> : null}

      {own ? null : (
        <Section title={t("person.relationship")}>
          <Relationship account={account} member={member} />
        </Section>
      )}

      {member === undefined ? null : (
        <Section title={t("person.inPhotos")}>
          <InPhotos memberId={member.member_id} />
        </Section>
      )}

      <Section title={t("person.canSee")}>
        {account.role === "administrator" ? <p>{t("person.seesAll")}</p> : <Grants account={account} libraries={known} />}
        {known.map((library) => (
          <AlbumsOf key={library.slug} library={library} accountId={account.account_id} />
        ))}
      </Section>

      <Section title={t("person.devices")}>
        <Devices accountId={account.account_id} />
      </Section>

      <Section title={t("person.account")}>
        <NameRow key={account.name} account={account} />
        <RoleRow account={account} locked={only || own} />
        {account.outside === true ? (
          <Row title={t("account.password")} hint={t("outside.noReset", { name: service ?? t("outside.someService") })} />
        ) : (
          <Row title={t("person.resetTitle")} hint={t("person.resetHint")}>
            <Button disabled={account.disabled || ended} onClick={() => setResetting(true)}>
              {t("person.resetMake")}
            </Button>
          </Row>
        )}
        <EndsRow account={account} locked={only || own} />
      </Section>

      <Section title={t("person.leaving")}>
        {own ? (
          <p>
            {t("person.you")}{" "}
            <Link to="/settings/$section" params={{ section: "account" }} className="underline">
              {t("person.youLink")}
            </Link>
          </p>
        ) : (
          <>
            <TurnRow account={account} locked={only} />
            <Row title={t("person.removeTitle", { name: account.name })} hint={t("person.removeHint")}>
              <Button variant="bad" disabled={only} onClick={() => setRemoving(true)}>
                {t("person.removeButton")}
              </Button>
            </Row>
          </>
        )}
      </Section>

      {resetting ? <ResetLinkDialog accountId={account.account_id} name={account.name} onClose={() => setResetting(false)} /> : null}
      {removing ? (
        <RemoveDialog account={account} accounts={list} libraries={known} viewerId={viewerId} onClose={() => setRemoving(false)} onRemoved={() => setRemoving(false)} />
      ) : null}
    </main>
  );
}
