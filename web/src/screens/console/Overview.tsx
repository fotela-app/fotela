// /admin: how the server stands. What needs a look and where to put it right, what is running, the disk, and what the
// server is. "All is well" is a promise about somebody's photos: it is said only once all of it has been read.
import { useQueryClient } from "@tanstack/react-query";
import type { LinkProps } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { useJobs, useServerState } from "../../api/queries";
import type { Jobs, ServerState } from "../../api/shapes";
import { formatBytes, formatNumber, formatPercent, t } from "../../i18n";
import { ADMIN_PAGES } from "../../shell/AdminNav";
import { RowLink } from "../../shell/RowLink";
import { useAdministrator } from "../../shell/SettingsFrame";
import { type AdminSection, Ago, backupState, neverSetUp, type Reads, type Trouble, useStanding, worstOf } from "../../shell/standing";
import {
  AlertIcon,
  BusyIcon,
  Button,
  CheckIcon,
  Dot,
  DownloadIcon,
  FamilyIcon,
  Group,
  KeyIcon,
  PackageIcon,
  progressBar,
  Row,
  Rows,
  SearchIcon,
  StatusCard,
} from "../../ui";
import { Disk } from "./Disk";
import { ConsolePage } from "./parts";
import { uptimeText } from "./System";

/** How often the page reads the server again. */
const EVERY = 10_000;

/** Under this many photos, in a single library, the server is taken to be new. */
const FEW = 1000;

/** What `useStanding` reads, to read the failed ones again. */
const READINGS = [["backup"], ["admin", "server"], ["admin", "search"], ["watch"]];

type Standing = ReturnType<typeof useStanding>;

const page = (section: AdminSection): LinkProps => ({ to: "/admin/$section", params: { section }, search: (search) => search });

/** The icon of an administration page, the same as in its sidebar. */
function PageIcon({ section }: { section: AdminSection }) {
  const found = ADMIN_PAGES.flatMap((group) => [...group.pages]).find((one) => one.section === section);
  return found === undefined ? null : <found.Icon />;
}

/** A sentence with how long ago the last backup was made in it, which goes on being said again. */
function Since({ sentence, iso }: { sentence: "admin.backedUpRest" | "admin.backedUpNothing"; iso: string }) {
  const [before, after] = t(sentence, { ago: "\0" }).split("\0");
  return (
    <span data-format>
      {before}
      <Ago iso={iso} />
      {after}
    </span>
  );
}

/** The heading: the first of these that is so. */
function Heading({ standing, login }: { standing: Standing; login: string }) {
  const client = useQueryClient();
  const { troubles, reads, complete, failed } = standing;
  const state = reads.backup === undefined ? undefined : backupState(reads.backup);
  const again = () => {
    for (const queryKey of READINGS) {
      if (client.getQueryState(queryKey)?.status === "error") void client.refetchQueries({ queryKey, exact: true });
    }
  };
  if (troubles.length > 0) {
    return (
      <StatusCard
        tone={worstOf(troubles)!}
        icon={<AlertIcon size={24} />}
        title={t("admin.things", { count: troubles.length })}
        // The rest is said to be running only when all of it was read.
        detail={
          failed ? t("admin.notRead") : !complete ? t("admin.reading") : state?.kind === "done" ? <Since sentence="admin.backedUpRest" iso={state.time} /> : t("admin.restRunning")
        }
        action={failed ? <Button onClick={again}>{t("common.tryAgain")}</Button> : undefined}
      />
    );
  }
  if (failed) {
    return (
      <StatusCard
        tone="attention"
        icon={<AlertIcon size={24} />}
        title={t("admin.notRead")}
        action={<Button onClick={again}>{t("common.tryAgain")}</Button>}
      />
    );
  }
  if (!complete) return <StatusCard tone="busy" icon={<BusyIcon size={24} />} title={t("admin.reading")} />;
  if (login === "off") {
    return <StatusCard tone="attention" icon={<AlertIcon size={24} />} title={t("server.runningLoginOff")} detail={t("admin.anyone")} />;
  }
  if (reads.backup?.running !== undefined) {
    return <StatusCard tone="busy" icon={<BusyIcon size={24} />} title={t("admin.backingUp")} detail={t("admin.nothing")} />;
  }
  return (
    <StatusCard
      tone="ok"
      icon={<CheckIcon size={24} />}
      title={t("admin.well")}
      detail={state?.kind === "done" ? <Since sentence="admin.backedUpNothing" iso={state.time} /> : undefined}
    />
  );
}

function Troubles({ troubles }: { troubles: Trouble[] }) {
  if (troubles.length === 0) return null;
  return (
    <div className="-mt-3">
      <Rows>
        {troubles.map(({ section, tone, title, detail }) => (
          <RowLink
            key={`${section} ${title}`}
            link={page(section)}
            icon={<PageIcon section={section} />}
            tone={tone}
            label={<span className="font-semibold">{title}</span>}
            hint={detail}
          />
        ))}
      </Rows>
    </div>
  );
}

/** Only what was never set up, and on a new server what fills it. */
function CouldAlso({ state, reads }: { state: ServerState; reads: Reads }) {
  const { search } = reads;
  const unset = search !== undefined && neverSetUp(search) && search.download === undefined && !state.fixed.includes("search") ? search : undefined;
  const [first, ...others] = state.libraries;
  const fresh = first !== undefined && others.length === 0 && first.assets < FEW && state.login !== "off";
  if (unset === undefined && !fresh) return null;
  const size = unset?.packs.find((pack) => pack.id === unset.model)?.size ?? 0;
  return (
    <Group title={t("admin.couldAlso")}>
      <Rows>
        {unset === undefined ? null : (
          <RowLink link={page("search")} icon={<SearchIcon />} label={t("admin.setUpSearch")} hint={<span data-format>{t("admin.setUpSearchHint", { size: formatBytes(size) })}</span>} />
        )}
        {fresh ? <RowLink link={page("imports")} icon={<DownloadIcon />} label={t("admin.bring")} hint={t("admin.bringHint")} /> : null}
        {fresh ? <RowLink link={{ to: "/family" }} icon={<FamilyIcon />} label={t("admin.invite")} hint={t("admin.inviteHint")} /> : null}
      </Rows>
    </Group>
  );
}

type Under = { key: string; title: ReactNode; link: LinkProps; label: string; done: number; total: number; figures: string };

/** A job of the desk as a row: what it does, where it is followed, and whether its figures are bytes. */
function job(running: NonNullable<Jobs["running"]>, libraries: ServerState["libraries"]): Under {
  const { kind, step, library } = running;
  const { done, total } = running.progress;
  const size = kind === "download" || (kind === "copy" && step !== "check") ? formatBytes : formatNumber;
  // The job names its library by its short name.
  const scanned = libraries.find((one) => one.slug === library)?.name ?? library ?? "";
  const [title, link]: [string, LinkProps] =
    kind === "scan"
      ? [
          t("admin.scanning", { library: scanned }),
          library === undefined ? page("libraries") : { to: "/admin/libraries/$library", params: { library }, search: (search) => search },
        ]
      : kind === "verify"
        ? [t("admin.verifying"), page("maintenance")]
        : kind === "trash"
          ? [t("admin.emptying"), page("maintenance")]
          : kind === "download"
            ? [t("admin.downloading"), page("search")]
            : kind === "backup"
              ? [t("admin.backingUp"), page("backup")]
              : kind === "look"
                ? [t("restore.looking"), page("backup")]
                : kind === "put_back"
                  ? [t("restore.puttingBack"), page("backup")]
                  : kind === "copy"
                    ? [
                        step === "try" ? t("restore.trying") : step === "send" ? t("restore.sending") : step === "check" ? t("restore.checking") : t("restore.copying"),
                        page("backup"),
                      ]
                    : [t("admin.working"), page("system")];
  const figures = total > 0 ? t("jobs.progressOf", { done: size(Math.min(done, total)), total: size(total) }) : "";
  return { key: kind, title, link, label: title, done, total, figures };
}

/** A backup that runs is read from the backup itself, which counts its bytes. */
function backupRow({ backup }: Reads): Under[] {
  const running = backup?.running;
  if (running === undefined) return [];
  const { bytes_done: done, bytes_total: total } = running;
  const figures =
    total > 0
      ? t("admin.shareOf", { percent: formatPercent(Math.floor((100 * Math.min(done, total)) / total)), done: formatBytes(Math.min(done, total)), total: formatBytes(total) })
      : "";
  const [before, after] = t("admin.backupTo", { dir: "\0" }).split("\0");
  // The folder alone may break anywhere.
  const title =
    backup?.dir === undefined ? (
      t("admin.backingUp")
    ) : (
      <>
        {before}
        <span translate="no" className="break-all">
          {backup.dir}
        </span>
        {after}
      </>
    );
  return [{ key: "running-backup", title, link: page("backup"), label: t("backup.progressName"), done, total, figures }];
}

function Happening({ jobs, reads, libraries }: { jobs: Jobs | undefined; reads: Reads; libraries: ServerState["libraries"] }) {
  const backup = backupRow(reads);
  const others = [jobs?.running, jobs?.beside].flatMap((one) => (one === undefined || (one.kind === "backup" && backup.length > 0) ? [] : [job(one, libraries)]));
  const rows = [...backup, ...others];
  if (rows.length === 0) return null;
  return (
    <Group title={t("admin.happening")}>
      <Rows>
        {rows.map(({ key, title, link, label, done, total, figures }) => (
          <RowLink
            key={key}
            link={link}
            icon={<BusyIcon />}
            label={title}
            hint={
              <span className="flex flex-col gap-1 pt-1">
                <progress aria-label={label} className={`${progressBar} w-full`} {...(total > 0 ? { value: Math.min(done, total), max: total } : {})} />
                {figures === "" ? null : <span data-format>{figures}</span>}
              </span>
            }
          />
        ))}
      </Rows>
    </Group>
  );
}

/** On a phone, which has no sidebar beside the page: the other pages of administration. */
function Pages({ troubles }: { troubles: Trouble[] }) {
  return (
    <div className="flex min-w-0 flex-col gap-5.5 rail:hidden">
      {ADMIN_PAGES.map(({ heading, pages }) =>
        heading === undefined ? null : (
          <Group key={heading} title={t(heading)}>
            <Rows>
              {pages.map(({ section, name, Icon }) => {
                const mine = troubles.filter((one) => one.section === section);
                const tone = worstOf(mine);
                const said = mine.find((one) => one.tone === tone)?.title;
                return (
                  <RowLink key={name} link={page(section)} icon={<Icon />} label={t(name)} {...(said === undefined ? {} : { description: said })}>
                    {tone === undefined ? null : <Dot tone={tone} />}
                  </RowLink>
                );
              })}
            </Rows>
          </Group>
        ),
      )}
    </div>
  );
}

function ThisServer({ state }: { state: ServerState }) {
  return (
    <Group title={t("admin.thisServer")}>
      <Rows>
        {state.login === "off" ? <Row icon={<KeyIcon />} tone="attention" label={t("shell.loginOff")} hint={t("admin.loginOffHint")} /> : null}
        <RowLink link={{ to: "/family" }} icon={<FamilyIcon />} label={t("shell.familyAndFriends")} hint={t("admin.familyHint")} />
        <RowLink
          link={page("system")}
          icon={<PackageIcon />}
          label={
            <span translate="no" data-format>
              {t("server.versionShort", { version: state.version })}
            </span>
          }
        >
          <span data-format>{t("server.upFor", { time: uptimeText(state.uptime_seconds) })}</span>
        </RowLink>
      </Rows>
    </Group>
  );
}

export function Overview() {
  const administrator = useAdministrator();
  const server = useServerState({ enabled: administrator, every: EVERY });
  const standing = useStanding({ every: EVERY });
  const jobs = useJobs({ enabled: administrator }).data;
  const { troubles, reads } = standing;
  return (
    <ConsolePage title={t("admin.overview")} query={server}>
      {(state) => (
        <>
          <Heading standing={standing} login={state.login} />
          <Troubles troubles={troubles} />
          <CouldAlso state={state} reads={reads} />
          <Happening jobs={jobs} reads={reads} libraries={state.libraries} />
          <Pages troubles={troubles} />
          <Disk state={state} />
          <ThisServer state={state} />
        </>
      )}
    </ConsolePage>
  );
}
