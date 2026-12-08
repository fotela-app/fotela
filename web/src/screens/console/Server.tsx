// Settings → Server: what `serve` holds about itself and the computer it runs on, read from GET /api/admin/server
// every 10 seconds while the section is open.
import type { ReactNode } from "react";
import { useServerState } from "../../api/queries";
import type { LibraryCounts, Resources, ServerState } from "../../api/shapes";
import { formatBytes, formatMemory, formatNumber, formatPercent, t } from "../../i18n";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Listening } from "./Listening";
import { ConsolePage, LibraryName, Said } from "./parts";

function Entry({ term, children }: { term: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <dt className="text-sm text-muted">{term}</dt>
      <dd className="min-w-0 break-words">{children}</dd>
    </div>
  );
}

/** How often the section reads the server again: the resources change. */
const EVERY = 10_000;

const card = "flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface p-4";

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
  return <meter aria-label={label} aria-valuetext={text} min={0} max={total} value={Math.min(used, total)} {...past} className="h-2 w-full" />;
}

function Processor({ resources }: { resources: Resources }) {
  const [one, five, fifteen] = resources.load_average ?? [];
  return (
    <li className={card}>
      <h3 className="text-base font-semibold">{t("server.processor")}</h3>
      <p data-format>{t("server.cores", { count: resources.cpu_cores })}</p>
      {one !== undefined && five !== undefined && fifteen !== undefined ? (
        <div>
          <p data-format>{t("server.load", { one, five, fifteen })}</p>
          <p className="text-sm text-muted">{t("server.loadNote", { cores: resources.cpu_cores })}</p>
        </div>
      ) : null}
      <p className="text-muted">
        {resources.process_cpu_percent === null ? (
          t("server.fotelaCpuSoon")
        ) : (
          <span data-format>{t("server.fotelaCpu", { share: formatPercent(resources.process_cpu_percent) })}</span>
        )}
      </p>
    </li>
  );
}

function Memory({ resources }: { resources: Resources }) {
  const used = Math.max(0, resources.memory_total - resources.memory_available);
  const text = t("server.memoryUsed", { used: formatMemory(used), total: formatMemory(resources.memory_total) });
  return (
    <li className={card}>
      <h3 className="text-base font-semibold">{t("server.memory")}</h3>
      <p data-format>{text}</p>
      <Bar label={t("server.memoryBar")} used={used} total={resources.memory_total} text={text} />
      {resources.process_memory === null ? null : (
        <p className="text-muted" data-format>
          {t("server.fotelaMemory", { amount: formatMemory(resources.process_memory) })}
        </p>
      )}
    </li>
  );
}

function Disk({ resources }: { resources: Resources }) {
  const used = Math.max(0, resources.disk_total - resources.disk_available);
  const text = t("server.diskUsed", { used: formatBytes(used), total: formatBytes(resources.disk_total) });
  return (
    <li className={card}>
      <h3 className="text-base font-semibold">{t("server.disk")}</h3>
      {resources.disk_total === 0 ? (
        <p>{t("server.diskUnknown")}</p>
      ) : (
        <>
          <p data-format>{text}</p>
          <Bar label={t("server.diskBar")} used={used} total={resources.disk_total} text={text} warn />
          <p className="text-muted" data-format>
            {t("server.diskFree", { free: formatBytes(resources.disk_available) })}
          </p>
        </>
      )}
      <p className="text-sm text-muted">{t("server.diskLead")}</p>
    </li>
  );
}

function Group({ title, lead, children }: { title: string; lead?: string; children: ReactNode }) {
  return (
    <section className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{title}</h2>
        {lead === undefined ? null : <p className="text-muted">{lead}</p>}
      </div>
      {children}
    </section>
  );
}

function Machine({ resources }: { resources: Resources }) {
  return (
    <Group title={t("server.resources")} lead={t("server.resourcesLead")}>
      <ul className="grid gap-3 wide:grid-cols-3">
        <Processor resources={resources} />
        <Memory resources={resources} />
        <Disk resources={resources} />
      </ul>
    </Group>
  );
}

function Storage({ resources }: { resources: Resources }) {
  const sizes: [string, number | null][] = [
    [t("server.originalsSize"), resources.originals_bytes],
    [t("server.thumbnailsSize"), resources.thumbnails_bytes],
    [t("server.indexSize"), resources.index_bytes],
  ];
  return (
    <Group title={t("server.storage")} lead={t("server.storageLead")}>
      <dl className="grid grid-cols-2 gap-3 wide:grid-cols-3">
        {sizes.map(([term, bytes]) => (
          <Entry key={term} term={term}>
            {bytes === null ? <span className="text-muted">{t("server.measuring")}</span> : <span data-format>{formatBytes(bytes)}</span>}
          </Entry>
        ))}
      </dl>
    </Group>
  );
}

const lockText = (lock: string): ReactNode =>
  lock === "flock" ? t("server.lockFlock") : lock === "lease" ? t("server.lockLease") : lock === "none" ? t("server.lockNone") : <Said>{lock}</Said>;

const loginText = (login: string): ReactNode =>
  login === "accounts" ? t("server.loginAccounts") : login === "off" ? t("server.loginOff") : login === "none" ? t("server.loginNone") : <Said>{login}</Said>;

const HELPERS = [
  ["heif", "server.heif", "server.heifMissing"],
  ["raw", "server.raw", "server.rawMissing"],
  ["video", "server.video", "server.videoMissing"],
  ["backup", "server.backup", "server.backupMissing"],
] as const;

function Helpers({ helpers }: { helpers: ServerState["helpers"] }) {
  return (
    <section className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{t("server.helpers")}</h2>
        <p className="text-muted">{t("server.helpersLead")}</p>
      </div>
      <dl className="flex flex-col gap-3">
        {HELPERS.map(([key, name, missing]) => {
          const found = helpers[key];
          return (
            <Entry key={key} term={t(name)}>
              {found === null ? t(missing) : <Said>{found}</Said>}
            </Entry>
          );
        })}
      </dl>
    </section>
  );
}

function Counts({ library }: { library: LibraryCounts }) {
  const counts: [string, ReactNode][] = [
    [t("server.photos"), formatNumber(library.assets)],
    [t("server.trashed"), formatNumber(library.trashed)],
    [t("server.originals"), formatNumber(library.blobs)],
    [t("server.size"), formatBytes(library.bytes)],
    [t("server.albums"), formatNumber(library.albums)],
    [t("server.journal"), formatNumber(library.journal_seq)],
  ];
  return (
    <li className="flex min-w-0 flex-col gap-3 rounded-lg border border-line bg-surface p-4">
      <LibraryName library={library} />
      <dl className="grid grid-cols-2 gap-3 wide:grid-cols-3">
        {counts.map(([term, value]) => (
          <Entry key={term} term={term}>
            <span data-format>{value}</span>
          </Entry>
        ))}
      </dl>
    </li>
  );
}

export function Server() {
  const server = useServerState({ enabled: useAdministrator(), every: EVERY });
  return (
    <ConsolePage title={t("server.title")} lead={t("server.lead")} query={server}>
      {(state) => (
        <>
          <Machine resources={state.resources} />
          <Storage resources={state.resources} />
          <Group title={t("server.thisServer")}>
            <dl className="flex flex-col gap-3">
              <Entry term={t("server.version")}>
                <span translate="no" data-format>
                  {state.version}
                </span>
              </Entry>
              <Entry term={t("server.uptime")}>
                <span data-format>{uptimeText(state.uptime_seconds)}</span>
              </Entry>
              <Entry term={t("server.dataDir")}>
                <Said className="break-all">{state.data_dir}</Said>
              </Entry>
              <Entry term={t("server.lock")}>{lockText(state.lock)}</Entry>
              <Entry term={t("server.emptyTrash")}>{state.empty_trash ? t("server.emptyTrashOn") : t("server.emptyTrashOff")}</Entry>
            </dl>
          </Group>
          <Listening state={state} />
          <Group title={t("server.login")}>
            <p>{loginText(state.login)}</p>
          </Group>
          <Helpers helpers={state.helpers} />
          <Group title={t("server.recovery")}>
            {state.recovery.length === 0 ? (
              <p className="text-muted">{t("server.recoveryNone")}</p>
            ) : (
              <ul className="list-disc pl-6">
                {state.recovery.map((note, index) => (
                  <li key={index} className="break-words">
                    <Said>{note}</Said>
                  </li>
                ))}
              </ul>
            )}
          </Group>
          <Group title={t("server.libraries")}>
            <ul className="flex flex-col gap-3">
              {state.libraries.map((library) => (
                <Counts key={library.slug} library={library} />
              ))}
            </ul>
          </Group>
        </>
      )}
    </ConsolePage>
  );
}
