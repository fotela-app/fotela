import { useEffect, useRef, useState } from "react";
import { useRouter } from "@tanstack/react-router";
import { useJoin, useLookUpInvitation } from "../../api/queries";
import { ApiError } from "../../api/client";
import { t } from "../../i18n";
import { errorMessage } from "../../shell/ErrorText";
import { Button, Field, inputClass, Mark, Notice } from "../../ui";
import { WhoIsMe } from "../who/WhoIsMe";
import { forgetToken, takeToken } from "./fragment";

const loginShape = /^[a-z0-9._-]{1,32}$/;

function Page({ children }: { children: React.ReactNode }) {
  return (
    <main className="flex min-h-dvh w-full justify-center px-4 pt-16">
      <div className="flex w-full max-w-112 min-w-0 flex-col gap-6">
        <Mark size={32} />
        {children}
      </div>
    </main>
  );
}

function Dead() {
  return (
    <div className="flex flex-col gap-2">
      <h1 className="text-2xl font-semibold">{t("join.deadTitle")}</h1>
      <p>{t("join.deadInvitation")}</p>
    </div>
  );
}

function tooMany(error: ApiError): string {
  if (error.retryAfter === null) return t("join.tooMany");
  return t("join.tooManyMinutes", { count: Math.max(1, Math.ceil(error.retryAfter / 60)) });
}

function answerFor(error: unknown): string {
  return error instanceof ApiError && error.status === 429 ? tooMany(error) : errorMessage(error);
}

function Form({ token, first, onDead }: { token: string; first: string; onDead: () => void }) {
  const join = useJoin();
  const [name, setName] = useState(first);
  const [login, setLogin] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [loginError, setLoginError] = useState<string | null>(null);
  const [againError, setAgainError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [joined, setJoined] = useState<string | null>(null);
  const [asking, setAsking] = useState(true);

  if (joined !== null) {
    return (
      <div className="flex flex-col gap-6">
        <h1 className="text-2xl font-semibold">{t("join.inTitle", { name: joined })}</h1>
        {asking ? <WhoIsMe onDone={() => setAsking(false)} /> : null}
        <a
          href="/"
          className="inline-flex min-h-11 items-center justify-center rounded border border-accent bg-accent px-4 font-semibold text-on-accent hover:brightness-110"
        >
          {t("join.openPhotos")}
        </a>
      </div>
    );
  }

  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    setMessage(null);
    setLoginError(null);
    setAgainError(null);
    if (!loginShape.test(login)) {
      setLoginError(t("join.loginShape"));
      return;
    }
    if (password !== again) {
      setAgainError(t("join.passwordsDiffer"));
      return;
    }
    const trimmed = name.trim();
    join.mutate(
      { token, login, name: trimmed, password },
      {
        onSuccess: () => {
          forgetToken();
          setPassword("");
          setAgain("");
          setJoined(trimmed);
        },
        onError: (error) => {
          setPassword("");
          setAgain("");
          if (error instanceof ApiError && error.status === 404) onDead();
          // Only a taken login is the login's fault; the other refusals of joining say their own sentence.
          else if (error instanceof ApiError && error.code === "login_taken") setLoginError(t("join.loginTaken"));
          else setMessage(answerFor(error));
        },
      },
    );
  };

  return (
    <>
      <div className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold">{t("join.invitedTitle")}</h1>
        <p className="text-muted">{t("join.invitedLead")}</p>
      </div>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <Field label={t("join.name")}>
          {(props) => (
            <input
              {...props}
              name="name"
              className={inputClass}
              autoComplete="name"
              required
              minLength={1}
              maxLength={64}
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          )}
        </Field>
        <Field label={t("join.login")} hint={t("join.loginHint")} error={loginError}>
          {(props) => (
            <input
              {...props}
              name="login"
              className={inputClass}
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              required
              maxLength={32}
              value={login}
              onChange={(event) => {
                setLogin(event.target.value);
                setLoginError(null);
              }}
            />
          )}
        </Field>
        <Field label={t("join.password")} hint={t("join.passwordHint")}>
          {(props) => (
            <input
              {...props}
              name="password"
              type="password"
              className={inputClass}
              autoComplete="new-password"
              required
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
          )}
        </Field>
        <Field label={t("join.passwordAgain")} error={againError}>
          {(props) => (
            <input
              {...props}
              name="password-again"
              type="password"
              className={inputClass}
              autoComplete="new-password"
              required
              value={again}
              onChange={(event) => {
                setAgain(event.target.value);
                setAgainError(null);
              }}
            />
          )}
        </Field>
        <Button type="submit" variant="go" disabled={join.isPending}>
          {t("join.join")}
        </Button>
        {message !== null ? (
          <Notice tone="warn" role="alert">
            {message}
          </Notice>
        ) : null}
      </form>
    </>
  );
}

export function Join() {
  const [token] = useState(takeToken);
  const router = useRouter({ warn: false });
  const look = useLookUpInvitation();
  const asked = useRef(false);
  const [dead, setDead] = useState(token === "");

  useEffect(() => {
    if (router && router.state.location.hash !== "") router.history.replace(window.location.pathname);
    if (asked.current || token === "") return;
    asked.current = true;
    look.mutate(token);
    // Once per page load: the token is the only input.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const notFound = dead || (look.error instanceof ApiError && look.error.status === 404);
  let body: React.ReactNode;
  if (notFound) body = <Dead />;
  else if (look.isError) {
    body = (
      <Notice tone="warn" role="alert">
        {answerFor(look.error)}
      </Notice>
    );
  } else if (look.isSuccess && look.data) body = <Form token={token} first={look.data.name} onDead={() => setDead(true)} />;
  else body = <output>{t("join.checking")}</output>;
  return <Page>{body}</Page>;
}
