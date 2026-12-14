import { useEffect, useRef, useState } from "react";
import { useChangePassword, useLogOut, useOwnName, useSession } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Field, inputClass } from "../ui";
import { YouInPhotos } from "./account/YouInPhotos";

export function Account() {
  const account = useSession().data?.account;
  const changePassword = useChangePassword();
  const rename = useOwnName();
  const logOut = useLogOut();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const name = account?.name ?? "";
  const [draft, setDraft] = useState(name);
  const [saved, setSaved] = useState(false);
  const editing = useRef(false);

  // The field follows the session's name unless a person is typing in it.
  useEffect(() => {
    if (!editing.current) setDraft(name);
  }, [name]);

  useEffect(() => {
    if (!saved) return;
    const timer = setTimeout(() => setSaved(false), 3000);
    return () => clearTimeout(timer);
  }, [saved]);

  if (!account) {
    return (
      <main className="flex flex-col gap-4 p-4">
        <p className="text-muted">{t("account.none")}</p>
      </main>
    );
  }

  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    changePassword.mutate(
      { current, new: next },
      {
        onSettled: () => {
          setCurrent("");
          setNext("");
        },
      },
    );
  };

  const submitName = (event: React.SyntheticEvent) => {
    event.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed || trimmed === account.name) return;
    rename.mutate(trimmed, { onSuccess: () => setSaved(true) });
  };

  return (
    <main className="flex min-w-0 flex-col gap-6 p-4">
      <h1 className="text-2xl font-semibold">{t("account.title")}</h1>
      <section className="flex max-w-90 min-w-0 flex-col gap-4">
        <form onSubmit={submitName} className="flex flex-col gap-4">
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
                value={draft}
                onFocus={() => {
                  editing.current = true;
                }}
                onBlur={() => {
                  editing.current = false;
                }}
                onChange={(event) => {
                  setDraft(event.target.value);
                  rename.reset();
                  setSaved(false);
                }}
              />
            )}
          </Field>
          <ErrorText error={rename.error} />
          <output className="text-muted">{saved ? t("account.nameSaved") : ""}</output>
          <div>
            <Button
              type="submit"
              variant="go"
              disabled={!draft.trim() || draft.trim() === account.name || rename.isPending}
            >
              {t("account.saveName")}
            </Button>
          </div>
        </form>
      </section>
      <YouInPhotos />
      <dl className="flex flex-col gap-3">
        <div>
          <dt className="text-sm text-muted">{t("account.login")}</dt>
          <dd translate="no" className="break-words">
            {account.login}
          </dd>
        </div>
        <div>
          <dt className="text-sm text-muted">{t("account.role")}</dt>
          <dd>{account.role === "administrator" ? t("account.administrator") : t("account.member")}</dd>
        </div>
      </dl>
      <section className="flex max-w-90 min-w-0 flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("account.changePassword")}</h2>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <input type="text" name="username" autoComplete="username" value={account.login} readOnly hidden />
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
          <output className="text-muted">{changePassword.isSuccess ? t("account.changed") : ""}</output>
          <div>
            <Button type="submit" variant="go" disabled={changePassword.isPending}>
              {t("account.changePassword")}
            </Button>
          </div>
        </form>
      </section>
      <div>
        <Button variant="bad" onClick={() => logOut.mutate()}>
          {t("account.logOut")}
        </Button>
      </div>
    </main>
  );
}
