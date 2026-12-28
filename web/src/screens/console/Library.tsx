// /admin/libraries/{library}: one library, with its folder and scans, who can see it, faces and counts.
import { useParams } from "@tanstack/react-router";
import { useState } from "react";
import { useBackup, useFlagged, useJobs, useLibraries, useLibraryAccess, useScan, useServerState } from "../../api/queries";
import type { Jobs, Library, LibraryCounts, ScanFinding } from "../../api/shapes";
import { formatBytes, formatNumber, t } from "../../i18n";
import { LibraryShareDialog } from "../../sharing/LibraryShareDialog";
import { ErrorText } from "../../shell/ErrorText";
import { BackLink, RowLink } from "../../shell/RowLink";
import { useAdministrator } from "../../shell/SettingsFrame";
import { NotFound } from "../../shell/states";
import { Button, ClockIcon, Dialog, FolderIcon, Group, PeopleIcon, RefreshIcon, Row, Rows, SharedIcon, StatusCard, Switch } from "../../ui";
import { Avatar } from "../family/Avatar";
import { FacesSetting } from "./Faces";
import { Busy, ConsolePage, JobEnded, JobRunning, PathAndReason, useEncrypted } from "./parts";

/** Scanning one external library: the job while it runs, how the last scan of it ended, and the choices of another. */
function Folder({ library, jobs }: { library: LibraryCounts; jobs: Jobs | undefined }) {
  const scan = useScan();
  const [choosing, setChoosing] = useState(false);
  // Kept while the dialog is shut, so that a refused scan can be asked again as it was.
  const [full, setFull] = useState(false);
  const [acceptEmpty, setAcceptEmpty] = useState(false);
  const running = jobs?.running?.kind === "scan" && jobs.running.library === library.slug ? jobs.running : undefined;
  const last = jobs?.last.scan?.library === library.slug ? jobs.last.scan : undefined;
  return (
    <Group title={t("libraries.folderTitle")} foot={t("libraries.scanLead")}>
      <Rows>
        <Row icon={<FolderIcon />} label={t("libraries.external")}>
          {running === undefined ? (
            <>
              <Button disabled={scan.isPending} onClick={() => scan.mutate({ slug: library.slug, full: false, accept_empty: false })}>
                {t("libraries.scan")}
              </Button>
              <Button disabled={scan.isPending} onClick={() => setChoosing(true)}>
                {t("libraries.scanOptions")}
              </Button>
            </>
          ) : null}
        </Row>
        {running !== undefined ? (
          <Row icon={<RefreshIcon />}>
            <div className="min-w-0 flex-1">
              <JobRunning running={running} label={t("libraries.scanning")} />
            </div>
          </Row>
        ) : scan.error ? (
          <Row>
            <ErrorText error={scan.error} />
          </Row>
        ) : null}
        {last !== undefined ? (
          <Row>
            <div className="min-w-0 flex-1">
              <JobEnded<ScanFinding> title={t("libraries.lastScan")} ended={last} findings={last.findings} finding={(found) => <PathAndReason path={found.path} reason={found.reason} />} />
            </div>
          </Row>
        ) : null}
      </Rows>
      {choosing ? (
        <Dialog title={t("libraries.scanName", { name: library.name })} onClose={() => setChoosing(false)}>
          <div className="mt-4 flex flex-col gap-4">
            <Rows>
              <Row label={t("libraries.full")} hint={t("libraries.fullHint")}>
                <Switch label={t("libraries.full")} checked={full} onChange={setFull} />
              </Row>
              <Row label={t("libraries.acceptEmpty")} hint={t("libraries.acceptEmptyHint")}>
                <Switch label={t("libraries.acceptEmpty")} checked={acceptEmpty} onChange={setAcceptEmpty} />
              </Row>
            </Rows>
            <div className="flex flex-wrap justify-end gap-3">
              <Button onClick={() => setChoosing(false)}>{t("common.cancel")}</Button>
              <Button
                variant="go"
                onClick={() => {
                  scan.mutate({ slug: library.slug, full, accept_empty: acceptEmpty });
                  setChoosing(false);
                }}
              >
                {t("libraries.scanStart")}
              </Button>
            </div>
          </div>
        </Dialog>
      ) : null}
    </Group>
  );
}

const levelName = (level: string): string => (level === "owner" ? t("person.owner") : level === "writer" ? t("person.canAdd") : t("person.canView"));

/** Who has a library by a grant of their own; the dialog beside the title changes it. Names and levels only. */
function Access({ library }: { library: Library }) {
  const access = useLibraryAccess(library.slug);
  const [sharing, setSharing] = useState(false);
  const list = access.data;
  return (
    <>
      <Group
        title={t("libraries.who")}
        action={
          <Button aria-label={t("access.title", { library: library.name })} onClick={() => setSharing(true)}>
            <SharedIcon size={16} />
            {t("libraries.share")}
          </Button>
        }
      >
        <Rows>
          {list === undefined ? (
            <Row>
              {access.isError ? (
                <>
                  <ErrorText error={access.error} />
                  <Button onClick={() => void access.refetch()}>{t("common.tryAgain")}</Button>
                </>
              ) : (
                <output className="text-muted">{t("common.loading")}</output>
              )}
            </Row>
          ) : list.accounts.length + list.groups.length === 0 ? (
            <Row label={t("libraries.nobody")} />
          ) : (
            <>
              {list.accounts.map((one) => (
                <Row key={one.account_id} icon={<Avatar name={one.name} size={28} />} label={<span translate="no">{one.name}</span>}>
                  <span className="text-muted">{levelName(one.level)}</span>
                </Row>
              ))}
              {list.groups.map((one) => (
                <Row
                  key={one.group_id}
                  icon={
                    <span className="flex size-7 items-center justify-center rounded-full bg-tint text-tint-ink">
                      <PeopleIcon size={16} />
                    </span>
                  }
                  label={<span translate="no">{one.name}</span>}
                >
                  <span className="text-muted">{levelName(one.level)}</span>
                </Row>
              ))}
            </>
          )}
        </Rows>
      </Group>
      {sharing ? <LibraryShareDialog library={library} onClose={() => setSharing(false)} /> : null}
    </>
  );
}

/** What a person may want to put right in the library. Only whoever may change it is asked about. */
function WorthALook({ slug }: { slug: string }) {
  const flagged = useFlagged(slug).data;
  const total = (flagged?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (flagged?.other ?? 0);
  if (total === 0) return null;
  return (
    <Group title={t("libraries.worthALook")}>
      <Rows>
        <RowLink
          link={{ to: "/settings/$section", params: { section: "time-zones" }, search: { library: slug } }}
          icon={<ClockIcon />}
          tone="attention"
          label={t("zones.without", { count: total })}
          hint={t("libraries.noZoneHint")}
        />
      </Rows>
    </Group>
  );
}

/** The counts of a library that are not its photos, and the name its addresses have. */
function Details({ library }: { library: LibraryCounts }) {
  const counts: [string, number][] = [
    [t("server.albums"), library.albums],
    [t("server.originals"), library.blobs],
    [t("server.journal"), library.journal_seq],
  ];
  return (
    <Group title={t("libraries.details")}>
      <Rows>
        <Row label={t("libraries.shortName")}>
          <span translate="no" className="break-all text-muted">
            {library.slug}
          </span>
        </Row>
        {counts.map(([term, value]) => (
          <Row key={term} label={term}>
            <span data-format className="text-muted">
              {formatNumber(value)}
            </span>
          </Row>
        ))}
      </Rows>
    </Group>
  );
}

export function LibraryPage() {
  // Of the address, never the library the photos show: an administrator's page does not change that one.
  const { library: slug } = useParams({ strict: false });
  const administrator = useAdministrator();
  const server = useServerState({ enabled: administrator });
  const jobs = useJobs({ enabled: administrator }).data;
  // Only the backup's answer says which libraries are external.
  const external = useBackup({ enabled: administrator }).data?.external_libraries;
  const known = useLibraries({ enabled: administrator }).data?.find((one) => one.slug === slug);
  const encrypted = useEncrypted();
  const found = server.data?.libraries.find((one) => one.slug === slug);
  if (server.data !== undefined && found === undefined) return <NotFound />;
  return (
    <ConsolePage
      title={found?.name ?? t("libraries.title")}
      translate={found === undefined}
      query={server}
      back={<BackLink link={{ to: "/admin/$section", params: { section: "libraries" }, search: (search) => search }} label={t("libraries.title")} />}
    >
      {() => {
        if (found === undefined) return null;
        // Nothing is said of where its photos are until the backup's answer is there.
        const outside = external?.includes(found.slug);
        return (
          <div key={found.slug} className="contents">
            <StatusCard
              tone="neutral"
              title={t("libraries.items", { count: found.assets })}
              detail={
                <>
                  <span data-format>{formatBytes(found.bytes)}</span>
                  {outside === true ? <> · {encrypted ? t("libraries.externalNotEncrypted") : t("libraries.externalKind")}</> : null}
                  {outside === false && encrypted ? <> · {t("libraries.encrypted")}</> : null}
                </>
              }
            />
            {outside === true ? (
              <>
                {/* A scan of this library shows below; any other job, a scan of another too, is said here. */}
                <Busy jobs={jobs} shown={jobs?.running?.library === found.slug ? ["scan"] : []} />
                <Folder library={found} jobs={jobs} />
              </>
            ) : null}
            {known !== undefined ? <Access library={known} /> : null}
            <FacesSetting slug={found.slug} name={found.name} />
            {known !== undefined && known.level !== "reader" ? <WorthALook slug={known.slug} /> : null}
            <Details library={found} />
          </div>
        );
      }}
    </ConsolePage>
  );
}
