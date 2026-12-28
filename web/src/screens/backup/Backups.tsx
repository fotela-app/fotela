// The backups there are, with what is being restored or was: the Backups group of the Backup page.
import { type ReactNode, useState } from "react";
import { useBackupLook, usePutBack, useReadJob } from "../../api/queries";
import type { Backups as List, BackupLook, Jobs, Library, OneBackup } from "../../api/shapes";
import { formatBytes, formatDuration, formatInstant, formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { AlertIcon, Button, CheckIcon, Disclosure, Group, Pill, progressBar, Row, Rows } from "../../ui";
import { Moment, Said } from "../console/parts";

/** So many are shown until all are asked for. */
const NEWEST = 5;
/** What a shell still reads inside double quotes. */
const UNSAFE = /["$`!]/;

/** A command is the same in every language, so it is here and not in the catalogue. */
const serveCommand = (dir: string): string => `fotela --data "${UNSAFE.test(dir) ? "<folder>" : dir}" serve`;
/** `from`: the backup folder. */
const restoreCommand = (from: string, backup: string, to: CopyStorage): string =>
  `fotela backup restore "<new folder>" --from "${UNSAFE.test(from) ? "<backup folder>" : from}" --at ${backup} --originals storage --endpoint ${to.endpoint} --bucket ${to.bucket} --folder ${to.folder}${to.region === "auto" ? "" : ` --region ${to.region}`} --key-file <file with the key> --take-over`;

type Running = NonNullable<Jobs["running"]>;
type Last = Jobs["last"];
type CopyStorage = NonNullable<NonNullable<NonNullable<Last["copy"]>["findings"]>["storage"]>;
export const RESTORE_KINDS = ["look", "put_back", "copy"] as const;
type Kind = (typeof RESTORE_KINDS)[number];

const isOurs = (kind: string): kind is Kind => (RESTORE_KINDS as readonly string[]).includes(kind);

function Working({ running }: { running: Running }) {
  const { done, total } = running.progress;
  const bytes = running.kind === "copy" && running.step !== "check";
  const size = bytes ? formatBytes : formatNumber;
  const copying =
    running.step === "try" ? t("restore.trying") : running.step === "send" ? t("restore.sending") : running.step === "check" ? t("restore.checking") : t("restore.copying");
  const title = running.kind === "look" ? t("restore.looking") : running.kind === "put_back" ? t("restore.puttingBack") : copying;
  return (
    <Row>
      <div className="flex w-full min-w-0 flex-col gap-2 py-1">
        <div className="flex flex-wrap items-baseline justify-between gap-x-4">
          <h3 className="font-semibold">{title}</h3>
          {total > 0 ? (
            <span data-format aria-hidden="true" className="text-xs text-muted tabular-nums">
              {t("restore.progress", { done: size(Math.min(done, total)), total: size(total) })}
            </span>
          ) : null}
        </div>
        <progress aria-label={title} className={`${progressBar} w-full`} {...(total > 0 ? { value: Math.min(done, total), max: total } : {})} />
        {running.kind === "look" ? <p className="text-xs text-muted">{t("restore.lookingHint")}</p> : null}
        {running.step === "send" && running.storage !== undefined ? (
          <p className="text-xs text-muted">{t("restore.sendingTo", { folder: running.storage.folder, bucket: running.storage.bucket })}</p>
        ) : null}
      </div>
    </Row>
  );
}

/** How a job ended: a line that says it, what there is to say more, and what can be done. */
function Ended({ good, title, actions, more, children }: { good: boolean; title: string; actions: ReactNode; more?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-wrap items-start gap-x-3 gap-y-3 px-3.5 py-3">
      <span className={`flex flex-none pt-0.5 ${good ? "text-good" : "text-danger"}`}>{good ? <CheckIcon /> : <AlertIcon />}</span>
      <div className="flex min-w-0 flex-[1_1_14rem] flex-col gap-1">
        <h3 className="font-semibold">{title}</h3>
        {children}
      </div>
      {/* On a phone the buttons come last, under what is folded away; beside the title otherwise. */}
      <div className="flex flex-wrap gap-2 max-rail:order-last max-rail:w-full max-rail:[&>*]:grow">{actions}</div>
      {more === undefined ? null : <div className="w-full min-w-0 rail:pl-8">{more}</div>}
    </div>
  );
}

function Files({ shown, count, children }: { shown: number; count: number; children: ReactNode }) {
  if (shown === 0) return null;
  return (
    <Disclosure summary={t("restore.showFiles")}>
      {count > shown ? <p className="text-xs text-muted">{t("restore.shown", { shown, count })}</p> : null}
      <ul className="flex flex-col">{children}</ul>
    </Disclosure>
  );
}

function File({ library, file, children }: { library: string; file: string; children: ReactNode }) {
  return (
    <li className="flex min-w-0 flex-col gap-0.5 border-b border-line py-2 text-sm last:border-b-0">
      <span translate="no" className="text-muted">
        {library}
      </span>
      <span translate="no" className="break-all">
        {file}
      </span>
      {children}
    </li>
  );
}

type End = { finished: string; onRead: () => void; nameOf: (slug: string) => string };

function Found({ look, onRead, nameOf }: { look: BackupLook } & End) {
  const put = usePutBack();
  const { look_id, count = 0, held = 0, remade = 0, bare = 0, again = 0, files = [] } = look;
  const back = held + remade;
  if (look_id === undefined) return null;
  const read = <Button onClick={onRead}>{back > 0 ? t("restore.notNow") : t("restore.done")}</Button>;
  if (count === 0) {
    return (
      <Ended good title={t("restore.nothing")} actions={read}>
        <p className="text-xs text-muted">{look.full === true ? t("restore.nothingFull") : t("restore.nothingQuick")}</p>
        {again > 0 ? <p className="text-xs text-muted">{t("restore.again", { count: again })}</p> : null}
      </Ended>
    );
  }
  const parts = [held > 0 ? t("restore.held", { count: held }) : null, remade > 0 ? t("restore.remade", { count: remade }) : null, back === 0 ? t("restore.heldNone") : back < count ? t("restore.notHeld", { count: count - back }) : null];
  return (
    <Ended
      good={false}
      title={t("restore.lost", { count })}
      actions={
        <>
          {read}
          {back > 0 ? (
            <Button variant="go" disabled={put.isPending} onClick={() => put.mutate(look_id)}>
              {t("restore.putBack", { count: back })}
            </Button>
          ) : null}
        </>
      }
      more={
        <Files shown={files.length} count={count}>
          {files.map((one) => (
            <File key={one.file} library={nameOf(one.library)} file={one.file}>
              <span>
                {one.wrong === "damaged" ? t("restore.damaged") : one.wrong === "unlisted" ? t("restore.unlisted") : t("restore.missing")}
                {" · "}
                {one.backup !== undefined ? t("restore.inBackup", { time: formatInstant(one.backup) }) : one.remade !== undefined ? t("restore.fromPhoto") : <span className="text-danger">{t("restore.inNone")}</span>}
              </span>
            </File>
          ))}
        </Files>
      }
    >
      <p className="text-xs text-muted">{parts.filter((part) => part !== null).join(" · ")}</p>
      {bare > 0 ? <p className="text-sm">{t("restore.bare", { count: bare })}</p> : null}
      {again > 0 ? <p className="text-xs text-muted">{t("restore.again", { count: again })}</p> : null}
      <ErrorText error={put.error} />
    </Ended>
  );
}

function PutBack({ last, onRead, nameOf }: { last: NonNullable<Last["put_back"]> } & End) {
  const read = <Button onClick={onRead}>{t("restore.done")}</Button>;
  const found = last.findings;
  if (found === undefined) {
    return (
      <Ended good={false} title={t("restore.backFailed")} actions={read}>
        <Said className="text-sm break-words">{last.summary}</Said>
        <p className="text-xs text-muted">{t("restore.backFailedHint")}</p>
      </Ended>
    );
  }
  return (
    <Ended
      good={found.left_count === 0}
      title={found.done === 0 ? t("restore.backNone") : t("restore.backDone", { count: found.done })}
      actions={read}
      more={
        <Files shown={found.left.length} count={found.left_count}>
          {found.left.map((one) => (
            <File key={one.file} library={nameOf(one.library)} file={one.file}>
              <Said className="break-words">{one.why}</Said>
            </File>
          ))}
        </Files>
      }
    >
      {(found.bare ?? 0) > 0 ? <p className="text-sm">{t("restore.backBare", { count: found.bare ?? 0 })}</p> : null}
      {found.left_count > 0 ? <p className="text-xs text-muted">{t("restore.backLeft", { count: found.left_count })}</p> : null}
    </Ended>
  );
}

function Command({ children }: { children: string }) {
  return (
    <code translate="no" lang="en" className="block rounded bg-field px-3 py-2 text-sm break-words select-all">
      {children}
    </code>
  );
}

/** `from`: the backup folder, for the command that goes on with a copy into a storage. */
function Copied({ last, from, onRead, nameOf }: { last: NonNullable<Last["copy"]>; from: string } & End) {
  const read = <Button onClick={onRead}>{t("restore.done")}</Button>;
  const found = last.findings;
  const to = found?.storage;
  if (found?.made !== true) {
    const summary = <Said className="text-sm break-words">{last.summary}</Said>;
    if (found === undefined || to === undefined) {
      return (
        <Ended good={false} title={t("restore.copyFailed")} actions={read}>
          {summary}
        </Ended>
      );
    }
    return (
      <Ended
        good={false}
        title={t("restore.copyFailed")}
        actions={read}
        more={
          found.sent === true && found.backup_id !== undefined ? (
            <Disclosure summary={t("restore.goOn")}>
              <p className="text-sm">{t("restore.goOnHint")}</p>
              <Command>{restoreCommand(from, found.backup_id, to)}</Command>
            </Disclosure>
          ) : undefined
        }
      >
        {found.silent === true ? (
          <p className="text-sm">{t("restore.stoppedSilent", { done: formatBytes(found.done ?? 0), total: formatBytes(found.total ?? 0) })}</p>
        ) : (
          summary
        )}
        <p className="text-xs text-muted">{found.sent === true ? t("restore.stays", { folder: to.folder, bucket: to.bucket }) : t("restore.nothingSent")}</p>
      </Ended>
    );
  }
  const errors = found.errors ?? 0;
  const left = found.external_not_restored ?? [];
  const aside = (found.watched ?? 0) > 0 || found.listening_set_aside === true;
  const notSent = found.not_sent ?? [];
  const unsent = found.not_sent_count ?? notSent.length;
  // Of a copy into a storage, what is there says what "every file was checked" and the originals' own folder say of one into a folder.
  const checked = found.not_checked != null ? t("restore.copyNotChecked") : to === undefined ? t("restore.copyChecked") : null;
  const said = [
    errors > 0 ? t("restore.copyErrorsHint") : checked,
    to === undefined ? null : t("restore.copyInStorage", { folder: to.folder, bucket: to.bucket }),
    to === undefined ? null : unsent > 0 ? t("restore.restSized") : t("restore.eachSized"),
    found.complete === false ? t("restore.copyNotComplete") : null,
    aside ? t("restore.copyAside") : null,
    found.search_helper_set_aside === true ? t("restore.copySearch") : null,
    found.workers_set_aside === true ? t("restore.copyWorkers") : null,
    found.sign_in_set_aside === true ? t("restore.copySignIn") : null,
    found.originals_set_aside === true && to === undefined ? t("restore.copyOriginals") : null,
    left.length > 0 ? t("restore.copyExternal", { libraries: left.map(nameOf).join(", ") }) : null,
  ];
  return (
    <Ended
      good={errors === 0 && unsent === 0}
      title={errors > 0 ? t("restore.copyErrors", { count: errors }) : unsent > 0 ? t("restore.notSent", { count: unsent }) : t("restore.copyReady")}
      actions={read}
      more={
        <>
          <Files shown={notSent.length} count={unsent}>
            {notSent.map((one) => (
              <File key={`${one.library}/${one.file}`} library={nameOf(one.library)} file={one.file}>
                <span>{one.wrong === "damaged" ? t("restore.sentDamaged") : t("restore.sentMissing")}</span>
              </File>
            ))}
          </Files>
          <Disclosure summary={t("restore.openCopy")}>
            <p className="text-sm">{t("restore.openCopyHint")}</p>
            <Command>{serveCommand(found.dir)}</Command>
          </Disclosure>
        </>
      }
    >
      <p translate="no" className="break-all">
        {found.dir}
      </p>
      <p className="text-xs text-muted">{said.filter((one) => one !== null).join(" ")}</p>
      {found.external_dir != null ? (
        <p className="text-xs text-muted">
          {t("restore.copyExternalDir")}{" "}
          <span translate="no" className="break-all">
            {found.external_dir}
          </span>
        </p>
      ) : null}
    </Ended>
  );
}

/** The last of the three to end, until it is put away. */
function latest(last: Last): { kind: Kind; finished: string } | undefined {
  return RESTORE_KINDS.flatMap((kind) => (last[kind] === undefined ? [] : [{ kind, finished: last[kind].finished }]))
    .sort((a, b) => (a.finished < b.finished ? 1 : -1))[0];
}

function Work({ jobs, from, nameOf }: { jobs: Jobs; from: string; nameOf: (slug: string) => string }) {
  const [read, setRead] = useReadJob();
  const look = useBackupLook();
  // A putting back or a copy goes on beside the other jobs, and none of ours starts meanwhile.
  if (jobs.beside !== undefined) return <Working running={jobs.beside} />;
  if (jobs.running !== undefined && isOurs(jobs.running.kind)) return <Working running={jobs.running} />;
  const end = latest(jobs.last);
  if (end === undefined || end.finished === read) return null;
  const rest: End = { finished: end.finished, onRead: () => setRead(end.finished), nameOf };
  const last = jobs.last[end.kind];
  if (last === undefined) return null;
  switch (end.kind) {
    case "look":
      if (!last.ok) {
        return (
          <Ended good={false} title={t("restore.lookFailed")} actions={<Button onClick={rest.onRead}>{t("restore.done")}</Button>}>
            <Said className="text-sm break-words">{last.summary}</Said>
          </Ended>
        );
      }
      return look.data === undefined ? null : <Found look={look.data} {...rest} />;
    case "put_back":
      return <PutBack last={last as NonNullable<Last["put_back"]>} {...rest} />;
    case "copy":
      return <Copied last={last as NonNullable<Last["copy"]>} from={from} {...rest} />;
  }
}

/** Decoration: the line beside it says the same in words. */
function SpaceBar({ used, total, free }: { used: number; total: number; free: number }) {
  const share = (bytes: number) => ({ width: `${Math.min(100, Math.max(0, (bytes / total) * 100))}%` });
  return (
    <div aria-hidden="true" className="hidden h-1.5 w-44 overflow-hidden rounded-full bg-line rail:flex">
      <span className="min-w-0.5 bg-accent" style={share(used)} />
      <span className="bg-edge" style={share(total - free - used)} />
    </div>
  );
}

function Space({ list, count }: { list: List; count: number }) {
  const { bytes, disk } = list;
  if (bytes === undefined || count === 0) return null;
  const used = t("restore.spaceUsed", { used: formatBytes(bytes), count });
  const free = disk === undefined ? null : t("restore.spaceFree", { free: formatBytes(disk.free), total: formatBytes(disk.total) });
  return (
    <Row
      label={t("restore.space")}
      hint={
        <span data-format>
          {used}
          {free === null ? null : ` · ${free}`}
        </span>
      }
    >
      {disk !== undefined && disk.total > 0 ? <SpaceBar used={bytes} total={disk.total} free={disk.free} /> : null}
    </Row>
  );
}

function One({ one }: { one: OneBackup }) {
  const { figures } = one;
  return (
    <li>
      <Row icon={one.complete ? <CheckIcon /> : <AlertIcon />} tone={one.complete ? "ok" : "attention"} label={<Moment iso={one.time} />} hint={figures === undefined ? undefined : <span data-format>{t("restore.took", { time: formatDuration(figures.seconds * 1000) })}</span>}>
        {one.complete ? null : <Pill tone="attention">{t("restore.notComplete")}</Pill>}
        {figures === undefined ? null : (
          <span data-format className="text-muted tabular-nums">
            {t("restore.added", { size: formatBytes(figures.added) })}
          </span>
        )}
      </Row>
    </li>
  );
}

/** The backups of the folder that is set, `dir`. `onRestore` opens the dialog. */
export function Backups({ dir, list, jobs, libraries, onRestore }: { dir: string; list: List | undefined; jobs: Jobs | undefined; libraries: Library[]; onRestore: () => void }) {
  const [all, setAll] = useState(false);
  const backups = list?.backups ?? [];
  const shown = all ? backups : backups.slice(0, NEWEST);
  const nameOf = (slug: string) => libraries.find((one) => one.slug === slug)?.name ?? slug;
  const reading = list === undefined || (list.looking && list.backups === undefined);
  return (
    <Group
      title={t("restore.backups")}
      foot={backups.length > 1 ? t("restore.note") : undefined}
      action={
        backups.length > 0 ? (
          <Button variant="bare" className="-my-2 -mr-3" disabled={jobs?.running !== undefined || jobs?.beside !== undefined} onClick={onRestore}>
            {t("restore.open")}
          </Button>
        ) : undefined
      }
    >
      {jobs === undefined ? null : (
        <div className="min-w-0 overflow-hidden rounded-[11px] bg-group empty:hidden" aria-live="polite">
          <Work jobs={jobs} from={dir} nameOf={nameOf} />
        </div>
      )}
      <Rows>
        {list?.problem === undefined ? null : (
          <Row icon={<AlertIcon />} tone="attention" label={t("restore.unreadable")} hint={<Said>{list.problem}</Said>} />
        )}
        {list === undefined ? null : <Space list={list} count={backups.length} />}
        {shown.length > 0 ? (
          <Rows list label={t("restore.backups")}>
            {shown.map((one) => (
              <One key={one.backup_id} one={one} />
            ))}
          </Rows>
        ) : list?.problem === undefined ? (
          <Row>
            <p className="text-muted">{reading ? t("restore.reading") : t("restore.empty")}</p>
          </Row>
        ) : null}
        {backups.length > shown.length ? (
          <Button variant="bare" className="w-full rounded-none" onClick={() => setAll(true)}>
            {t("restore.showAll", { count: backups.length })}
          </Button>
        ) : null}
      </Rows>
    </Group>
  );
}
