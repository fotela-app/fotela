// Settings → Libraries: every library with its counts, creating one, and scanning an external one.
import { type FormEvent, useRef, useState } from "react";
import { useBackup, useCreateLibrary, useLibraries, useJobs, useScan, useServerState } from "../../api/queries";
import type { Jobs, LibraryCounts, ScanFinding } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Button, Dialog, Field, inputClass } from "../../ui";
import { LibraryShareDialog } from "../../sharing/LibraryShareDialog";
import { FacesSetting } from "./Faces";
import { Busy, ConsolePage, JobEnded, JobRunning, LibraryName, NeedsLogin, OwnPassword, PathAndReason, useLoginOff, wrongPassword } from "./parts";

type Problem = { field: "slug" | "own"; text: string };

function CreateDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (text: string) => void }) {
  const create = useCreateLibrary();
  const loginOff = useLoginOff();
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const external = folder.trim() !== "";
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found: Problem | null =
      slug.trim() === "" ? { field: "slug", text: t("libraries.slugEmpty") } : external && own === "" ? { field: "own", text: t("jobs.yourPasswordEmpty") } : null;
    setProblem(found);
    if (found !== null) return;
    const body = {
      slug: slug.trim(),
      ...(name.trim() === "" ? {} : { name: name.trim() }),
      ...(external ? { external_root: folder.trim(), password: own } : {}),
    };
    create.mutate(body, {
      onSuccess: (made) => {
        setOwn("");
        const shown = made?.name ?? body.slug;
        onCreated(external ? t("libraries.createdExternal", { name: shown }) : t("libraries.created", { name: shown }));
        onClose();
      },
      onError: (error) => {
        if (!wrongPassword(error)) return;
        setOwn("");
        ownField.current?.focus();
      },
    });
  };
  const errorOf = (field: Problem["field"]) => (problem?.field === field ? problem.text : null);
  return (
    <Dialog title={t("libraries.dialogTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <Field label={t("libraries.slug")} hint={t("libraries.slugHint")} error={errorOf("slug")}>
          {(props) => (
            <input
              {...props}
              translate="no"
              className={inputClass}
              value={slug}
              onChange={(event) => setSlug(event.target.value)}
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Field>
        <Field label={t("libraries.name")} hint={t("libraries.nameHint")}>
          {(props) => <input {...props} translate="no" className={inputClass} value={name} onChange={(event) => setName(event.target.value)} autoComplete="off" />}
        </Field>
        {loginOff ? (
          <NeedsLogin />
        ) : (
          <>
            <Field label={t("libraries.folder")} hint={t("libraries.folderHint")}>
              {(props) => (
                <FolderInput {...props} value={folder} onChange={setFolder} prompt={t("libraries.folderPrompt")} />
              )}
            </Field>
            {external ? <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={errorOf("own")} hint={t("libraries.passwordHint")} /> : null}
          </>
        )}
        <ErrorText error={create.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={create.isPending}>
            {t("libraries.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** Scanning one external library: how, the job while it runs, and how the last scan of it ended. */
function Scan({ library, jobs, scan }: { library: LibraryCounts; jobs: Jobs | undefined; scan: ReturnType<typeof useScan> }) {
  const [full, setFull] = useState(false);
  const [acceptEmpty, setAcceptEmpty] = useState(false);
  const running = jobs?.running?.kind === "scan" && jobs.running.library === library.slug ? jobs.running : undefined;
  const last = jobs?.last.scan?.library === library.slug ? jobs.last.scan : undefined;
  const mine = scan.variables?.slug === library.slug;
  return (
    <div className="flex min-w-0 flex-col gap-3 border-t border-line pt-3">
      <p className="text-muted">{t("libraries.scanLead")}</p>
      {running !== undefined ? (
        <JobRunning running={running} label={t("libraries.scanning")} />
      ) : (
        <>
          <label className="flex min-h-11 items-center gap-3">
            <input type="checkbox" checked={full} onChange={(event) => setFull(event.target.checked)} className="size-5 flex-none" />
            <span>{t("libraries.full")}</span>
          </label>
          <div className="flex flex-col gap-1">
            <label className="flex min-h-11 items-center gap-3">
              <input type="checkbox" checked={acceptEmpty} onChange={(event) => setAcceptEmpty(event.target.checked)} className="size-5 flex-none" />
              <span>{t("libraries.acceptEmpty")}</span>
            </label>
            <p className="text-sm text-muted">{t("libraries.acceptEmptyHint")}</p>
          </div>
          {mine ? <ErrorText error={scan.error} /> : null}
          <div>
            <Button
              variant="go"
              disabled={scan.isPending}
              aria-label={t("libraries.scanName", { name: library.name })}
              onClick={() => scan.mutate({ slug: library.slug, full, accept_empty: acceptEmpty })}
            >
              {t("libraries.scan")}
            </Button>
          </div>
        </>
      )}
      {last !== undefined ? (
        <JobEnded<ScanFinding> title={t("libraries.lastScan")} ended={last} findings={last.findings} finding={(found) => <PathAndReason path={found.path} reason={found.reason} />} />
      ) : null}
    </div>
  );
}

export function Libraries() {
  const administrator = useAdministrator();
  const server = useServerState({ enabled: administrator });
  const jobs = useJobs({ enabled: administrator }).data;
  // Only the backup's answer says which libraries are external.
  const external = new Set(useBackup({ enabled: administrator }).data?.external_libraries ?? []);
  const scan = useScan();
  const [creating, setCreating] = useState(false);
  const [notice, setNotice] = useState("");
  const known = useLibraries({ enabled: administrator }).data ?? [];
  const [sharing, setSharing] = useState<string | null>(null);
  const shared = known.find((one) => one.slug === sharing);
  return (
    <ConsolePage title={t("libraries.title")} lead={t("libraries.lead")} query={server}>
      {(state) => (
        <>
          <div className="flex flex-col gap-2">
            <div>
              <Button variant="go" onClick={() => setCreating(true)}>
                {t("libraries.create")}
              </Button>
            </div>
            <output className="text-muted">{notice}</output>
          </div>
          <Busy jobs={jobs} shown={["scan"]} />
          <ul className="flex flex-col gap-3">
            {state.libraries.map((library) => (
              <li key={library.slug} className="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface p-4">
                <LibraryName library={library} />
                <p className="text-muted">
                  {t("common.photos", { count: library.assets })} · <span data-format>{formatBytes(library.bytes)}</span>
                  {library.trashed > 0 ? <> · {t("libraries.inTrash", { count: library.trashed })}</> : null}
                </p>
                {external.has(library.slug) ? (
                  <>
                    <p>{t("libraries.external")}</p>
                    <Scan library={library} jobs={jobs} scan={scan} />
                  </>
                ) : null}
                {known.some((one) => one.slug === library.slug) ? (
                  <div>
                    <Button aria-label={t("access.title", { library: library.name })} onClick={() => setSharing(library.slug)}>
                      {t("access.shareButton")}
                    </Button>
                  </div>
                ) : null}
                <FacesSetting slug={library.slug} name={library.name} />
              </li>
            ))}
          </ul>
          {shared !== undefined ? <LibraryShareDialog library={shared} onClose={() => setSharing(null)} /> : null}
          {creating ? <CreateDialog onClose={() => setCreating(false)} onCreated={setNotice} /> : null}
        </>
      )}
    </ConsolePage>
  );
}
