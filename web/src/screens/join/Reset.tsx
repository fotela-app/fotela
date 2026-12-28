import { useEffect, useRef, useState } from "react";
import { useRouter } from "@tanstack/react-router";
import { useLookUpReset, useReset, useSession } from "../../api/queries";
import { ApiError } from "../../api/client";
import { t } from "../../i18n";
import { errorMessage } from "../../shell/ErrorText";
import { Button, ButtonLink, Field, inputClass, Mark, Notice } from "../../ui";
import { forgetToken, takeToken } from "./fragment";

function Page({ children }: { children: React.ReactNode }) {
  return (
    <main className="flex min-h-dvh w-full justify-center px-6 pt-16 pb-8 rail:items-center rail:pt-8">
      <div className="flex w-full min-w-0 flex-col gap-4 rail:max-w-80">
        <div className="flex justify-center">
          <Mark size={56} />
        </div>
        {children}
      </div>
    </main>
  );
}

function Dead() {
  return (
    <div className="flex flex-col gap-2 text-center">
      <h1 className="text-2xl font-semibold">{t("join.deadTitle")}</h1>
      <p>{t("join.deadReset")}</p>
    </div>
  );
}

/** The account signs in with the sign-in service by now, and is given no password. */
function SignsInElsewhere() {
  const service = useSession().data?.sign_in?.name ?? t("outside.someService");
  return (
    <div className="flex flex-col gap-4 text-center">
      <h1 className="text-2xl font-semibold">{t("join.deadTitle")}</h1>
      <p>{t("outside.noPassword", { name: service })}</p>
      <ButtonLink href="/login">{t("outside.loginPage")}</ButtonLink>
    </div>
  );
}

function answerFor(error: unknown): string {
  if (error instanceof ApiError && error.status === 429) {
    if (error.retryAfter === null) return t("join.tooMany");
    return t("join.tooManyMinutes", { count: Math.max(1, Math.ceil(error.retryAfter / 60)) });
  }
  return errorMessage(error);
}

function Form({ token, onDead, onElsewhere }: { token: string; onDead: () => void; onElsewhere: () => void }) {
  const reset = useReset();
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [againError, setAgainError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  if (done) {
    return (
      <div className="flex flex-col gap-4 text-center">
        <h1 className="text-2xl font-semibold">{t("join.doneTitle")}</h1>
        <p>{t("join.doneText")}</p>
        <ButtonLink variant="go" href="/login" className="rail:pointer-fine:min-h-8">
          {t("join.logIn")}
        </ButtonLink>
      </div>
    );
  }

  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    setMessage(null);
    setAgainError(null);
    if (password !== again) {
      setAgainError(t("join.passwordsDiffer"));
      return;
    }
    reset.mutate(
      { token, password },
      {
        onSuccess: () => {
          forgetToken();
          setPassword("");
          setAgain("");
          setDone(true);
        },
        onError: (error) => {
          setPassword("");
          setAgain("");
          if (error instanceof ApiError && error.status === 404) onDead();
          else if (error instanceof ApiError && error.code === "outside_account") onElsewhere();
          else setMessage(answerFor(error));
        },
      },
    );
  };

  return (
    <>
      <h1 className="text-center text-2xl font-semibold">{t("join.newPasswordTitle")}</h1>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <Field label={t("join.newPassword")} hint={t("join.newPasswordHint")}>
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
        <Field label={t("join.newPasswordAgain")} error={againError}>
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
        <Button type="submit" variant="go" className="rail:pointer-fine:min-h-8" disabled={reset.isPending}>
          {t("join.setPassword")}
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

export function Reset() {
  const [token] = useState(takeToken);
  const router = useRouter({ warn: false });
  const look = useLookUpReset();
  const asked = useRef(false);
  const [dead, setDead] = useState(token === "");
  const [elsewhere, setElsewhere] = useState(false);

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
  else if (elsewhere) body = <SignsInElsewhere />;
  else if (look.isError) {
    body = (
      <Notice tone="warn" role="alert">
        {answerFor(look.error)}
      </Notice>
    );
  } else if (look.isSuccess) body = <Form token={token} onDead={() => setDead(true)} onElsewhere={() => setElsewhere(true)} />;
  else body = <output className="text-center text-muted">{t("join.checking")}</output>;
  return <Page>{body}</Page>;
}
