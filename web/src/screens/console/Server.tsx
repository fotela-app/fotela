// Settings → Server: what `serve` holds about itself and the computer it runs on, read from GET /api/admin/server
// every 10 seconds while the section is open. How it stands first, then the computer, what fotela keeps, where it
// listens and its helpers. Each library's own counts are in Settings → Libraries.
import type { ReactNode } from "react";
import { useServerState } from "../../api/queries";
import type { Resources, ServerState } from "../../api/shapes";
import { formatBytes, formatInstant, formatMemory, formatPercent, t } from "../../i18n";
import { useAdministrator } from "../../shell/SettingsFrame";
import {
  AlertIcon,
  CheckIcon,
  DriveIcon,
  FolderIcon,
  Group,
  LockIcon,
  MemoryIcon,
  PackageIcon,
  Pill,
  ProcessorIcon,
  Row,
  Rows,
  StatusCard,
  TrashIcon,
} from "../../ui";
import { Listening } from "./Listening";
import { ConsolePage, Said } from "./parts";

/** How often the section reads the server again: the resources change. */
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

/** A bar of how much of something is used; with `warn` it turns red from 90 % (theme.css). */
function Bar({ label, used, total, text, warn = false }: { label: string; used: number; total: number; text: string; warn?: boolean }) {
  const past = warn ? { low: total * 0.9, high: total * 0.9, optimum: 0 } : {};
  return <meter aria-label={label} aria-valuetext={text} title={text} min={0} max={total} value={Math.min(used, total)} {...past} className="h-1.5 w-full" />;
}

/** One of the three gauges: its name, a figure that can be read at a glance, a bar, and a line more. */
function Gauge({ icon, name, children }: { icon: ReactNode; name: string; children: ReactNode }) {
  return (
    <li className="flex min-w-0 flex-col gap-2 p-4">
      <h3 className="flex items-center gap-2 text-sm font-normal text-muted">
        {icon}
        {name}
      </h3>
      {children}
    </li>
  );
}

const big = "text-2xl font-semibold leading-tight";
const small = "text-sm text-muted";

function Processor({ resources }: { resources: Resources }) {
  const [one, five, fifteen] = resources.load_average ?? [];
  const load = one !== undefined && five !== undefined && fifteen !== undefined ? t("server.load", { one, five, fifteen }) : undefined;
  return (
    <Gauge icon={<ProcessorIcon size={16} />} name={t("server.processor")}>
      {one === undefined ? (
        <p className={big} data-format>
          {t("server.cores", { count: resources.cpu_cores })}
        </p>
      ) : (
        <>
          <p className={big} data-format>
            {formatPercent(Math.round(Math.min(100, (one / Math.max(1, resources.cpu_cores)) * 100)))} <span className="text-base font-normal text-muted">{t("server.busy")}</span>
          </p>
          <Bar label={t("server.processorBar")} used={Math.min(one, resources.cpu_cores)} total={resources.cpu_cores} text={load ?? ""} />
        </>
      )}
      <p className={small}>
        {one === undefined ? null : (
          <>
            <span data-format>{t("server.cores", { count: resources.cpu_cores })}</span>
            {" · "}
          </>
        )}
        {resources.process_cpu_percent === null ? (
          t("server.fotelaCpuSoon")
        ) : (
          <span data-format>{t("server.fotelaCpu", { share: formatPercent(resources.process_cpu_percent) })}</span>
        )}
      </p>
      {load === undefined ? null : (
        <p className="text-xs text-muted" data-format title={t("server.loadNote", { cores: resources.cpu_cores })}>
          {load}
        </p>
      )}
    </Gauge>
  );
}

function Memory({ resources }: { resources: Resources }) {
  const used = Math.max(0, resources.memory_total - resources.memory_available);
  const text = t("server.memoryUsed", { used: formatMemory(used), total: formatMemory(resources.memory_total) });
  return (
    <Gauge icon={<MemoryIcon size={16} />} name={t("server.memory")}>
      <p className={big} data-format>
        {formatMemory(used)} <span className="text-base font-normal text-muted">{t("server.ofTotal", { total: formatMemory(resources.memory_total) })}</span>
      </p>
      <Bar label={t("server.memoryBar")} used={used} total={resources.memory_total} text={text} />
      {resources.process_memory === null ? null : (
        <p className={small} data-format>
          {t("server.fotelaMemory", { amount: formatMemory(resources.process_memory) })}
        </p>
      )}
    </Gauge>
  );
}

function Disk({ resources }: { resources: Resources }) {
  const used = Math.max(0, resources.disk_total - resources.disk_available);
  const text = t("server.diskUsed", { used: formatBytes(used), total: formatBytes(resources.disk_total) });
  return (
    <Gauge icon={<DriveIcon size={16} />} name={t("server.disk")}>
      {resources.disk_total === 0 ? (
        <p>{t("server.diskUnknown")}</p>
      ) : (
        <>
          <p className={big} data-format>
            {formatBytes(resources.disk_available)} <span className="text-base font-normal text-muted">{t("server.free")}</span>
          </p>
          <Bar label={t("server.diskBar")} used={used} total={resources.disk_total} text={text} warn />
          <p className={small} data-format>
            {text}
          </p>
        </>
      )}
    </Gauge>
  );
}

function Machine({ resources }: { resources: Resources }) {
  return (
    <Group title={t("server.resources")} foot={t("server.resourcesLead")}>
      <ul className="grid min-w-0 divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface wide:grid-cols-3 wide:divide-x wide:divide-y-0">
        <Processor resources={resources} />
        <Memory resources={resources} />
        <Disk resources={resources} />
      </ul>
    </Group>
  );
}

/** The three parts of what fotela keeps, each its own shade, in one bar. */
const PARTS = ["bg-accent", "bg-good", "bg-edge"] as const;

/** With the computer hidden, this stands where its gauges are, and its total is the figure to read. */
function Kept({ state }: { state: ServerState }) {
  const { resources } = state;
  const sizes: [string, number | null][] = [
    [t("server.originalsSize"), resources.originals_bytes],
    [t("server.thumbnailsSize"), resources.thumbnails_bytes],
    [t("server.indexSize"), resources.index_bytes],
  ];
  const known = sizes.every(([, bytes]) => bytes !== null);
  const total = sizes.reduce((sum, [, bytes]) => sum + (bytes ?? 0), 0);
  const hidden = state.fixed.includes("computer");
  return (
    <Group
      title={t("server.storage")}
      action={
        known && !hidden ? (
          <span className="text-sm text-muted" data-format>
            {formatBytes(total)}
          </span>
        ) : undefined
      }
    >
      <Rows>
        <div className="flex min-w-0 flex-col gap-3 p-4">
          {known && hidden ? (
            <p className={big} data-format>
              {formatBytes(total)} <span className="text-base font-normal text-muted">{t("server.used")}</span>
            </p>
          ) : null}
          {known && total > 0 ? (
            <div aria-hidden="true" className="flex h-2.5 gap-0.5 overflow-hidden rounded-full bg-line">
              {sizes.map(([term, bytes], index) =>
                bytes === null || bytes === 0 ? null : <span key={term} className={PARTS[index]} style={{ width: `${(bytes / total) * 100}%` }} />,
              )}
            </div>
          ) : null}
          <dl className="flex flex-wrap gap-x-6 gap-y-2 text-sm">
            {sizes.map(([term, bytes], index) => (
              <div key={term} className="flex items-center gap-2">
                <span aria-hidden="true" className={`size-2.5 rounded-sm ${PARTS[index]}`} />
                <dt>{term}</dt>
                <dd className="font-semibold">
                  {bytes === null ? <span className="font-normal text-muted">{t("server.measuring")}</span> : <span data-format>{formatBytes(bytes)}</span>}
                </dd>
              </div>
            ))}
          </dl>
        </div>
        {state.data_dir === null ? null : (
          <Row icon={<FolderIcon />} label={t("server.dataDir")}>
            <Said className="break-all">{state.data_dir}</Said>
          </Row>
        )}
        {state.originals === undefined ? null : <FarStorage originals={state.originals} />}
        <Row icon={<LockIcon />} label={t("server.lock")} hint={lockText(state.lock)} />
        <Row icon={<TrashIcon />} label={t("server.emptyTrash")} hint={state.empty_trash ? t("server.emptyTrashOn") : t("server.emptyTrashOff")} />
      </Rows>
    </Group>
  );
}

const FAR_TROUBLES = ["no_answer", "key", "no_bucket", "full", "clock", "strange", "takes_nothing", "deletes_nothing", "owner_unknown", "not_read", "often", "ended"] as const;

/** What the storage has yet to take, and what is wrong with it. Late, or in trouble, it asks for attention. */
function FarStorage({ originals }: { originals: NonNullable<ServerState["originals"]> }) {
  const { waiting, waiting_bytes, oldest, late, trouble, trouble_since: since, away, damaged } = originals;
  const known = FAR_TROUBLES.find((one) => one === trouble);
  return (
    <Row
      icon={late || trouble !== undefined || damaged > 0 ? <AlertIcon /> : <DriveIcon />}
      label={t("server.farStorage")}
      hint={
        <>
          {trouble !== undefined ? (
            <span className="block text-ink">
              {t(known === undefined ? "server.far.other" : `server.far.${known}`)}
              {away ? <> {t("server.farUnopened")}</> : null}
              {since === undefined ? null : <span data-format> {t("server.farSince", { date: formatInstant(since) })}</span>}
              {trouble === "ended" ? null : <> {t("server.farGoesOn")}</>}
            </span>
          ) : null}
          {damaged > 0 ? (
            <span data-format className="block text-ink">
              {t("server.farDamaged", { count: damaged })}
            </span>
          ) : null}
          {waiting === 0 || oldest === undefined ? (
            t(trouble === undefined ? "server.farAll" : "server.farNoneWaits")
          ) : (
            <span data-format>{t("server.farWaiting", { count: waiting, size: formatBytes(waiting_bytes), date: formatInstant(oldest) })}</span>
          )}
        </>
      }
    >
      {away ? (
        <Pill tone="bad">{t("server.farAway")}</Pill>
      ) : trouble !== undefined || damaged > 0 ? (
        <Pill tone="attention">{t("server.farFails")}</Pill>
      ) : late ? (
        <Pill tone="attention">{t("server.farBehind")}</Pill>
      ) : null}
    </Row>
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
            <Row key={key} icon={<PackageIcon />} label={t(name)} hint={found === null ? t(missing) : undefined}>
              {found === null ? <Pill tone="attention">{t("server.notFound")}</Pill> : <Said className="text-muted">{found}</Said>}
            </Row>
          );
        })}
      </Rows>
    </Group>
  );
}

/** How the server stands: running, for how long, whether login is on, and what recovery did when it started. */
function Standing({ state }: { state: ServerState }) {
  const off = state.login === "off";
  return (
    <StatusCard
      tone={off ? "attention" : "ok"}
      icon={off ? <AlertIcon size={24} /> : <CheckIcon size={24} />}
      title={off ? t("server.runningLoginOff") : t("server.running")}
      detail={
        <>
          <span translate="no" data-format>
            {t("server.versionShort", { version: state.version })}
          </span>
          {" · "}
          <span data-format>{t("server.upFor", { time: uptimeText(state.uptime_seconds) })}</span>
          {state.recovery.length === 0 ? (
            <>
              {" · "}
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

export function Server() {
  const server = useServerState({ enabled: useAdministrator(), every: EVERY });
  return (
    <ConsolePage title={t("server.title")} query={server}>
      {(state) => (
        <>
          <Standing state={state} />
          {state.fixed.includes("computer") ? null : <Machine resources={state.resources} />}
          <Kept state={state} />
          <Listening state={state} />
          <Helpers helpers={state.helpers} />
        </>
      )}
    </ConsolePage>
  );
}
