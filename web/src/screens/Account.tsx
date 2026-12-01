import { useState } from "react";
import { useChangePassword, useLogOut, useSession } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Field, inputClass } from "../ui";

export function Account() {
  const account = useSession().data?.account;
  const changePassword = useChangePassword();
  const logOut = useLogOut();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");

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

  return (
    <main className="flex min-w-0 flex-col gap-6 p-4">
      <h1 className="text-2xl font-semibold">{t("account.title")}</h1>
      <dl className="flex flex-col gap-3">
        <div>
          <dt className="text-sm text-muted">{t("account.name")}</dt>
          <dd translate="no" className="break-words">
            {account.name}
          </dd>
        </div>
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
