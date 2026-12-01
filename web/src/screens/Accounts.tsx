import { useNavigate } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useEffect, useState, useSyncExternalStore } from "react";
import { ApiError } from "../api/client";
import { useAccounts, useAddAccount, useChangeAccount, useLibraries, useSession } from "../api/queries";
import type { Library, ManagedAccount } from "../api/shapes";
import { ErrorText } from "../shell/ErrorText";
import { LoadingPage, UnreachablePage } from "../shell/states";
import { useCurrentLibrary } from "../shell/useCurrentLibrary";
import { t } from "../i18n";
import { Button, Dialog, Field, inputClass } from "../ui";
import { accountChange } from "./accountChange";

const WIDE = "(min-width: 600px)";

function subscribeWide(listener: () => void) {
  if (typeof window.matchMedia !== "function") return () => {};
  const query = window.matchMedia(WIDE);
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
}

function useWide(): boolean {
  return useSyncExternalStore(subscribeWide, () => typeof window.matchMedia !== "function" || window.matchMedia(WIDE).matches);
}

function roleText(role: string): string {
  return role === "administrator" ? t("accounts.administrator") : t("accounts.member");
}

function Grants({ account, libraries }: { account: ManagedAccount; libraries: Library[] }) {
  if (account.disabled) return <p>{t("accounts.disabledNote")}</p>;
  if (account.role === "administrator") return <p>{t("accounts.allLibraries")}</p>;
  if (account.grants.length === 0) return <p>{t("accounts.noLibrary")}</p>;
  return (
    <>
      {account.grants.map((grant) => {
        const library = libraries.find((candidate) => candidate.slug === grant.library)?.name ?? grant.library;
        const text =
          grant.level === "owner"
            ? t("accounts.owner", { library })
            : grant.level === "writer"
              ? t("accounts.writer", { library })
              : t("accounts.reader", { library });
        return (
          <p key={grant.library} className="break-words">
            {text}
          </p>
        );
      })}
    </>
  );
}

function Who({ account, own }: { account: ManagedAccount; own: boolean }) {
  return (
    <>
      <p className="break-words">
        <span translate="no">{account.name}</span>
        {own ? <> {t("accounts.you")}</> : null}
      </p>
      <p translate="no" className="break-words text-muted">
        {account.login}
      </p>
    </>
  );
}

function AccountList({
  accounts,
  libraries,
  ownId,
  onEdit,
}: {
  accounts: ManagedAccount[];
  libraries: Library[];
  ownId: string | undefined;
  onEdit: (account: ManagedAccount) => void;
}) {
  const wide = useWide();
  const edit = (account: ManagedAccount) => (
    <Button onClick={() => onEdit(account)} aria-label={t("accounts.editName", { name: account.name })}>
      {t("accounts.edit")}
    </Button>
  );
  if (!wide) {
    return (
      <ul className="flex flex-col gap-3">
        {accounts.map((account) => (
          <li key={account.account_id} className="flex flex-col gap-2 rounded-lg border border-line bg-surface p-4">
            <Who account={account} own={account.account_id === ownId} />
            <p className="text-sm text-muted">{roleText(account.role)}</p>
            <div className="min-w-0">
              <Grants account={account} libraries={libraries} />
            </div>
            <div>{edit(account)}</div>
          </li>
        ))}
      </ul>
    );
  }
  return (
    // Positioned, so that it also clips what is placed in it out of the flow (the heading only a screen reader hears).
    <div className="relative overflow-x-auto rounded-lg border border-line bg-surface">
      <table className="w-full text-left">
        <thead>
          <tr className="border-b border-line text-sm text-muted">
            <th scope="col" className="p-3 font-semibold">
              {t("accounts.name")}
            </th>
            <th scope="col" className="p-3 font-semibold">
              {t("accounts.role")}
            </th>
            <th scope="col" className="p-3 font-semibold">
              {t("accounts.libraries")}
            </th>
            <th scope="col" className="p-3">
              <span className="sr-only">{t("accounts.edit")}</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {accounts.map((account) => (
            <tr key={account.account_id} className="border-b border-line align-top last:border-b-0">
              <td className="min-w-0 p-3">
                <Who account={account} own={account.account_id === ownId} />
              </td>
              <td className="p-3">{roleText(account.role)}</td>
              <td className="min-w-0 p-3">
                <Grants account={account} libraries={libraries} />
              </td>
              <td className="p-3 text-right">{edit(account)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function RoleSelect({ id, value, onChange, disabled, ...rest }: { id: string; value: string; onChange: (value: string) => void; disabled?: boolean }) {
  return (
    <select id={id} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)} className={inputClass} {...rest}>
      <option value="member">{t("accounts.member")}</option>
      <option value="administrator">{t("accounts.administrator")}</option>
    </select>
  );
}

function AddDialog({ onClose, onAdded }: { onClose: () => void; onAdded: (name: string) => void }) {
  const add = useAddAccount();
  const [login, setLogin] = useState("");
  const [name, setName] = useState("");
  const [role, setRole] = useState("member");
  const [password, setPassword] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const body = { login: login.trim(), name: name.trim(), role, password };
    add.mutate(body, {
      onSuccess: (data) => {
        setPassword("");
        onAdded(data?.account.name ?? body.name);
        onClose();
      },
      onError: () => setPassword(""),
    });
  };
  return (
    <Dialog title={t("accounts.add")} onClose={onClose}>
      <form onSubmit={submit} className="mt-4 flex flex-col gap-4">
        <Field label={t("accounts.login")}>
          {(props) => (
            <input {...props} className={inputClass} value={login} onChange={(event) => setLogin(event.target.value)} autoCapitalize="none" spellCheck={false} autoComplete="off" required />
          )}
        </Field>
        <Field label={t("accounts.name")}>
          {(props) => <input {...props} className={inputClass} value={name} onChange={(event) => setName(event.target.value)} required />}
        </Field>
        <Field label={t("accounts.role")}>{(props) => <RoleSelect {...props} value={role} onChange={setRole} />}</Field>
        <Field label={t("accounts.password")}>
          {(props) => (
            <input {...props} type="password" className={inputClass} value={password} onChange={(event) => setPassword(event.target.value)} autoComplete="new-password" minLength={8} required />
          )}
        </Field>
        <ErrorText error={add.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={add.isPending}>
            {t("accounts.add")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

const levelNames = (level: string): string =>
  level === "reader" ? t("accounts.levelReader") : level === "writer" ? t("accounts.levelWriter") : level === "owner" ? t("accounts.levelOwner") : t("accounts.noAccess");

function EditDialog({
  account: latest,
  own,
  libraries,
  onClose,
  onSaved,
}: {
  account: ManagedAccount;
  own: boolean;
  libraries: Library[];
  onClose: () => void;
  onSaved: (name: string) => void;
}) {
  const change = useChangeAccount();
  // What the form was filled from: the list may be read again while the dialog is open, and a
  // field nobody touched must not then count as a change.
  const [account] = useState(latest);
  const [name, setName] = useState(account.name);
  const [role, setRole] = useState(account.role);
  const [disabled, setDisabled] = useState(account.disabled);
  const [password, setPassword] = useState("");
  const [levels, setLevels] = useState<Record<string, string>>(() => {
    const held = new Map(account.grants.map((grant) => [grant.library, grant.level]));
    return Object.fromEntries(libraries.map((library) => [library.slug, held.get(library.slug) ?? ""]));
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const body = accountChange(account, { name, role, disabled, password, levels }, own);
    if (body === null) {
      onClose();
      return;
    }
    change.mutate(
      { id: account.account_id, ...body },
      {
        onSuccess: (data) => {
          setPassword("");
          onSaved(data?.account.name ?? name.trim());
          onClose();
        },
        onError: () => setPassword(""),
      },
    );
  };
  return (
    <Dialog title={t("accounts.editName", { name: account.name })} onClose={onClose}>
      <form onSubmit={submit} className="mt-4 flex flex-col gap-4">
        <Field label={t("accounts.name")}>
          {(props) => <input {...props} className={inputClass} value={name} onChange={(event) => setName(event.target.value)} autoComplete="off" required />}
        </Field>
        <Field label={t("accounts.role")}>{(props) => <RoleSelect {...props} value={role} onChange={setRole} disabled={own} />}</Field>
        <label className="flex min-h-11 items-center gap-3">
          <input type="checkbox" checked={disabled} disabled={own} onChange={(event) => setDisabled(event.target.checked)} className="size-5" />
          <span>{t("accounts.disabled")}</span>
        </label>
        <Field label={t("accounts.password")}>
          {(props) => (
            <input {...props} type="password" className={inputClass} value={password} onChange={(event) => setPassword(event.target.value)} placeholder={t("accounts.newPassword")} autoComplete="new-password" minLength={8} />
          )}
        </Field>
        {account.role === "administrator" ? (
          <p className="text-muted">{t("accounts.seesAll")}</p>
        ) : (
          libraries.map((library) => (
            <div key={library.slug} className="flex min-w-0 flex-col gap-1.5">
              <label htmlFor={`level-${library.slug}`} translate="no" className="break-words font-semibold">
                {library.name}
              </label>
              <select
                id={`level-${library.slug}`}
                value={levels[library.slug] ?? ""}
                onChange={(event) => setLevels({ ...levels, [library.slug]: event.target.value })}
                className={inputClass}
              >
                {["", "reader", "writer", "owner"].map((level) => (
                  <option key={level} value={level}>
                    {levelNames(level)}
                  </option>
                ))}
              </select>
            </div>
          ))
        )}
        <ErrorText error={change.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={change.isPending}>
            {t("common.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

export function Accounts() {
  const accounts = useAccounts();
  const libraries = useLibraries();
  const session = useSession();
  const client = useQueryClient();
  const navigate = useNavigate();
  const current = useCurrentLibrary();
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [notice, setNotice] = useState("");

  // Also when the list was read before: whoever may not manage accounts any more leaves. Not while it is
  // being asked again, or an old refusal would turn away someone who may by now.
  const forbidden = !accounts.isFetching && accounts.error instanceof ApiError && accounts.error.status === 403;
  const slug = current?.slug;
  useEffect(() => {
    if (!forbidden) return;
    void client.invalidateQueries({ queryKey: ["session"] });
    if (slug !== undefined) void navigate({ to: "/photos/$slug", params: { slug }, replace: true });
    else void navigate({ to: "/", replace: true });
  }, [forbidden, slug, client, navigate]);

  if (forbidden) return null;
  const list = accounts.data;
  if (list === undefined) {
    if (accounts.isError) {
      return accounts.error instanceof ApiError && accounts.error.kind === "network" ? (
        <UnreachablePage onRetry={() => void accounts.refetch()} />
      ) : (
        <main className="flex flex-col gap-4">
          <h1>{t("accounts.title")}</h1>
          <ErrorText error={accounts.error} />
          <div>
            <Button onClick={() => void accounts.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        </main>
      );
    }
    return <LoadingPage />;
  }
  const known = libraries.data ?? [];
  const ownId = session.data?.account?.account_id;
  const held = editing === null ? undefined : list.find((account) => account.account_id === editing);

  return (
    <main className="flex min-w-0 flex-col gap-4">
      <h1>{t("accounts.title")}</h1>
      <p className="text-muted">{t("accounts.lead")}</p>
      <div>
        <Button variant="go" onClick={() => setAdding(true)}>
          {t("accounts.add")}
        </Button>
      </div>
      <output className="text-muted">{notice}</output>
      <AccountList accounts={list} libraries={known} ownId={ownId} onEdit={(account) => setEditing(account.account_id)} />
      {adding ? (
        <AddDialog
          onClose={() => setAdding(false)}
          onAdded={(name) => setNotice(t("accounts.addedNotice", { name }))}
        />
      ) : null}
      {held ? (
        <EditDialog
          key={held.account_id}
          account={held}
          own={held.account_id === ownId}
          libraries={known}
          onClose={() => setEditing(null)}
          onSaved={(name) => setNotice(t("accounts.saved", { name }))}
        />
      ) : null}
    </main>
  );
}
