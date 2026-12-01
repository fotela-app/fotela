import { useState } from "react";
import { useSetUp } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog, Field, inputClass } from "../ui";

export function SetUpDialog({ onClose }: { onClose: () => void }) {
  const setUp = useSetUp();
  const [login, setLogin] = useState("");
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");

  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    setUp.mutate(
      { login: login.trim(), name: name.trim(), password },
      {
        onSuccess: () => onClose(),
        onError: () => setPassword(""),
      },
    );
  };

  return (
    <Dialog title={t("login.setUpTitle")} onClose={onClose}>
      <form onSubmit={submit} className="mt-3 flex flex-col gap-4">
        <p className="text-muted">{t("login.setUpLead")}</p>
        <Field label={t("login.login")}>
          {(props) => (
            <input
              {...props}
              name="login"
              className={inputClass}
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              required
              value={login}
              onChange={(event) => setLogin(event.target.value)}
            />
          )}
        </Field>
        <Field label={t("login.name")}>
          {(props) => (
            <input
              {...props}
              name="name"
              className={inputClass}
              autoComplete="name"
              required
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          )}
        </Field>
        <Field label={t("login.password")}>
          {(props) => (
            <input
              {...props}
              name="password"
              type="password"
              className={inputClass}
              autoComplete="new-password"
              minLength={8}
              required
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
          )}
        </Field>
        <ErrorText error={setUp.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={setUp.isPending}>
            {t("login.createAdministrator")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
