import { useNavigate } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { useBackup, useBackups, useJobs, useLibraries, useServerState, useSession, useSetBackupFolder, useStartBackup } from "../api/queries";
import type { Backup as BackupAnswer, Library } from "../api/shapes";
import { formatBytes, formatInstant, formatPercent, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { FolderInput } from "../shell/FolderInput";
import { useAdministrator } from "../shell/SettingsFrame";
import { Ago } from "../shell/standing";
import { LoadingPage, NotFound, UnreachablePage } from "../shell/states";
import { useCurrentLibrary } from "../shell/useCurrentLibrary";
import { Backups, RESTORE_KINDS } from "./backup/Backups";
import { RestoreDialog } from "./backup/RestoreDialog";
import { Busy, FixedNote, OwnPassword, useEncrypted, useFixed, useLack, wrongPassword } from "./console/parts";
import {
  AlertIcon,
  BusyIcon,
  Button,
  CheckIcon,
  Dialog,
  Disclosure,
  DriveIcon,
  Field,
  FileIcon,
  FolderIcon,
  Group,
  inputClass,
  LockIcon,
  PeopleIcon,
  PhotosIcon,
  Pill,
  progressBar,
  RefreshIcon,
  Row,
  Rows,
  SettingsPage,
  StatusCard,
  type Tone,
} from "../ui";

const PASSWORD_MIN = 8;
/** So many files that could not be copied are shown until all are asked for. */
const SHOWN = 5;
/** A private-use character, which no name or sentence holds. */
const MARK = "\uE000";

type Problem = { field: "dir" | "backup" | "own"; text: string };

/** The checks that need no server; null when the form may be sent. `bare`: photos would lie in the backup unencrypted. */
function check(dir: string, backupPassword: string, again: string, bare: boolean, lacking: string | null): Problem | null {
  if (dir.trim() === "") return { field: "dir", text: t("backup.dirEmpty") };
  if (backupPassword !== again) return { field: "backup", text: t("backup.passwordsDiffer") };
  if (backupPassword !== "" && [...backupPassword].length < PASSWORD_MIN) return { field: "backup", text: t("backup.passwordShort") };
  if (bare) return { field: "backup", text: t("backup.externalNeedsPassword") };
  if (lacking !== null) return { field: "own", text: lacking };
  return null;
}

function FolderDialog({ current, onClose }: { current: BackupAnswer; onClose: () => void }) {
  const set = useSetBackupFolder();
  const lack = useLack();
  const encrypted = useEncrypted();
  const [dir, setDir] = useState(current.dir ?? "");
  const [external, setExternal] = useState(current.external ?? false);
  const [backupPassword, setBackupPassword] = useState("");
  const [again, setAgain] = useState("");
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const includes = current.external_libraries.length > 0 && external;
  const keeps = current.password === true && current.dir !== undefined && dir.trim() === current.dir;
  const hint = keeps ? `${t("backup.backupPasswordHint")} ${t("backup.keepPasswordHint")}` : t("backup.backupPasswordHint");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const bare = encrypted && includes && backupPassword === "" && !keeps;
    const found = check(dir, backupPassword, again, bare, lack(own));
    setProblem(found);
    if (found !== null) return;
    set.mutate(
      { dir: dir.trim(), external: includes, password: own, ...(backupPassword === "" ? {} : { backup_password: backupPassword }) },
      {
        onSuccess: () => {
          setOwn("");
          setBackupPassword("");
          setAgain("");
          onClose();
        },
        // A wrong password empties that field alone and goes back to it; whatever else was typed stays.
        onError: (error) => {
          if (!wrongPassword(error)) return;
          setOwn("");
          ownField.current?.focus();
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
            <FolderInput {...props} value={dir} onChange={setDir} prompt={t("backup.dirPrompt")} />
          )}
        </Field>
        {current.external_libraries.length > 0 ? (
          <div className="flex flex-col gap-1">
            <label className="flex min-h-11 items-center gap-3">
              <input type="checkbox" checked={external} onChange={(event) => setExternal(event.target.checked)} className="size-5" />
              <span>{t("backup.includeExternal")}</span>
            </label>
            {encrypted && external ? <p className="text-sm text-muted">{t("backup.externalEncrypted")}</p> : null}
          </div>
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
        <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={errorOf("own")} />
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

type Status =
  | { kind: "running"; done: number; total: number }
  | { kind: "failed"; time: string; message: string }
  | { kind: "none"; settable: boolean }
  | { kind: "notYet" }
  | { kind: "incomplete"; time: string; count: number }
  | { kind: "done"; time: string };

/** As `backupState`, but with a running and a failed backup told apart, a failure also when no folder is known: `backup.json` could not be read. */
function statusOf(answer: BackupAnswer): Status {
  const { running, failed, last } = answer;
  if (running !== undefined) return { kind: "running", done: running.bytes_done, total: running.bytes_total };
  if (failed !== undefined) return { kind: "failed", time: failed.time, message: failed.message };
  if (answer.dir === undefined) return { kind: "none", settable: answer.settable };
  if (last === undefined) return { kind: "notYet" };
  if (last.complete) return { kind: "done", time: last.time };
  return { kind: "incomplete", time: last.time, count: last.problem_count ?? last.problems?.length ?? 0 };
}

const LOOK = {
  running: { tone: "busy", Icon: BusyIcon },
  failed: { tone: "bad", Icon: AlertIcon },
  none: { tone: "attention", Icon: AlertIcon },
  notYet: { tone: "neutral", Icon: DriveIcon },
  incomplete: { tone: "bad", Icon: AlertIcon },
  done: { tone: "ok", Icon: CheckIcon },
} as const satisfies Record<Status["kind"], { tone: Tone; Icon: unknown }>;

function Moment({ iso }: { iso: string }) {
  return (
    <time dateTime={iso} data-format>
      {formatInstant(iso)}
    </time>
  );
}

/** A sentence of the catalogue with `children` where its placeholder was filled with MARK. */
function Sentence({ text, children }: { text: string; children: ReactNode }) {
  const [before = "", after = ""] = text.split(MARK);
  return (
    <>
      {before}
      {children}
      {after}
    </>
  );
}

function Path({ dir }: { dir: string }) {
  return (
    <span translate="no" className="break-all">
      {dir}
    </span>
  );
}

/** The heading: how the backup stands. */
function Title({ status }: { status: Status }): ReactNode {
  switch (status.kind) {
    case "running": {
      if (status.total === 0) return t("backup.running");
      const percent = formatPercent(Math.floor((100 * Math.min(status.done, status.total)) / status.total));
      return <span data-format>{t("backup.runningShare", { percent })}</span>;
    }
    case "failed":
      return t("backup.failed");
    case "none":
      return t("backup.none");
    case "notYet":
      return t("backup.notYet");
    case "incomplete":
      return t("backup.incomplete");
    case "done":
      return (
        <Sentence text={t("backup.complete", { ago: MARK })}>
          <span title={formatInstant(status.time)}>
            <Ago iso={status.time} />
          </span>
        </Sentence>
      );
  }
}

/**
 * The line under the state: where to, how far, or what went wrong. `everything`: no library was left out. `fetches`: the
 * bytes a backup reads from the storage of the originals.
 */
function StatusLine({ status, dir, everything, fetches }: { status: Status; dir: string; everything: boolean; fetches: number | undefined }): ReactNode {
  switch (status.kind) {
    case "running":
      return status.total > 0 ? (
        <span data-format>
          <Sentence text={t("backup.progressOf", { done: formatBytes(status.done), total: formatBytes(status.total), dir: MARK })}>
            <Path dir={dir} />
          </Sentence>
        </span>
      ) : null;
    case "failed":
      return (
        <>
          <p>
            <Moment iso={status.time} />
          </p>
          <p lang="en" translate="no" className="break-words text-danger">
            {status.message}
          </p>
        </>
      );
    case "none":
      return (
        <>
          <p>{t("backup.noneHint")}</p>
          {status.settable ? null : <p>{t("backup.needLogin")}</p>}
        </>
      );
    case "notYet":
      return fetches === undefined ? null : <p>{t("backup.firstFetches", { size: formatBytes(fetches) })}</p>;
    case "incomplete":
      return (
        <p>
          {status.count > 0 ? (
            <>
              <span>{t("backup.notCopied", { count: status.count })}</span>
              {" · "}
            </>
          ) : null}
          <Moment iso={status.time} />
        </p>
      );
    case "done":
      return (
        <p>
          <Sentence text={t(everything ? "backup.everythingInto" : "backup.into", { dir: MARK })}>
            <Path dir={dir} />
          </Sentence>
        </p>
      );
  }
}

/** A running backup's bar: without a total only the track shows, and the badge turns. */
function Progress({ status }: { status: Extract<Status, { kind: "running" }> }) {
  const known = status.total > 0;
  return <progress aria-label={t("backup.progressName")} className={`${progressBar} w-full`} {...(known ? { value: Math.min(status.done, status.total), max: status.total } : {})} />;
}

/** `putting`: missing files are being put back or a backup copied, and the server refuses another folder until it ends. */
function Settings({ answer, fixed, putting, onChange }: { answer: BackupAnswer; fixed: boolean; putting: boolean; onChange: () => void }) {
  const set = answer.dir !== undefined;
  const encrypted = useEncrypted();
  return (
    <Rows>
      <Row icon={<FolderIcon />} label={t("backup.folder")} hint={fixed ? <FixedNote /> : undefined}>
        {set ? (
          <span translate="no" className="min-w-0 break-all text-muted">
            {answer.dir}
          </span>
        ) : (
          <span className="text-muted">{t("backup.folderKinds")}</span>
        )}
        {set && !fixed && answer.settable && answer.running === undefined ? (
          <Button variant="bare" aria-label={t("backup.changeFolder")} className="-my-2 -mr-3 flex-none" disabled={putting} onClick={onChange}>
            {t("backup.change")}
          </Button>
        ) : null}
      </Row>
      {set ? (
        <Row icon={<LockIcon />} label={t("backup.password")} hint={encrypted && answer.password !== true ? t("backup.encrypted") : undefined}>
          <span className="text-muted">{answer.password === true ? t("backup.on") : t("backup.off")}</span>
        </Row>
      ) : null}
      {set && answer.external_libraries.length > 0 ? (
        <Row icon={<PhotosIcon />} label={t("backup.externalLibraries")} hint={encrypted && answer.external === true ? t("backup.externalEncrypted") : undefined}>
          <Pill tone={answer.external === true ? "ok" : "neutral"}>{answer.external === true ? t("backup.included") : t("backup.notIncluded")}</Pill>
        </Row>
      ) : null}
    </Rows>
  );
}

const wrongText = (wrong: string): string =>
  wrong === "missing" ? t("backup.wrongMissing") : wrong === "damaged" ? t("backup.wrongDamaged") : wrong === "unreadable" ? t("backup.wrongUnreadable") : wrong;

function LibraryName({ slug, libraries }: { slug: string; libraries: Library[] }) {
  return <span translate="no">{libraries.find((library) => library.slug === slug)?.name ?? slug}</span>;
}

/** The files the last backup could not copy. */
function Problems({ last, libraries }: { last: NonNullable<BackupAnswer["last"]>; libraries: Library[] }) {
  const problems = last.problems ?? [];
  const count = last.problem_count ?? problems.length;
  if (problems.length === 0) return null;
  const rest = problems.slice(SHOWN);
  // The server sends only so many.
  const fewer = count > problems.length ? <p>{t("backup.problemsShown", { shown: problems.length, count })}</p> : null;
  const rows = (some: typeof problems) => (
    <Rows list>
      {some.map((problem, index) => (
        <li key={index}>
          <Row
            icon={<FileIcon />}
            label={
              <span translate="no" className="break-all">
                {problem.file}
              </span>
            }
            hint={problem.library === undefined ? undefined : <LibraryName slug={problem.library} libraries={libraries} />}
          >
            <Pill tone="attention">{wrongText(problem.wrong)}</Pill>
          </Row>
        </li>
      ))}
    </Rows>
  );
  return (
    <Group title={t("backup.notCopiedTitle")} foot={rest.length === 0 ? fewer : undefined}>
      {rows(problems.slice(0, SHOWN))}
      {rest.length > 0 ? (
        <Disclosure summary={t("restore.showAll", { count: problems.length })}>
          {fewer === null ? null : <div className="text-xs text-muted">{fewer}</div>}
          {rows(rest)}
        </Disclosure>
      ) : null}
    </Group>
  );
}

function LeftOut({ slugs, libraries }: { slugs: string[]; libraries: Library[] }) {
  return (
    <p className="break-words rounded-[11px] bg-warn px-3.5 py-2.5 text-warn-ink">
      {t("backup.notCovered")}{" "}
      {slugs.map((slug, index) => (
        <span key={slug}>
          {index > 0 ? ", " : null}
          <LibraryName slug={slug} libraries={libraries} />
        </span>
      ))}
    </p>
  );
}

/** What a shell still reads inside double quotes. */
const UNSAFE = /["$`!]/;

/** A command is the same in every language, so it is here and not in the catalogue. */
const pruneCommand = (dir: string, password: boolean): string =>
  `fotela backup prune --from "${UNSAFE.test(dir) ? "<backup folder>" : dir}" --apply${password ? " --password-stdin" : ""}`;

/** Said before the first folder is chosen. */
function Holds() {
  return (
    <Group title={t("backup.has")}>
      <Rows>
        <Row icon={<PhotosIcon />} label={t("backup.hasPhotos")} />
        <Row icon={<PeopleIcon />} label={t("backup.hasAccounts")} />
        <Row icon={<RefreshIcon />} label={t("backup.hasNew")} />
      </Rows>
    </Group>
  );
}

function Prune({ dir, password }: { dir: string; password: boolean }) {
  return (
    <Disclosure summary={t("backup.commands")}>
      <p className="text-sm">{t("backup.prune")}</p>
      <code translate="no" lang="en" className="block rounded bg-field px-3 py-2 break-words select-all">
        {pruneCommand(dir, password)}
      </code>
    </Disclosure>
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
  const fixed = useFixed("backup");
  const [changing, setChanging] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const set = administrator && backup.data?.supported === true && backup.data.dir !== undefined;
  const jobs = useJobs({ enabled: set });
  const list = useBackups({ enabled: set });
  const server = useServerState({ enabled: administrator }).data;
  // Only where the originals are in a storage: reading them all from there may cost money.
  const far = server?.originals === undefined ? 0 : (server.resources.originals_bytes ?? 0);
  const fetches = far > 0 ? far : undefined;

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
        <SettingsPage title={t("backup.title")}>
          <ErrorText error={backup.error} />
          <div>
            <Button onClick={() => void backup.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        </SettingsPage>
      );
    }
    return <LoadingPage />;
  }
  const known = libraries.data ?? [];
  if (!answer.supported) {
    return (
      <SettingsPage title={t("backup.title")}>
        <p>{t("backup.notSupported")}</p>
      </SettingsPage>
    );
  }
  const { dir, last } = answer;
  const left = answer.external === true ? (last?.not_covered ?? []) : [];
  // With a library the backup has not got, or external ones not included, it is not said to have everything.
  const everything = (last?.not_covered?.length ?? 0) === 0 && (answer.external_libraries.length === 0 || answer.external === true);
  const status = statusOf(answer);
  const look = LOOK[status.kind];
  const busy = jobs.data?.running !== undefined;
  // A backup starts beside a putting back or a copy; nothing that restores does.
  const putting = jobs.data?.beside !== undefined;
  return (
    <SettingsPage title={t("backup.title")}>
      <StatusCard
        tone={look.tone}
        icon={<look.Icon size={24} />}
        title={<Title status={status} />}
        detail={<StatusLine status={status} dir={dir ?? ""} everything={everything} fetches={fetches} />}
        action={
          answer.running !== undefined ? null : dir !== undefined ? (
            <>
              {status.kind === "incomplete" ? (
                <Button disabled={busy || putting} onClick={() => setRestoring(true)}>
                  {t("backup.putBack")}
                </Button>
              ) : null}
              <Button variant="go" disabled={start.isPending || busy} onClick={() => start.mutate()}>
                {t("backup.backUpNow")}
              </Button>
            </>
          ) : answer.settable && !fixed ? (
            <Button variant="go" onClick={() => setChanging(true)}>
              {t("backup.setFolder")}
            </Button>
          ) : null
        }
      >
        {status.kind === "running" ? <Progress status={status} /> : null}
        <ErrorText error={start.error} />
      </StatusCard>
      {left.length > 0 ? <LeftOut slugs={left} libraries={known} /> : null}
      {last !== undefined ? <Problems last={last} libraries={known} /> : null}
      <Busy jobs={jobs.data} shown={["backup", ...RESTORE_KINDS]} />
      {dir !== undefined ? <Backups dir={dir} list={list.data} jobs={jobs.data} libraries={known} onRestore={() => setRestoring(true)} /> : null}
      {dir === undefined ? <Holds /> : null}
      <Group title={t("backup.where")} foot={t("backup.madeByHand")}>
        <Settings answer={answer} fixed={fixed} putting={putting} onChange={() => setChanging(true)} />
      </Group>
      {dir !== undefined && !fixed ? <Prune dir={dir} password={answer.password === true} /> : null}
      {changing ? <FolderDialog current={answer} onClose={() => setChanging(false)} /> : null}
      {restoring ? (
        <RestoreDialog
          backups={list.data?.backups ?? []}
          settable={answer.settable}
          intoStorage={list.data?.into_storage === true}
          fetches={fetches}
          onClose={() => setRestoring(false)}
        />
      ) : null}
    </SettingsPage>
  );
}
