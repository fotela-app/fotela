// Settings → Maintenance: verifying the libraries, and emptying the trash of what has been in it long enough.
import { type FormEvent, useRef, useState } from "react";
import { useEmptyTrash, useJobs, useLibraries, useTrashPlan, useVerify } from "../../api/queries";
import type { Jobs, Library, TrashFinding, TrashPlan, VerifyFinding } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AlertIcon, Button, Dialog, Group, RefreshIcon, Row, Rows, ShieldIcon, StatusCard, Switch, type Tone, TrashIcon } from "../../ui";
import { Busy, ConsolePage, JobEnded, JobRunning, Moment, NeedsLogin, OwnPassword, Said, useLoginOff, wrongPassword } from "./parts";

const DAY_S = 86_400;

const nameOf = (slug: string, libraries: Library[]) => libraries.find((one) => one.slug === slug)?.name ?? slug;

function VerifyFound({ found, libraries }: { found: VerifyFinding; libraries: Library[] }) {
  return (
    <>
      <span className="text-sm text-muted">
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
      <span translate="no" className="text-sm text-muted">
        {nameOf(found.library, libraries)}
      </span>
      <Said className="break-all">{found.locator}</Said>
      <Said className="break-all text-muted">{found.content_hash}</Said>
    </>
  );
}

/** How the libraries stand by the last verify, and Verify now; the choice of a full read, and what the last one found. */
function Verify({ jobs, libraries }: { jobs: Jobs; libraries: Library[] }) {
  const verify = useVerify();
  const [full, setFull] = useState(false);
  const running = jobs.running?.kind === "verify" ? jobs.running : undefined;
  const last = jobs.last.verify;
  // A verify is ok when it found no errors; it may still have found warnings.
  const warned = last !== undefined && last.ok && (last.findings?.length ?? 0) > 0;
  const tone: Tone = running !== undefined ? "busy" : last === undefined ? "neutral" : last.ok && !warned ? "ok" : "attention";
  const title =
    running !== undefined
      ? t("maintenance.verifyingTitle")
      : last === undefined
        ? t("maintenance.notVerified")
        : !last.ok
          ? t("maintenance.foundProblems")
          : warned
            ? t("maintenance.foundWarnings")
            : t("maintenance.allGood");
  return (
    <>
      <StatusCard
        tone={tone}
        icon={<ShieldIcon size={24} />}
        title={title}
        detail={
          running !== undefined ? undefined : last === undefined ? (
            t("maintenance.verifyLead")
          ) : (
            <>
              {t("maintenance.verified")} <Moment iso={last.finished} />
            </>
          )
        }
        action={
          running !== undefined ? undefined : (
            <Button variant={last === undefined ? "go" : "plain"} disabled={verify.isPending} onClick={() => verify.mutate(full)}>
              <RefreshIcon />
              {t("maintenance.start")}
            </Button>
          )
        }
      >
        {running !== undefined ? <JobRunning running={running} label={t("maintenance.verifying")} /> : null}
        <ErrorText error={verify.error} />
      </StatusCard>
      <Group title={t("maintenance.verify")} foot={last === undefined ? undefined : t("maintenance.verifyLead")}>
        <Rows>
          <Row label={t("maintenance.full")} hint={t("maintenance.fullHint")}>
            <Switch label={t("maintenance.full")} checked={full} disabled={running !== undefined} onChange={setFull} />
          </Row>
          {last !== undefined ? (
            <Row>
              <JobEnded<VerifyFinding>
                title={t("maintenance.lastVerify")}
                ended={last}
                findings={last.findings}
                finding={(found) => <VerifyFound found={found} libraries={libraries} />}
              />
            </Row>
          ) : null}
        </Rows>
      </Group>
    </>
  );
}

function EmptyDialog({ plan, onClose }: { plan: TrashPlan; onClose: () => void }) {
  const empty = useEmptyTrash();
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const assets = plan.libraries.reduce((sum, one) => sum + one.assets, 0);
  const leftovers = plan.libraries.reduce((sum, one) => sum + one.leftovers, 0);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = own === "" ? t("jobs.yourPasswordEmpty") : null;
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
  const loginOff = useLoginOff();
  const [asking, setAsking] = useState(false);
  const running = jobs.running?.kind === "trash" ? jobs.running : undefined;
  const last = jobs.last.trash;
  const answer = plan.data;
  const shown = answer?.libraries.filter((one) => one.assets > 0 || one.leftovers > 0) ?? [];
  return (
    <Group title={t("maintenance.trash")} foot={answer === undefined ? undefined : t("maintenance.trashLead", { count: Math.round(answer.older_than_s / DAY_S) })}>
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
            <ul className="divide-y divide-line">
              {shown.map((one) => (
                <li key={one.slug}>
                  <Row
                    icon={<TrashIcon />}
                    label={<span translate="no">{nameOf(one.slug, libraries)}</span>}
                    hint={
                      <>
                        {t("common.photos", { count: one.assets })} · <span data-format>{formatBytes(one.bytes)}</span>
                        {one.leftovers > 0 ? <> · {t("maintenance.leftovers", { count: one.leftovers })}</> : null}
                      </>
                    }
                  />
                </li>
              ))}
            </ul>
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
          ) : shown.length === 0 ? null : loginOff ? (
            <Row>
              <NeedsLogin />
            </Row>
          ) : (
            <Row>
              <Button variant="bad" className="min-h-11 px-3 text-sm rail:min-h-9" disabled={answer.refused !== undefined} onClick={() => setAsking(true)}>
                {t("maintenance.emptyNow")}
              </Button>
            </Row>
          )}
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
          <Busy jobs={state} shown={["verify", "trash"]} />
          <Verify jobs={state} libraries={libraries} />
          <EmptyTrash jobs={state} libraries={libraries} />
        </>
      )}
    </ConsolePage>
  );
}
