// Settings → Libraries: every library with its counts, creating one, and scanning an external one.
import { Link } from "@tanstack/react-router";
import { type FormEvent, useRef, useState } from "react";
import { useBackup, useCreateLibrary, useLibraries, useJobs, useScan, useServerState } from "../../api/queries";
import type { Jobs, LibraryCounts, ScanFinding } from "../../api/shapes";
import { formatBytes, formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AddIcon, Button, Dialog, DriveIcon, Field, FolderIcon, inputClass, PhotosIcon, Pill, RefreshIcon, Row, Rows, SharedIcon, StatusCard, Switch } from "../../ui";
import { LibraryShareDialog } from "../../sharing/LibraryShareDialog";
import { FacesSetting } from "./Faces";
import { Busy, ConsolePage, FixedNote, JobEnded, JobRunning, LibraryName, NeedsLogin, OwnPassword, PathAndReason, useEncrypted, useFixed, useLack, useLoginOff, wrongPassword } from "./parts";

type Problem = { field: "slug" | "own"; text: string };

function CreateDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (text: string) => void }) {
  const create = useCreateLibrary();
  const lack = useLack();
  const loginOff = useLoginOff();
  const foldersFixed = useFixed("folders");
  const encrypted = useEncrypted();
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const external = folder.trim() !== "";
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const lacking = external ? lack(own) : null;
    const found: Problem | null =
      slug.trim() === "" ? { field: "slug", text: t("libraries.slugEmpty") } : lacking !== null ? { field: "own", text: lacking } : null;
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
        {foldersFixed ? null : loginOff ? (
          <NeedsLogin />
        ) : (
          <>
            <Field label={t("libraries.folder")} hint={encrypted ? `${t("libraries.folderHint")} ${t("libraries.externalNotEncrypted")}` : t("libraries.folderHint")}>
              {(props) => (
                <FolderInput {...props} value={folder} onChange={setFolder} prompt={t("libraries.folderPrompt")} />
              )}
            </Field>
            <p className="text-sm text-muted">
              {t("libraries.otherService")}{" "}
              <Link to="/settings/$section" params={{ section: "from-another-service" }} search={(search) => search} className="underline">
                {t("libraries.otherServiceLink")}
              </Link>
              {t("libraries.otherServiceEnd")}
            </p>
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
    <>
      {running !== undefined ? (
        <Row icon={<RefreshIcon />}>
          <div className="min-w-0 flex-1">
            <JobRunning running={running} label={t("libraries.scanning")} />
          </div>
        </Row>
      ) : (
        <>
          <Row icon={<RefreshIcon />} label={t("libraries.scan")} hint={t("libraries.scanLead")}>
            <Button
              disabled={scan.isPending}
              className="min-h-11 px-3 text-sm rail:min-h-9"
              aria-label={t("libraries.scanName", { name: library.name })}
              onClick={() => scan.mutate({ slug: library.slug, full, accept_empty: acceptEmpty })}
            >
              {t("libraries.scan")}
            </Button>
          </Row>
          <Row label={t("libraries.full")}>
            <Switch label={t("libraries.full")} checked={full} onChange={setFull} />
          </Row>
          <Row label={t("libraries.acceptEmpty")} hint={t("libraries.acceptEmptyHint")}>
            <Switch label={t("libraries.acceptEmpty")} checked={acceptEmpty} onChange={setAcceptEmpty} />
          </Row>
          {mine && scan.error ? (
            <Row>
              <ErrorText error={scan.error} />
            </Row>
          ) : null}
        </>
      )}
      {last !== undefined ? (
        <Row>
          <div className="min-w-0 flex-1">
            <JobEnded<ScanFinding> title={t("libraries.lastScan")} ended={last} findings={last.findings} finding={(found) => <PathAndReason path={found.path} reason={found.reason} />} />
          </div>
        </Row>
      ) : null}
    </>
  );
}

/** The counts of a library that are not its photos: albums, files and journal records. */
function Counts({ library }: { library: LibraryCounts }) {
  const counts: [string, number][] = [
    [t("server.albums"), library.albums],
    [t("server.originals"), library.blobs],
    [t("server.journal"), library.journal_seq],
  ];
  return (
    <dl className="flex flex-wrap gap-x-5 gap-y-1 text-sm">
      {counts.map(([term, value]) => (
        <div key={term} className="flex gap-1.5">
          <dt className="text-muted">{term}</dt>
          <dd data-format>{formatNumber(value)}</dd>
        </div>
      ))}
    </dl>
  );
}

export function Libraries() {
  const administrator = useAdministrator();
  const server = useServerState({ enabled: administrator });
  const jobs = useJobs({ enabled: administrator }).data;
  // Only the backup's answer says which libraries are external.
  const external = new Set(useBackup({ enabled: administrator }).data?.external_libraries ?? []);
  const scan = useScan();
  const encrypted = useEncrypted();
  const [creating, setCreating] = useState(false);
  const [notice, setNotice] = useState("");
  const known = useLibraries({ enabled: administrator }).data ?? [];
  const [sharing, setSharing] = useState<string | null>(null);
  const shared = known.find((one) => one.slug === sharing);
  return (
    <ConsolePage title={t("libraries.title")} query={server}>
      {(state) => {
        const fixed = state.fixed.includes("libraries");
        const photos = state.libraries.reduce((sum, library) => sum + library.assets, 0);
        const bytes = state.libraries.reduce((sum, library) => sum + library.bytes, 0);
        return (
          <>
            <StatusCard
              tone="ok"
              icon={<PhotosIcon size={24} />}
              title={t("libraries.count", { count: state.libraries.length })}
              detail={
                <>
                  <span data-format>{t("common.photos", { count: photos })}</span>
                  {" · "}
                  <span data-format>{formatBytes(bytes)}</span>
                </>
              }
              action={
                fixed ? undefined : (
                  <Button variant="go" onClick={() => setCreating(true)}>
                    <AddIcon />
                    {t("libraries.create")}
                  </Button>
                )
              }
            >
              {fixed ? <FixedNote /> : null}
              <output className="text-muted empty:sr-only">{notice}</output>
            </StatusCard>
            <Busy jobs={jobs} shown={["scan"]} />
            <ul className="flex flex-col gap-4">
              {state.libraries.map((library) => {
                const outside = external.has(library.slug);
                return (
                  <li key={library.slug} className="min-w-0">
                    <Rows>
                      <Row
                        head
                        icon={
                          <span className={`flex size-10 items-center justify-center rounded-lg ${outside ? "bg-field text-muted" : "bg-tint text-tint-ink"}`}>
                            {outside ? <DriveIcon size={22} /> : <PhotosIcon size={22} />}
                          </span>
                        }
                        label={
                          <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                            <LibraryName library={library} />
                            {outside ? <Pill>{t("libraries.externalShort")}</Pill> : null}
                          </span>
                        }
                        hint={
                          <>
                            {t("common.photos", { count: library.assets })} · <span data-format>{formatBytes(library.bytes)}</span>
                            {library.trashed > 0 ? <> · {t("libraries.inTrash", { count: library.trashed })}</> : null}
                          </>
                        }
                      >
                        {known.some((one) => one.slug === library.slug) ? (
                          <Button className="min-h-11 px-3 text-sm rail:min-h-9" aria-label={t("access.title", { library: library.name })} onClick={() => setSharing(library.slug)}>
                            <SharedIcon size={16} />
                            {t("access.shareButton")}
                          </Button>
                        ) : null}
                      </Row>
                      <Row>
                        <Counts library={library} />
                      </Row>
                      {outside ? (
                        <>
                          <Row icon={<FolderIcon />} label={<span className="text-sm text-muted">{encrypted ? t("libraries.externalNotEncrypted") : t("libraries.external")}</span>} />
                          <Scan library={library} jobs={jobs} scan={scan} />
                        </>
                      ) : null}
                      <FacesSetting slug={library.slug} name={library.name} />
                    </Rows>
                  </li>
                );
              })}
            </ul>
            <p className="-mt-3 max-w-[62ch] px-1 text-sm text-muted">{t("libraries.lead")}</p>
            {shared !== undefined ? <LibraryShareDialog library={shared} onClose={() => setSharing(null)} /> : null}
            {creating ? <CreateDialog onClose={() => setCreating(false)} onCreated={setNotice} /> : null}
          </>
        );
      }}
    </ConsolePage>
  );
}
