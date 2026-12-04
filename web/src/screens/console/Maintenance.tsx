// Settings → Maintenance: verifying the libraries, and emptying the trash of what has been in it long enough.
import { type FormEvent, useRef, useState } from "react";
import { useEmptyTrash, useJobs, useLibraries, useTrashPlan, useVerify } from "../../api/queries";
import type { Jobs, Library, TrashFinding, TrashPlan, VerifyFinding } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Button, Dialog } from "../../ui";
import { Busy, ConsolePage, JobEnded, JobRunning, NeedsLogin, OwnPassword, Said, useLoginOff, wrongPassword } from "./parts";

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

function Verify({ jobs, libraries }: { jobs: Jobs; libraries: Library[] }) {
  const verify = useVerify();
  const [full, setFull] = useState(false);
  const running = jobs.running?.kind === "verify" ? jobs.running : undefined;
  const last = jobs.last.verify;
  return (
    <section className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{t("maintenance.verify")}</h2>
        <p className="text-muted">{t("maintenance.verifyLead")}</p>
      </div>
      {running !== undefined ? (
        <JobRunning running={running} label={t("maintenance.verifying")} />
      ) : (
        <>
          <label className="flex min-h-11 items-center gap-3">
            <input type="checkbox" checked={full} onChange={(event) => setFull(event.target.checked)} className="size-5 flex-none" />
            <span>{t("maintenance.full")}</span>
          </label>
          <ErrorText error={verify.error} />
          <div>
            <Button variant="go" disabled={verify.isPending} onClick={() => verify.mutate(full)}>
              {t("maintenance.start")}
            </Button>
          </div>
        </>
      )}
      {last !== undefined ? (
        <JobEnded<VerifyFinding>
          title={t("maintenance.lastVerify")}
          ended={last}
          findings={last.findings}
          finding={(found) => <VerifyFound found={found} libraries={libraries} />}
        />
      ) : null}
    </section>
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
    <section className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{t("maintenance.trash")}</h2>
        {answer !== undefined ? <p className="text-muted">{t("maintenance.trashLead", { count: Math.round(answer.older_than_s / DAY_S) })}</p> : null}
      </div>
      {answer === undefined ? (
        plan.isError ? (
          <>
            <ErrorText error={plan.error} />
            <div>
              <Button onClick={() => void plan.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          </>
        ) : (
          <p aria-busy="true" className="text-muted">
            {t("common.loading")}
          </p>
        )
      ) : (
        <>
          {shown.length === 0 ? (
            <p>{t("maintenance.nothing")}</p>
          ) : (
            <ul className="flex flex-col gap-1">
              {shown.map((one) => (
                <li key={one.slug} className="min-w-0 break-words">
                  <span translate="no" className="font-semibold">
                    {nameOf(one.slug, libraries)}
                  </span>
                  {": "}
                  {t("common.photos", { count: one.assets })} · <span data-format>{formatBytes(one.bytes)}</span>
                  {one.leftovers > 0 ? <> · {t("maintenance.leftovers", { count: one.leftovers })}</> : null}
                </li>
              ))}
            </ul>
          )}
          {answer.refused !== undefined ? (
            <div className="rounded bg-warn px-3.5 py-3 text-warn-ink">
              <p>{t("maintenance.refused")}</p>
              <p className="break-words">
                <Said>{answer.refused}</Said>
              </p>
            </div>
          ) : null}
          {running !== undefined ? (
            <JobRunning running={running} label={t("maintenance.emptying")} />
          ) : shown.length === 0 ? null : loginOff ? (
            <NeedsLogin />
          ) : (
            <div>
              <Button variant="bad" disabled={answer.refused !== undefined} onClick={() => setAsking(true)}>
                {t("maintenance.emptyNow")}
              </Button>
            </div>
          )}
          {asking ? <EmptyDialog plan={answer} onClose={() => setAsking(false)} /> : null}
        </>
      )}
      {last !== undefined ? (
        <JobEnded<TrashFinding>
          title={t("maintenance.lastTrash")}
          ended={last}
          findings={last.findings}
          finding={(found) => <TrashFound found={found} libraries={libraries} />}
        />
      ) : null}
    </section>
  );
}

export function Maintenance() {
  const administrator = useAdministrator();
  const jobs = useJobs({ enabled: administrator });
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  return (
    <ConsolePage title={t("maintenance.title")} lead={t("maintenance.lead")} query={jobs}>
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
