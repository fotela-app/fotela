// /admin/system: the program, the storage of the originals, the computer and the helper programs, read from
// GET /api/admin/server every 10 seconds while the page is open.
import type { ReactNode } from "react";
import { useServerState } from "../../api/queries";
import type { Resources, ServerState } from "../../api/shapes";
import { formatBytes, formatInstant, formatMemory, formatPercent, t } from "../../i18n";
import { NoticesLink, useAdministrator } from "../../shell/SettingsFrame";
import {
  AlertIcon,
  CheckIcon,
  FolderIcon,
  Group,
  LockIcon,
  MemoryIcon,
  PackageIcon,
  Pill,
  PlayIcon,
  ProcessorIcon,
  progressBar,
  Row,
  Rows,
  StatusCard,
  UploadIcon,
} from "../../ui";
import { ConsolePage, Said } from "./parts";

/** How often the page reads the server again: the resources change. */
const EVERY = 10_000;

/** How long the server has run, in its two largest units: "3 days, 4 hours", "5 hours, 12 minutes", "40 minutes". */
export function uptimeText(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  const pair = (first: string, count: number, second: string) => (count > 0 ? t("server.twoUnits", { first, second }) : first);
  if (days > 0) return pair(t("server.days", { count: days }), hours % 24, t("server.hours", { count: hours % 24 }));
  if (hours > 0) return pair(t("server.hours", { count: hours }), minutes % 60, t("server.minutes", { count: minutes % 60 }));
  return minutes > 0 ? t("server.minutes", { count: minutes }) : t("server.underAMinute");
}

/**
 * One gauge: its name and a figure that can be read at a glance on one line, a bar, and a note under them.
 */
function Gauge({ icon, name, figure, bar, note }: { icon: ReactNode; name: string; figure: ReactNode; bar?: ReactNode; note: ReactNode }) {
  return (
    <li className="flex min-w-0 items-start gap-3 px-3.5 py-3">
      <span className="flex flex-none text-muted">{icon}</span>
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <div className="flex min-w-0 flex-wrap justify-between gap-x-3">
          <h3 className="text-base font-normal">{name}</h3>
          {figure}
        </div>
        {bar}
        {note === null ? null : <p className="text-xs text-muted">{note}</p>}
      </div>
    </li>
  );
}

function Processor({ resources }: { resources: Resources }) {
  const [one, five, fifteen] = resources.load_average ?? [];
  const load = one !== undefined && five !== undefined && fifteen !== undefined ? t("server.load", { one, five, fifteen }) : undefined;
  const cores = <span data-format>{t("server.cores", { count: resources.cpu_cores })}</span>;
  const own =
    resources.process_cpu_percent === null ? (
      t("server.fotelaCpuSoon")
    ) : (
      <span data-format>{t("server.fotelaCpu", { share: formatPercent(resources.process_cpu_percent) })}</span>
    );
  return (
    <Gauge
      icon={<ProcessorIcon />}
      name={t("server.processor")}
      figure={
        one === undefined ? (
          <b data-format>{t("server.cores", { count: resources.cpu_cores })}</b>
        ) : (
          <b data-format title={load === undefined ? undefined : `${load}\n${t("server.loadNote", { cores: resources.cpu_cores })}`}>
            {t("server.busyFigure", { share: formatPercent(Math.round(Math.min(100, (one / Math.max(1, resources.cpu_cores)) * 100))) })}
            {load === undefined ? null : <span className="sr-only"> {load}</span>}
          </b>
        )
      }
      bar={
        one === undefined ? null : (
          <progress aria-label={t("server.processorBar")} className={`${progressBar} w-full`} value={Math.min(one, resources.cpu_cores)} max={resources.cpu_cores} />
        )
      }
      note={
        one === undefined ? (
          own
        ) : (
          <>
            {cores}
            {" · "}
            {own}
          </>
        )
      }
    />
  );
}

function Memory({ resources }: { resources: Resources }) {
  const used = Math.max(0, resources.memory_total - resources.memory_available);
  return (
    <Gauge
      icon={<MemoryIcon />}
      name={t("server.memory")}
      figure={<b data-format>{t("server.memoryFigure", { used: formatMemory(used), total: formatMemory(resources.memory_total) })}</b>}
      bar={
        <progress
          aria-label={t("server.memoryBar")}
          aria-valuetext={t("server.memoryUsed", { used: formatMemory(used), total: formatMemory(resources.memory_total) })}
          className={`${progressBar} w-full`}
          value={Math.min(used, resources.memory_total)}
          max={resources.memory_total}
        />
      }
      note={resources.process_memory === null ? null : <span data-format>{t("server.fotelaMemory", { amount: formatMemory(resources.process_memory) })}</span>}
    />
  );
}

const FAR_TROUBLES = ["no_answer", "key", "no_bucket", "full", "clock", "strange", "takes_nothing", "deletes_nothing", "owner_unknown", "not_read", "often", "ended"] as const;

/**
 * What the storage has yet to take, and what is wrong with it, a row each. Late, or in trouble, it asks for
 * attention: the first row says which, in a word.
 */
function FarStorage({ originals }: { originals: NonNullable<ServerState["originals"]> }) {
  const { waiting, waiting_bytes, oldest, late, trouble, trouble_since: since, away, damaged } = originals;
  const known = FAR_TROUBLES.find((one) => one === trouble);
  const pill = away ? (
    <Pill tone="bad">{t("server.farAway")}</Pill>
  ) : trouble !== undefined || damaged > 0 ? (
    <Pill tone="attention">{t("server.farFails")}</Pill>
  ) : late ? (
    <Pill tone="attention">{t("server.farBehind")}</Pill>
  ) : null;
  const none = waiting === 0 || oldest === undefined;
  return (
    <Group title={t("server.farStorage")}>
      <Rows>
        {trouble === undefined ? null : (
          <Row
            icon={<AlertIcon />}
            tone={away ? "bad" : "attention"}
            label={<b>{t(known === undefined ? "server.far.other" : `server.far.${known}`)}</b>}
            hint={
              since === undefined && trouble === "ended" ? undefined : (
                <>
                  {since === undefined ? null : <span data-format>{t("server.farSince", { date: formatInstant(since) })} </span>}
                  {trouble === "ended" ? null : t("server.farGoesOn")}
                </>
              )
            }
          >
            {pill}
          </Row>
        )}
        {damaged > 0 ? (
          <Row icon={<AlertIcon />} tone="attention" label={<span data-format>{t("server.farDamaged", { count: damaged })}</span>}>
            {trouble === undefined ? pill : null}
          </Row>
        ) : null}
        <Row
          icon={none ? <CheckIcon /> : <UploadIcon />}
          {...(late ? { tone: "attention" as const } : {})}
          label={
            none ? (
              t(trouble === undefined ? "server.farAll" : "server.farNoneWaits")
            ) : (
              <span data-format>{t("server.farWaiting", { count: waiting, size: formatBytes(waiting_bytes), date: formatInstant(oldest) })}</span>
            )
          }
        >
          {trouble === undefined && damaged === 0 ? pill : null}
        </Row>
        {trouble !== undefined && away ? <Row icon={<PlayIcon />} label={t("server.farUnopened")} /> : null}
      </Rows>
    </Group>
  );
}

const lockText = (lock: string): ReactNode =>
  lock === "flock" ? t("server.lockFlock") : lock === "lease" ? t("server.lockLease") : lock === "none" ? t("server.lockNone") : <Said>{lock}</Said>;

const HELPERS = [
  ["heif", "server.heif", "server.heifMissing"],
  ["raw", "server.raw", "server.rawMissing"],
  ["video", "server.video", "server.videoMissing"],
  ["backup", "server.backup", "server.backupMissing"],
] as const;

function Helpers({ helpers }: { helpers: ServerState["helpers"] }) {
  return (
    <Group title={t("server.helpers")}>
      <Rows>
        {HELPERS.map(([key, name, missing]) => {
          const found = helpers[key];
          return (
            <Row
              key={key}
              icon={found === null ? <AlertIcon /> : <PackageIcon />}
              {...(found === null ? { tone: "attention" as const } : {})}
              label={t(name)}
              hint={found === null ? t(missing) : undefined}
            >
              {found === null ? <Pill tone="attention">{t("server.notFound")}</Pill> : <Said className="min-w-0 break-words text-muted">{found}</Said>}
            </Row>
          );
        })}
      </Rows>
    </Group>
  );
}

/** Which program this is, for how long it has run, and what recovery did when it started. */
function Standing({ state }: { state: ServerState }) {
  return (
    <StatusCard
      tone="neutral"
      title={
        <span translate="no" data-format>
          {t("server.versionShort", { version: state.version })}
        </span>
      }
      detail={
        <>
          <span data-format>{t("server.upSentence", { time: uptimeText(state.uptime_seconds) })}</span>
          {state.recovery.length === 0 ? (
            <>
              {" "}
              <span>{t("server.recoveryNone")}</span>
            </>
          ) : null}
        </>
      }
    >
      {state.recovery.length === 0 ? null : (
        <div className="flex min-w-0 flex-col gap-1 border-t border-line pt-3">
          <h3 className="text-sm font-semibold">{t("server.recovery")}</h3>
          <ul className="list-disc pl-5 text-sm">
            {state.recovery.map((note, index) => (
              <li key={index} className="break-words">
                <Said>{note}</Said>
              </li>
            ))}
          </ul>
        </div>
      )}
    </StatusCard>
  );
}

export function System() {
  const server = useServerState({ enabled: useAdministrator(), every: EVERY });
  return (
    <ConsolePage title={t("server.systemTitle")} query={server}>
      {(state) => (
        <>
          <Standing state={state} />
          {state.originals === undefined ? null : <FarStorage originals={state.originals} />}
          {state.fixed.includes("computer") ? (
            <p className="text-muted">{t("server.computerHidden")}</p>
          ) : (
            <Group title={t("server.resources")} foot={t("server.resourcesLead")}>
              <Rows list>
                <Processor resources={state.resources} />
                <Memory resources={state.resources} />
              </Rows>
            </Group>
          )}
          {state.data_dir === null ? null : (
            <Group title={t("server.filesTitle")}>
              <Rows>
                <Row icon={<FolderIcon />} label={t("server.dataDir")}>
                  <Said className="break-all text-muted">{state.data_dir}</Said>
                </Row>
                <Row icon={<LockIcon />} label={t("server.lock")} hint={lockText(state.lock)} />
              </Rows>
            </Group>
          )}
          <Helpers helpers={state.helpers} />
          <NoticesLink />
        </>
      )}
    </ConsolePage>
  );
}
