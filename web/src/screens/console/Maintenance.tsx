// Administration → Checks and trash: checking the libraries, and emptying the trash of what has been in it long enough.
import { type FormEvent, useRef, useState } from "react";
import { useEmptyTrash, useJobs, useLibraries, useServerState, useTrashPlan, useVerify } from "../../api/queries";
import type { Jobs, Library, TrashFinding, TrashPlan, VerifyFinding } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AlertIcon, Button, CheckIcon, Dialog, Group, Row, Rows, ShieldIcon, TrashIcon } from "../../ui";
import { busy, ConsolePage, JobEnded, JobRunning, Moment, NeedsLogin, OwnPassword, Said, useLack, useLoginOff, wrongPassword } from "./parts";

const DAY_S = 86_400;

const nameOf = (slug: string, libraries: Library[]) => libraries.find((one) => one.slug === slug)?.name ?? slug;

function VerifyFound({ found, libraries }: { found: VerifyFinding; libraries: Library[] }) {
  return (
    <>
      <span className="text-xs text-muted">
        <span className={found.level === "error" ? "text-danger" : undefined}>{found.level === "error" ? t("jobs.levelError") : t("jobs.levelWarning")}</span>
        {" · "}
        <span translate="no">{nameOf(found.library, libraries)}</span>
        {" · "}
        <Said>{found.kind}</Said>
      </span>
      <Said className="break-all">{found.subject}</Said>
      <Said className="break-words">{found.detail}</Said>
    </>
  );
}

function TrashFound({ found, libraries }: { found: TrashFinding; libraries: Library[] }) {
  return (
    <>
      <span translate="no" className="text-xs text-muted">
        {nameOf(found.library, libraries)}
      </span>
      <Said className="break-all">{found.locator}</Said>
      <Said className="break-all text-muted">{found.content_hash}</Said>
    </>
  );
}

/** The two kinds of check, each with what it does and Check now. */
function Check({ jobs }: { jobs: Jobs }) {
  const verify = useVerify();
  // A job beside the desk, such as a copy that takes days, keeps no check waiting.
  const job = jobs.running;
  const running = job?.kind === "verify" ? job : undefined;
  const off = job !== undefined || verify.isPending;
  return (
    <Group title={t("maintenance.verify")} foot={job === undefined ? undefined : busy(job)}>
      <Rows>
        <Row icon={<ShieldIcon />} label={t("maintenance.quick")} hint={t("maintenance.quickHint")}>
          <Button aria-label={t("maintenance.quickStart")} disabled={off} onClick={() => verify.mutate(false)}>
            {t("maintenance.start")}
          </Button>
        </Row>
        <Row icon={<ShieldIcon />} label={t("maintenance.full")} hint={t("maintenance.fullHint")}>
          <Button aria-label={t("maintenance.fullStart")} disabled={off} onClick={() => verify.mutate(true)}>
            {t("maintenance.start")}
          </Button>
        </Row>
        {running !== undefined ? (
          <Row>
            <div className="flex min-w-0 flex-1 flex-col gap-1">
              <p>{t("maintenance.verifyingTitle")}</p>
              <JobRunning running={running} label={t("maintenance.verifying")} />
            </div>
          </Row>
        ) : null}
      </Rows>
      <ErrorText error={verify.error} />
    </Group>
  );
}

/** How the last check ended, in its tone, and what it found. */
function LastCheck({ jobs, libraries }: { jobs: Jobs; libraries: Library[] }) {
  const last = jobs.last.verify;
  // A check is ok when it found no errors; it may still have found warnings.
  const warned = last !== undefined && last.ok && (last.findings?.length ?? 0) > 0;
  return (
    <Group title={t("maintenance.lastVerify")}>
      <Rows>
        {last === undefined ? (
          <Row icon={<ShieldIcon />} label={t("maintenance.notVerified")} />
        ) : (
          <>
            <Row
              head
              tone={!last.ok ? "bad" : warned ? "attention" : "ok"}
              icon={last.ok && !warned ? <CheckIcon /> : <AlertIcon />}
              label={!last.ok ? t("maintenance.foundProblems") : warned ? t("maintenance.foundWarnings") : t("maintenance.allGood")}
              hint={<Moment iso={last.finished} />}
            />
            <Row>
              <JobEnded<VerifyFinding>
                title={t("maintenance.report")}
                ended={last}
                findings={last.findings}
                finding={(found) => <VerifyFound found={found} libraries={libraries} />}
              />
            </Row>
          </>
        )}
      </Rows>
    </Group>
  );
}

function EmptyDialog({ plan, onClose }: { plan: TrashPlan; onClose: () => void }) {
  const empty = useEmptyTrash();
  const lack = useLack();
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const assets = plan.libraries.reduce((sum, one) => sum + one.assets, 0);
  const leftovers = plan.libraries.reduce((sum, one) => sum + one.leftovers, 0);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = lack(own);
    setProblem(found);
    if (found !== null) return;
    empty.mutate(own, {
      onSuccess: () => {
        setOwn("");
        onClose();
      },
      onError: (error) => {
        if (!wrongPassword(error)) return;
        setOwn("");
        ownField.current?.focus();
      },
    });
  };
  return (
    <Dialog title={t("maintenance.dialogTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        {assets > 0 ? <p>{t("maintenance.dialogText", { count: assets })}</p> : null}
        {leftovers > 0 ? <p>{t("maintenance.leftoversText")}</p> : null}
        <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem} />
        <ErrorText error={empty.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="bad" disabled={empty.isPending}>
            {t("maintenance.confirm")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function EmptyTrash({ jobs, libraries }: { jobs: Jobs; libraries: Library[] }) {
  const plan = useTrashPlan({ enabled: useAdministrator() });
  const server = useServerState({ enabled: useAdministrator() }).data;
  const loginOff = useLoginOff();
  const [asking, setAsking] = useState(false);
  const running = jobs.running?.kind === "trash" ? jobs.running : undefined;
  const last = jobs.last.trash;
  const answer = plan.data;
  const shown = answer?.libraries.filter((one) => one.assets > 0 || one.leftovers > 0) ?? [];
  const days = Math.round((answer?.older_than_s ?? 0) / DAY_S);
  return (
    <Group
      title={t("maintenance.trash")}
      action={
        answer === undefined || loginOff ? undefined : (
          <Button variant="bad" disabled={answer.refused !== undefined || jobs.running !== undefined || shown.length === 0} onClick={() => setAsking(true)}>
            {t("maintenance.emptyNow")}
          </Button>
        )
      }
      foot={
        answer === undefined ? undefined : (
          <>
            {t("maintenance.trashLead")}
            {server === undefined ? null : <> {server.empty_trash ? t("maintenance.daily") : t("maintenance.onlyHere")}</>}
          </>
        )
      }
    >
      {answer === undefined ? (
        plan.isError ? (
          <>
            <ErrorText error={plan.error} />
            <div>
              <Button onClick={() => void plan.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          </>
        ) : (
          <p aria-busy="true" className="px-1 text-muted">
            {t("common.loading")}
          </p>
        )
      ) : (
        <Rows>
          {shown.length === 0 ? (
            <Row icon={<TrashIcon />}>
              <p className="text-muted">{t("maintenance.nothing")}</p>
            </Row>
          ) : (
            <Rows list>
              {shown.map((one) => (
                <li key={one.slug}>
                  <Row
                    icon={<TrashIcon />}
                    label={<span translate="no">{nameOf(one.slug, libraries)}</span>}
                    hint={
                      <>
                        {one.assets > 0 ? t("maintenance.trashHint", { count: one.assets, size: formatBytes(one.bytes), days }) : null}
                        {one.assets > 0 && one.leftovers > 0 ? " · " : null}
                        {one.leftovers > 0 ? t("maintenance.leftovers", { count: one.leftovers }) : null}
                      </>
                    }
                  />
                </li>
              ))}
            </Rows>
          )}
          {answer.refused !== undefined ? (
            <Row tone="attention" icon={<AlertIcon />}>
              <div className="min-w-0">
                <p>{t("maintenance.refused")}</p>
                <p className="break-words">
                  <Said>{answer.refused}</Said>
                </p>
              </div>
            </Row>
          ) : null}
          {running !== undefined ? (
            <Row>
              <JobRunning running={running} label={t("maintenance.emptying")} />
            </Row>
          ) : shown.length > 0 && loginOff ? (
            <Row>
              <NeedsLogin />
            </Row>
          ) : null}
          {last !== undefined ? (
            <Row>
              <JobEnded<TrashFinding>
                title={t("maintenance.lastTrash")}
                ended={last}
                findings={last.findings}
                finding={(found) => <TrashFound found={found} libraries={libraries} />}
              />
            </Row>
          ) : null}
        </Rows>
      )}
      {asking && answer !== undefined ? <EmptyDialog plan={answer} onClose={() => setAsking(false)} /> : null}
    </Group>
  );
}

export function Maintenance() {
  const administrator = useAdministrator();
  const jobs = useJobs({ enabled: administrator });
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  return (
    <ConsolePage title={t("maintenance.title")} query={jobs}>
      {(state) => (
        <>
          <Check jobs={state} />
          <LastCheck jobs={state} libraries={libraries} />
          <EmptyTrash jobs={state} libraries={libraries} />
        </>
      )}
    </ConsolePage>
  );
}
