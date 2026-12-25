import { useEffect, useRef, useState } from "react";
import { useLogIn } from "../api/queries";
import { ApiError } from "../api/client";
import { t } from "../i18n";
import { errorMessage } from "../shell/ErrorText";
import { outcomeText, START, useOutcome } from "../shell/outside";
import { Button, ButtonLink, Field, inputClass, Mark, Notice } from "../ui";
import { PhoneSignIn } from "./login/PhoneSignIn";

/** Whether a password sent from a page at this address crosses the network unencrypted. */
export function crossesInTheClear(protocol: string, hostname: string): boolean {
  if (protocol !== "http:") return false;
  return !["localhost", "127.0.0.1", "[::1]"].includes(hostname);
}

/** `service`: what the sign-in service this server names is called, when it names one. */
export function Login({ service }: { service?: string | undefined }) {
  const logIn = useLogIn();
  const [login, setLogin] = useState("");
  const [password, setPassword] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [panel, setPanel] = useState<"phone" | "forgot" | null>(null);
  const [outcome] = useOutcome();
  const loginRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    loginRef.current?.focus();
  }, []);

  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    setMessage(null);
    logIn.mutate(
      { login: login.trim(), password },
      {
        onError: (error) => {
          setPassword("");
          setMessage(error instanceof ApiError && error.status === 401 ? t("login.wrong") : errorMessage(error));
          passwordRef.current?.focus();
        },
      },
    );
  };

  return (
    <main className="flex min-h-dvh w-full justify-center px-4 pt-16 rail:items-center rail:pt-0">
      <div className="flex w-full max-w-90 min-w-0 flex-col gap-6">
        <h1 translate="no" className="flex items-center gap-3 text-3xl font-bold tracking-[-0.015em]">
          <Mark size={32} />
          {t("common.product")}
        </h1>
        {outcome !== null && service !== undefined ? (
          <Notice tone="warn" role="alert">
            {outcomeText(outcome, service)}
          </Notice>
        ) : null}
        <form onSubmit={submit} className="flex flex-col gap-4">
          <Field label={t("login.login")}>
            {(props) => (
              <input
                {...props}
                ref={loginRef}
                name="login"
                className={inputClass}
                autoComplete="username"
                autoCapitalize="none"
                spellCheck={false}
                required
                value={login}
                onChange={(event) => {
                  setLogin(event.target.value);
                  setMessage(null);
                }}
              />
            )}
          </Field>
          <Field label={t("login.password")} error={message}>
            {(props) => (
              <input
                {...props}
                ref={passwordRef}
                name="password"
                type="password"
                className={inputClass}
                autoComplete="current-password"
                required
                value={password}
                onChange={(event) => {
                  setPassword(event.target.value);
                  setMessage(null);
                }}
              />
            )}
          </Field>
          <Button type="submit" variant="go" disabled={logIn.isPending}>
            {t("login.logIn")}
          </Button>
        </form>
        {service === undefined ? null : <ButtonLink href={START}>{t("outside.signIn", { name: service })}</ButtonLink>}
        <div className="flex flex-wrap justify-between gap-x-3">
          <Button variant="bare" aria-expanded={panel === "phone"} onClick={() => setPanel(panel === "phone" ? null : "phone")}>
            {t("login.phone")}
          </Button>
          <Button variant="bare" aria-expanded={panel === "forgot"} onClick={() => setPanel(panel === "forgot" ? null : "forgot")}>
            {t("login.forgot")}
          </Button>
        </div>
        {panel === "phone" ? (
          <PhoneSignIn
            onClose={() => {
              setPanel(null);
              // The button that closed the panel is gone with it: back to the form.
              loginRef.current?.focus();
            }}
          />
        ) : null}
        {panel === "forgot" ? (
          <div className="flex flex-col gap-2 rounded border border-edge p-4">
            <p>{t("login.forgotPhone")}</p>
            <p>{t("login.forgotAsk")}</p>
            {service === undefined ? null : <p>{t("outside.forgot", { name: service })}</p>}
          </div>
        ) : null}
        {crossesInTheClear(window.location.protocol, window.location.hostname) ? (
          <Notice tone="warn" role="note">
            {t("login.clear")}
          </Notice>
        ) : null}
      </div>
    </main>
  );
}
