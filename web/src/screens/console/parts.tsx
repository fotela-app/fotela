// What the console's four sections share: the page an administrator alone gets, the password asked
// again, and a job that runs or has ended.
import { useNavigate } from "@tanstack/react-router";
import { type UseMutationResult, type UseQueryResult, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, type Ref, useEffect, useRef, useState } from "react";
import { ApiError } from "../../api/client";
import { type Fixable, useIsEncrypted, useIsFixed, useSession } from "../../api/queries";
import type { Ended, Jobs, JobKind } from "../../api/shapes";
import { formatInstant, formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { SignInAgain, useSignInAgain } from "../../shell/outside";
import { useAdministrator } from "../../shell/SettingsFrame";
import { LoadingPage, NotFound, UnreachablePage } from "../../shell/states";
import { useCurrentLibrary } from "../../shell/useCurrentLibrary";
import { Button, Disclosure, Field, inputClass, Pill, progressBar, SettingsPage } from "../../ui";

/** At most this many findings come with a job's end (the server's `MAX_FINDINGS`). */
const MAX_FINDINGS = 100;

/**
 * A section of the console, drawn from its first reading. Whoever is not an administrator gets the
 * not-found page and asks nothing; whoever the server answers 403 leaves, and the session is read
 * again, but not while the reading is being asked again, or an old refusal would turn away someone
 * who may by now.
 */
export function ConsolePage<T>({
  title,
  lead,
  query,
  children,
  actions,
  back,
}: {
  title: string;
  /** A line under the title, for a section whose status card does not say what it is for. */
  lead?: string;
  query: UseQueryResult<T>;
  children: (data: T) => ReactNode;
  /** The page's own button in its toolbar, once there is a reading. */
  actions?: (data: T) => ReactNode;
  /** The way back of a page under another: there also when its reading failed. */
  back?: ReactNode;
}) {
  const administrator = useAdministrator();
  const session = useSession();
  const client = useQueryClient();
  const navigate = useNavigate();
  const slug = useCurrentLibrary()?.slug;
  const forbidden = !query.isFetching && query.error instanceof ApiError && query.error.status === 403;
  useEffect(() => {
    if (!forbidden) return;
    void client.invalidateQueries({ queryKey: ["session"] });
    if (slug !== undefined) void navigate({ to: "/photos/$slug", params: { slug }, replace: true });
    else void navigate({ to: "/", replace: true });
  }, [forbidden, slug, client, navigate]);

  if (session.data !== undefined && !administrator) return <NotFound />;
  if (forbidden) return null;
  // What was read before stays when reading it again fails.
  if (query.data === undefined) {
    if (!query.isError) return <LoadingPage />;
    if (query.error instanceof ApiError && query.error.kind === "network") return <UnreachablePage onRetry={() => void query.refetch()} />;
    return (
      <SettingsPage title={title} back={back}>
        <ErrorText error={query.error} />
        <div>
          <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
        </div>
      </SettingsPage>
    );
  }
  return (
    <SettingsPage title={title} actions={actions?.(query.data)} back={back}>
      {lead === undefined ? null : <p className="-mt-4 text-muted">{lead}</p>}
      {children(query.data)}
    </SettingsPage>
  );
}

/** Whether the server was started with --no-login: then no password can be asked again, and every change that asks for one is refused. */
export function useLoginOff(): boolean {
  return useSession().data?.no_login === true;
}

/** Said instead of a change that asks for the password, under --no-login. */
export function NeedsLogin() {
  return <p className="text-muted">{t("jobs.needsLogin")}</p>;
}

/** Whether whoever runs the server has fixed `setting`: then the page shows it and offers no change. */
export function useFixed(setting: Fixable): boolean {
  return useIsFixed(setting, { enabled: useAdministrator() });
}

/** Whether the libraries are encrypted: then the page says which photos are not. */
export function useEncrypted(): boolean {
  return useIsEncrypted({ enabled: useAdministrator() });
}

/** Said instead of a change to what is fixed. */
export function FixedNote() {
  return <p className="text-xs text-muted">{t("jobs.fixed")}</p>;
}

/** A refusal of the password itself: the field is emptied and focused, and what else was typed stays. */
export function wrongPassword(error: unknown): boolean {
  return error instanceof ApiError && error.status === 403 && error.code !== "fixed" && error.code !== "sign_in_again";
}

/**
 * What is still missing where the password is asked again, as a sentence for {@link OwnPassword}'s `error`; null when
 * nothing is. A person who signs in with the sign-in service has none: they sign in there again.
 */
export function useLack(): (own: string) => string | null {
  const again = useSignInAgain();
  if (again !== null) return () => (again.done ? null : t("outside.againFirst", { name: again.name }));
  return (own) => (own === "" ? t("jobs.yourPasswordEmpty") : null);
}

/**
 * The person's own password, asked again before a change that reaches outside the data directory or removes something; of
 * a person who has none, the way to sign in again.
 */
export function OwnPassword({
  value,
  onChange,
  inputRef,
  error,
  hint,
}: {
  value: string;
  onChange: (value: string) => void;
  inputRef: Ref<HTMLInputElement>;
  error: string | null;
  hint?: string;
}) {
  const again = useSignInAgain();
  if (again !== null) return <SignInAgain again={again} error={error} />;
  return (
    <Field label={t("jobs.yourPassword")} error={error} {...(hint === undefined ? {} : { hint })}>
      {(props) => (
        <input
          {...props}
          ref={inputRef}
          type="password"
          className={inputClass}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          autoComplete="current-password"
        />
      )}
    </Field>
  );
}

/**
 * The person's own password with a change that gives power over the server away: the field to show, empty (null) when
 * there is nobody to ask (no account, or --no-login); of a person who has none, the way to sign in again. `send` makes the change and forgets it whatever came
 * back: the mutation cache holds what a change was sent with, the password too, for as long as its dialog is open. So
 * the answer goes to `done`, and `error` is the failure to show. A wrong password is said at the field instead, which is
 * emptied and focused; it is told by its code, since a 403 is also the answer to who is no administrator any more.
 */
export function useOwnPassword() {
  const session = useSession().data;
  const asks = session?.account !== undefined && !session.no_login;
  const again = useSignInAgain();
  const lack = useLack();
  const [typed, setTyped] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [error, setError] = useState<Error | null>(null);
  const input = useRef<HTMLInputElement>(null);

  /** What the change is to carry, or null while the person has yet to say who they are. */
  const current = (): { current?: string } | null => {
    if (!asks) return {};
    const missing = lack(typed);
    if (missing === null) return again === null ? { current: typed } : {};
    setProblem(missing);
    input.current?.focus();
    return null;
  };
  const send = <A, V>(change: UseMutationResult<A, Error, V>, variables: V, done: (answer: A) => void) => {
    setProblem(null);
    setError(null);
    change.mutate(variables, {
      onSuccess: (answer) => {
        setTyped("");
        done(answer);
      },
      onError: (failure) => {
        if (!(failure instanceof ApiError && failure.code === "wrong_current")) {
          setError(failure);
          return;
        }
        setTyped("");
        setProblem(t("jobs.yourPasswordWrong"));
        input.current?.focus();
      },
      onSettled: () => change.reset(),
    });
  };
  const type = (value: string) => {
    setTyped(value);
    setProblem(null);
  };
  const field = asks ? <OwnPassword value={typed} onChange={type} inputRef={input} error={problem} /> : null;
  return { field, current, send, error };
}

export function Moment({ iso }: { iso: string }) {
  return (
    <time dateTime={iso} data-format>
      {formatInstant(iso)}
    </time>
  );
}

/** The server's own words (a summary, a reason, a path): shown as they are, in English. */
export function Said({ children, className }: { children: string; className?: string }) {
  return (
    <span lang="en" translate="no" className={className}>
      {children}
    </span>
  );
}

/** Why photos wait while no photo worker can be used, and since when. */
export function PhotosWait({ why }: { why: { reason: string; since?: string } }) {
  return (
    <>
      <Said>{why.reason}</Said>
      {why.since === undefined ? null : <> {t("search.waitingSince", { since: formatInstant(why.since) })}</>}
    </>
  );
}

type Running = NonNullable<Jobs["running"]>;

/** A job that runs: a bar with its name, and how far it has come once the total is known. */
export function JobRunning({ running, label }: { running: Running; label: string }) {
  const { done, total } = running.progress;
  const known = total > 0;
  return (
    <div className="flex w-full min-w-0 flex-col gap-2">
      <progress aria-label={label} className={`${progressBar} w-full`} {...(known ? { value: Math.min(done, total), max: total } : {})} />
      {known ? (
        <p className="text-xs text-muted">
          <span data-format>{t("jobs.progressOf", { done: formatNumber(done), total: formatNumber(total) })}</span>
        </p>
      ) : null}
    </div>
  );
}

/** How a job ended: when, whether it completed, its summary, and what it found. */
export function JobEnded<F>({
  title,
  ended,
  findings,
  finding,
}: {
  title: string;
  ended: Ended;
  findings: F[] | undefined;
  finding: (found: F) => ReactNode;
}) {
  const found = findings ?? [];
  return (
    <section className="flex min-w-0 flex-1 flex-col gap-1 text-left">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <h3 className="font-semibold">{title}</h3>
        <Pill tone={ended.ok ? "ok" : "attention"}>{ended.ok ? t("jobs.completed") : t("jobs.notCompleted")}</Pill>
      </div>
      <p className="text-xs text-muted">
        {t("jobs.finished")} <Moment iso={ended.finished} />
      </p>
      <p className="break-words text-sm">
        <Said>{ended.summary}</Said>
      </p>
      {found.length > 0 ? (
        <Disclosure summary={t("jobs.findingsCount", { count: found.length })}>
          {found.length >= MAX_FINDINGS ? <p className="text-xs text-muted">{t("jobs.findingsShown", { shown: found.length })}</p> : null}
          <ul className="flex flex-col">
            {found.map((one, index) => (
              <li key={index} className="flex min-w-0 flex-col gap-0.5 border-b border-line py-2 text-sm last:border-b-0">
                {finding(one)}
              </li>
            ))}
          </ul>
        </Disclosure>
      ) : null}
    </section>
  );
}

/** What a file a job could not deal with is called, and why. */
export function PathAndReason({ path, reason }: { path: string; reason: string }) {
  return (
    <>
      <Said className="break-all">{path}</Said>
      <Said className="break-words text-muted">{reason}</Said>
    </>
  );
}

export const busy = (running: Running): string =>
  running.kind === "backup"
    ? t("jobs.busyBackup")
    : running.kind === "scan"
      ? t("jobs.busyScan", { library: running.library ?? "" })
      : running.kind === "verify"
        ? t("jobs.busyVerify")
        : running.kind === "download"
          ? t("jobs.busyDownload")
          : running.kind === "look"
            ? t("jobs.busyLook")
            : running.kind === "copy"
              ? t("jobs.busyCopy")
              : t("jobs.busyTrash");

/** Which job runs, when it is not one this section shows: none of its own can start until it ends. */
export function Busy({ jobs, shown }: { jobs: Jobs | undefined; shown: JobKind[] }) {
  const running = jobs?.running;
  if (running === undefined || shown.includes(running.kind as JobKind)) return null;
  return <p className="rounded-[11px] bg-warn px-3.5 py-2.5 text-warn-ink">{busy(running)}</p>;
}

/** A library's name, and its short name beside it when the two differ. */
export function LibraryName({ library }: { library: { slug: string; name: string } }) {
  return (
    <span className="min-w-0 break-words">
      <span translate="no" className="font-semibold">
        {library.name}
      </span>
      {library.name !== library.slug ? (
        <>
          {" "}
          <span translate="no" className="text-muted">
            {library.slug}
          </span>
        </>
      ) : null}
    </span>
  );
}
