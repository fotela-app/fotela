import { useEffect, useRef, useState } from "react";
import { useChangePassword, useFamily, useFlagged, useOwnName, useSession } from "../api/queries";
import { t } from "../i18n";
import { useAskToLogOut } from "../upload/useAskToLogOut";
import { ErrorText } from "../shell/ErrorText";
import { RowLink } from "../shell/RowLink";
import { NoticesLink } from "../shell/SettingsFrame";
import { useCurrentLibrary } from "../shell/useCurrentLibrary";
import { Button, ClockIcon, Dialog, Field, Group, IconButton, inputClass, KeyIcon, LogOutIcon, PencilIcon, Row, Rows, SettingsPage, StatusCard } from "../ui";
import { YouInPhotos } from "./account/YouInPhotos";
import { PhonesAndPrograms } from "./Devices";
import { Avatar } from "./family/Avatar";

/** The name, changed in place: the pencil opens a field where the name was. */
function NameForm({ name, onDone }: { name: string; onDone: (saved: boolean) => void }) {
  const rename = useOwnName();
  const [draft, setDraft] = useState(name);
  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed || trimmed === name) return;
    rename.mutate(trimmed, { onSuccess: () => onDone(true) });
  };
  return (
    <form onSubmit={submit} className="flex min-w-0 flex-col gap-3">
      <Field label={t("account.yourName")}>
        {(props) => (
          <input
            {...props}
            name="name"
            type="text"
            className={inputClass}
            autoComplete="name"
            maxLength={64}
            required
            // Opening the form is asking to type in it.
            autoFocus
            value={draft}
            onChange={(event) => {
              setDraft(event.target.value);
              rename.reset();
            }}
          />
        )}
      </Field>
      <ErrorText error={rename.error} />
      <div className="flex flex-wrap gap-2">
        <Button type="submit" variant="go" disabled={!draft.trim() || draft.trim() === name || rename.isPending}>
          {t("account.saveName")}
        </Button>
        <Button onClick={() => onDone(false)}>{t("common.cancel")}</Button>
      </div>
    </form>
  );
}

/** The password, changed in a dialog: the current one, then the new one. */
function PasswordDialog({ login, onClose, onChanged }: { login: string; onClose: () => void; onChanged: () => void }) {
  const changePassword = useChangePassword();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    changePassword.mutate(
      { current, new: next },
      {
        onSuccess: onChanged,
        onSettled: () => {
          setCurrent("");
          setNext("");
        },
      },
    );
  };
  return (
    <Dialog title={t("account.changePassword")} onClose={onClose}>
      <form onSubmit={submit} className="mt-4 flex flex-col gap-4">
        <input type="text" name="username" autoComplete="username" value={login} readOnly hidden />
        <Field label={t("account.current")}>
          {(props) => (
            <input
              {...props}
              name="current"
              type="password"
              className={inputClass}
              autoComplete="current-password"
              required
              value={current}
              onChange={(event) => {
                setCurrent(event.target.value);
                changePassword.reset();
              }}
            />
          )}
        </Field>
        <Field label={t("account.new")} hint={t("account.changeHint")}>
          {(props) => (
            <input
              {...props}
              name="new"
              type="password"
              className={inputClass}
              autoComplete="new-password"
              minLength={8}
              required
              value={next}
              onChange={(event) => {
                setNext(event.target.value);
                changePassword.reset();
              }}
            />
          )}
        </Field>
        <ErrorText error={changePassword.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={changePassword.isPending}>
            {t("account.changePassword")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** "Saved." or "Password changed" for a few seconds, then nothing; the element stays for a screen reader. */
function useFlash(): [boolean, () => void] {
  const [on, setOn] = useState(false);
  useEffect(() => {
    if (!on) return;
    const timer = setTimeout(() => setOn(false), 3000);
    return () => clearTimeout(timer);
  }, [on]);
  return [on, () => setOn(true)];
}

/** The photos of the current library with no time zone, for a person who may change it: the way to put them right. */
function ToPutRight() {
  const library = useCurrentLibrary();
  const changeable = library !== undefined && library.level !== "reader";
  const flagged = useFlagged(library?.slug ?? "", { enabled: changeable });
  const count = (flagged.data?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (flagged.data?.other ?? 0);
  if (!changeable || count === 0) return null;
  return (
    <Group title={t("account.toPutRight")}>
      <Rows>
        <RowLink
          link={{ to: "/settings/$section", params: { section: "time-zones" }, search: { library: library.slug } }}
          icon={<ClockIcon />}
          label={<span data-format>{t("account.noZone", { count })}</span>}
          hint={<span data-format>{t("account.noZoneHint", { library: library.name })}</span>}
        />
      </Rows>
    </Group>
  );
}

export function Account() {
  const session = useSession().data;
  const account = session?.account;
  const service = session?.sign_in?.name;
  const logOut = useAskToLogOut();
  const family = useFamily({ enabled: account !== undefined });
  const [editing, setEditing] = useState(false);
  const [changing, setChanging] = useState(false);
  const [nameSaved, flashName] = useFlash();
  const [passwordChanged, flashPassword] = useFlash();
  const pencil = useRef<HTMLButtonElement>(null);

  if (!account) {
    return (
      <SettingsPage title={t("account.title")}>
        <StatusCard tone="neutral" title={t("account.none")} detail={t(session?.setup ? "account.noneYet" : "account.noneDetail")} />
        <ToPutRight />
        <NoticesLink />
      </SettingsPage>
    );
  }

  const me = family.data?.me;
  const member = family.data?.members.find((one) => one.member_id === me);
  const endEdit = (saved: boolean) => {
    setEditing(false);
    if (saved) flashName();
    // Focus goes back to what opened the form, once it is there again.
    setTimeout(() => pencil.current?.focus());
  };

  return (
    <SettingsPage title={t("account.title")}>
      <StatusCard
        tone="neutral"
        label={t("account.you")}
        picture={<Avatar name={member?.name ?? account.name} memberId={me} picture={member?.has_picture === true} size={72} />}
        title={
          editing ? (
            <span className="sr-only">{account.name}</span>
          ) : (
            <span className="flex min-w-0 items-center gap-1">
              <span translate="no" className="min-w-0 break-words">
                {account.name}
              </span>
              <IconButton ref={pencil} label={t("account.changeName")} className="-my-2 text-muted" onClick={() => setEditing(true)}>
                <PencilIcon size={16} />
              </IconButton>
            </span>
          )
        }
        detail={
          <>
            <span translate="no">{account.login}</span>
            {" · "}
            <span>{account.role === "administrator" ? t("account.administrator") : t("account.member")}</span>
          </>
        }
        action={
          <Button onClick={logOut.ask}>
            <LogOutIcon size={18} />
            {t("account.logOut")}
          </Button>
        }
      >
        {logOut.dialog}
        {editing ? <NameForm name={account.name} onDone={endEdit} /> : null}
        <output className="text-muted empty:sr-only">{nameSaved ? t("account.nameSaved") : ""}</output>
      </StatusCard>

      <YouInPhotos />

      <Group title={t("account.signingIn")}>
        <Rows>
          {account.outside === true ? (
            <Row icon={<KeyIcon />} label={t("account.password")} hint={t("outside.passwordIsThere", { name: service ?? t("outside.someService") })} />
          ) : (
            <Row icon={<KeyIcon />} label={t("account.password")} hint={passwordChanged ? <output>{t("account.changed")}</output> : t("account.changeHint")}>
              <Button variant="bare" className="-my-2 -mr-3" onClick={() => setChanging(true)}>
                {t("account.changeEllipsis")}
              </Button>
            </Row>
          )}
        </Rows>
      </Group>

      <PhonesAndPrograms />
      <ToPutRight />
      <NoticesLink />

      {changing ? (
        <PasswordDialog
          login={account.login}
          onClose={() => setChanging(false)}
          onChanged={() => {
            setChanging(false);
            flashPassword();
          }}
        />
      ) : null}
    </SettingsPage>
  );
}
