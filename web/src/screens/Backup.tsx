import { useNavigate } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { useBackup, useLibraries, useSession, useSetBackupFolder, useStartBackup } from "../api/queries";
import type { Backup as BackupAnswer, Library } from "../api/shapes";
import { formatBytes, formatInstant, type MessageKey, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { useAdministrator } from "../shell/SettingsFrame";
import { LoadingPage, NotFound, UnreachablePage } from "../shell/states";
import { useCurrentLibrary } from "../shell/useCurrentLibrary";
import { Button, Dialog, Field, inputClass } from "../ui";

const PASSWORD_MIN = 8;

type Problem = { field: "dir" | "backup" | "own"; text: string };

/** The checks that need no server; null when the form may be sent. */
function check(dir: string, backupPassword: string, again: string, own: string): Problem | null {
  if (dir.trim() === "") return { field: "dir", text: t("backup.dirEmpty") };
  if (backupPassword !== again) return { field: "backup", text: t("backup.passwordsDiffer") };
  if (backupPassword !== "" && [...backupPassword].length < PASSWORD_MIN) return { field: "backup", text: t("backup.passwordShort") };
  if (own === "") return { field: "own", text: t("backup.yourPasswordEmpty") };
  return null;
}

function FolderDialog({ current, onClose }: { current: BackupAnswer; onClose: () => void }) {
  const set = useSetBackupFolder();
  const [dir, setDir] = useState(current.dir ?? "");
  const [external, setExternal] = useState(current.external ?? false);
  const [backupPassword, setBackupPassword] = useState("");
  const [again, setAgain] = useState("");
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const keeps = current.password === true && current.dir !== undefined && dir.trim() === current.dir;
  const hint = keeps ? `${t("backup.backupPasswordHint")} ${t("backup.keepPasswordHint")}` : t("backup.backupPasswordHint");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = check(dir, backupPassword, again, own);
    setProblem(found);
    if (found !== null) return;
    set.mutate(
      { dir: dir.trim(), external: current.external_libraries.length > 0 && external, password: own, ...(backupPassword === "" ? {} : { backup_password: backupPassword }) },
      {
        onSuccess: () => {
          setOwn("");
          setBackupPassword("");
          setAgain("");
          onClose();
        },
        // A wrong password empties that field alone and goes back to it; whatever else was typed stays.
        onError: (error) => {
          if (error instanceof ApiError && error.status === 403) {
            setOwn("");
            ownField.current?.focus();
          }
        },
      },
    );
  };
  const errorOf = (field: Problem["field"]) => (problem?.field === field ? problem.text : null);
  return (
    <Dialog title={t("backup.dialogTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <Field label={t("backup.dir")} hint={t("backup.dirHint")} error={errorOf("dir")}>
          {(props) => (
            <input
              {...props}
              translate="no"
              className={inputClass}
              value={dir}
              onChange={(event) => setDir(event.target.value)}
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Field>
        {current.external_libraries.length > 0 ? (
          <label className="flex min-h-11 items-center gap-3">
            <input type="checkbox" checked={external} onChange={(event) => setExternal(event.target.checked)} className="size-5" />
            <span>{t("backup.includeExternal")}</span>
          </label>
        ) : null}
        <Field label={t("backup.backupPassword")} hint={hint} error={errorOf("backup")}>
          {(props) => (
            <input
              {...props}
              type="password"
              className={inputClass}
              value={backupPassword}
              onChange={(event) => setBackupPassword(event.target.value)}
              autoComplete="new-password"
            />
          )}
        </Field>
        <Field label={t("backup.backupPasswordAgain")}>
          {(props) => (
            <input {...props} type="password" className={inputClass} value={again} onChange={(event) => setAgain(event.target.value)} autoComplete="new-password" />
          )}
        </Field>
        <Field label={t("backup.yourPassword")} error={errorOf("own")}>
          {(props) => (
            <input
              {...props}
              ref={ownField}
              type="password"
              className={inputClass}
              value={own}
              onChange={(event) => setOwn(event.target.value)}
              autoComplete="current-password"
            />
          )}
        </Field>
        <ErrorText error={set.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={set.isPending}>
            {t("backup.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

const stepName = (step: string): string =>
  step === "external" ? t("backup.stepExternal") : step === "cut" ? t("backup.stepCut") : t("backup.stepFiles");

function Progress({ running }: { running: NonNullable<BackupAnswer["running"]> }) {
  const known = running.bytes_total > 0;
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h2 className="text-lg font-semibold">{t("backup.running")}</h2>
      <p>{stepName(running.step)}</p>
      <progress
        aria-label={t("backup.progressName")}
        className="w-full accent-accent"
        {...(known ? { value: Math.min(running.bytes_done, running.bytes_total), max: running.bytes_total } : {})}
      />
      {known ? (
        <p className="text-sm text-muted">
          <span data-format>{t("backup.progressOf", { done: formatBytes(running.bytes_done), total: formatBytes(running.bytes_total) })}</span>
        </p>
      ) : null}
    </section>
  );
}

const wrongText = (wrong: string): string =>
  wrong === "missing" ? t("backup.wrongMissing") : wrong === "damaged" ? t("backup.wrongDamaged") : wrong === "unreadable" ? t("backup.wrongUnreadable") : wrong;

function Moment({ iso }: { iso: string }) {
  return (
    <time dateTime={iso} data-format>
      {formatInstant(iso)}
    </time>
  );
}

function LibraryName({ slug, libraries }: { slug: string; libraries: Library[] }) {
  return <span translate="no">{libraries.find((library) => library.slug === slug)?.name ?? slug}</span>;
}

function Last({ last, libraries }: { last: NonNullable<BackupAnswer["last"]>; libraries: Library[] }) {
  const problems = last.problems ?? [];
  const count = last.problem_count ?? problems.length;
  const left = last.not_covered ?? [];
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h2 className="text-lg font-semibold">{t("backup.last")}</h2>
      <p>
        {t("backup.lastWhen")} <Moment iso={last.time} />
      </p>
      <p>{last.complete ? t("backup.complete") : t("backup.incomplete")}</p>
      {left.length > 0 ? (
        <div>
          <p>{t("backup.notCovered")}</p>
          <ul className="list-disc pl-6">
            {left.map((slug) => (
              <li key={slug} className="break-words">
                <LibraryName slug={slug} libraries={libraries} />
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      {problems.length > 0 ? (
        <div className="flex min-w-0 flex-col gap-2">
          <h3 className="font-semibold">{t("backup.problems")}</h3>
          {count > problems.length ? <p className="text-muted">{t("backup.problemsShown", { shown: problems.length, count })}</p> : null}
          <ul className="flex flex-col">
            {problems.map((problem, index) => (
              <li key={index} className="flex min-w-0 flex-col gap-0.5 border-b border-line py-2">
                {problem.library !== undefined ? (
                  <span className="text-sm text-muted">
                    <LibraryName slug={problem.library} libraries={libraries} />
                  </span>
                ) : null}
                <span translate="no" className="break-all">
                  {problem.file}
                </span>
                <span>{wrongText(problem.wrong)}</span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </section>
  );
}

/** A command is the same in every language, so it is here and not in the catalogue. */
const HOW = [
  { term: "backup.howWhen", text: "backup.howWhenText" },
  { term: "backup.howWhere", text: "backup.howWhereText" },
  { term: "backup.howNetwork", text: "backup.howNetworkText" },
  { term: "backup.howCopied", text: "backup.howCopiedText" },
  { term: "backup.howEach", text: "backup.howEachText" },
  { term: "backup.howKept", text: "backup.howKeptText", command: "fotela backup prune --from <backup folder> --apply" },
  { term: "backup.howRestore", text: "backup.howRestoreText", command: "fotela backup restore --from <backup folder> <new folder>" },
  { term: "backup.howPassword", text: "backup.howPasswordText" },
  { term: "backup.howTrash", text: "backup.howTrashText" },
] as const satisfies readonly { term: MessageKey; text: MessageKey; command?: string }[];

function HowItWorks() {
  return (
    <section className="flex min-w-0 max-w-160 flex-col gap-2">
      <h2 className="text-lg font-semibold">{t("backup.how")}</h2>
      <dl className="flex flex-col gap-3">
        {HOW.map((row) => (
          <div key={row.term} className="flex min-w-0 flex-col gap-0.5">
            <dt className="text-sm text-muted">{t(row.term)}</dt>
            <dd className="min-w-0 break-words">
              {t(row.text)}
              {"command" in row ? (
                <code translate="no" lang="en" className="mt-1 block break-words">
                  {row.command}
                </code>
              ) : null}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

export function Backup() {
  const administrator = useAdministrator();
  const session = useSession();
  const backup = useBackup({ enabled: administrator });
  const libraries = useLibraries();
  const start = useStartBackup();
  const client = useQueryClient();
  const navigate = useNavigate();
  const current = useCurrentLibrary();
  const [changing, setChanging] = useState(false);

  // As in Accounts: whoever the server says may not leave, but not while it is being asked again.
  const forbidden = !backup.isFetching && backup.error instanceof ApiError && backup.error.status === 403;
  const slug = current?.slug;
  useEffect(() => {
    if (!forbidden) return;
    void client.invalidateQueries({ queryKey: ["session"] });
    if (slug !== undefined) void navigate({ to: "/photos/$slug", params: { slug }, replace: true });
    else void navigate({ to: "/", replace: true });
  }, [forbidden, slug, client, navigate]);

  if (session.data !== undefined && !administrator) return <NotFound />;
  if (forbidden) return null;
  const answer = backup.data;
  if (answer === undefined) {
    if (backup.isError) {
      return backup.error instanceof ApiError && backup.error.kind === "network" ? (
        <UnreachablePage onRetry={() => void backup.refetch()} />
      ) : (
        <main className="flex flex-col gap-4">
          <h1>{t("backup.title")}</h1>
          <ErrorText error={backup.error} />
          <div>
            <Button onClick={() => void backup.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        </main>
      );
    }
    return <LoadingPage />;
  }
  const known = libraries.data ?? [];
  if (!answer.supported) {
    return (
      <main className="flex min-w-0 flex-col gap-4">
        <h1>{t("backup.title")}</h1>
        <p>{t("backup.notSupported")}</p>
      </main>
    );
  }
  const running = answer.running;
  return (
    <main className="flex min-w-0 flex-col gap-4">
      <h1>{t("backup.title")}</h1>
      <p className="max-w-160 text-muted">{t("backup.lead")}</p>
      {answer.failed !== undefined ? (
        <section className="flex min-w-0 flex-col gap-2">
          <h2 className="text-lg font-semibold">{t("backup.failed")}</h2>
          <p>
            {t("backup.failedWhen")} <Moment iso={answer.failed.time} />
          </p>
          <p className="break-words text-danger">
            <span lang="en" translate="no">
              {answer.failed.message}
            </span>
          </p>
        </section>
      ) : null}
      {answer.dir === undefined ? (
        answer.settable ? (
          <div>
            <Button variant="go" onClick={() => setChanging(true)}>
              {t("backup.setFolder")}
            </Button>
          </div>
        ) : (
          <p>{t("backup.needLogin")}</p>
        )
      ) : (
        <>
          <dl className="flex flex-col gap-3">
            <div>
              <dt className="text-sm text-muted">{t("backup.folder")}</dt>
              <dd translate="no" className="break-all">
                {answer.dir}
              </dd>
            </div>
          </dl>
          <p>{answer.password === true ? t("backup.hasPassword") : t("backup.noPassword")}</p>
          {answer.external_libraries.length > 0 ? <p>{answer.external === true ? t("backup.externalIncluded") : t("backup.externalLeftOut")}</p> : null}
          {running !== undefined ? <Progress running={running} /> : null}
          <ErrorText error={start.error} />
          {running === undefined ? (
            <div className="flex flex-wrap gap-3">
              <Button variant="go" disabled={start.isPending} onClick={() => start.mutate()}>
                {t("backup.backUpNow")}
              </Button>
              {answer.settable ? <Button onClick={() => setChanging(true)}>{t("backup.changeFolder")}</Button> : null}
            </div>
          ) : null}
          {answer.last !== undefined ? <Last last={answer.last} libraries={known} /> : null}
        </>
      )}
      <HowItWorks />
      {changing ? <FolderDialog current={answer} onClose={() => setChanging(false)} /> : null}
    </main>
  );
}
