// Settings → Server: what `serve` holds about itself, read from GET /api/admin/server.
import type { ReactNode } from "react";
import { useServerState } from "../../api/queries";
import type { LibraryCounts, ServerState } from "../../api/shapes";
import { formatBytes, formatNumber, t } from "../../i18n";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Listening } from "./Listening";
import { ConsolePage, Said } from "./parts";

function Entry({ term, children }: { term: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <dt className="text-sm text-muted">{term}</dt>
      <dd className="min-w-0 break-words">{children}</dd>
    </div>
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
      <p className="min-w-0 break-words">
        <span translate="no" className="font-semibold">
          {library.name}
        </span>{" "}
        <span translate="no" className="text-muted">
          {library.slug}
        </span>
      </p>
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
  const server = useServerState({ enabled: useAdministrator() });
  return (
    <ConsolePage title={t("server.title")} lead={t("server.lead")} query={server}>
      {(state) => (
        <>
          <dl className="flex flex-col gap-3">
            <Entry term={t("server.version")}>
              <span translate="no" data-format>
                {state.version}
              </span>
            </Entry>
            <Entry term={t("server.dataDir")}>
              <Said className="break-all">{state.data_dir}</Said>
            </Entry>
            <Entry term={t("server.lock")}>{lockText(state.lock)}</Entry>
            <Entry term={t("server.login")}>{loginText(state.login)}</Entry>
            <Entry term={t("server.emptyTrash")}>{state.empty_trash ? t("server.emptyTrashOn") : t("server.emptyTrashOff")}</Entry>
          </dl>
          <Listening state={state} />
          <Helpers helpers={state.helpers} />
          <section className="flex min-w-0 flex-col gap-2">
            <h2 className="text-lg font-semibold">{t("server.recovery")}</h2>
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
          </section>
          <section className="flex min-w-0 flex-col gap-3">
            <h2 className="text-lg font-semibold">{t("server.libraries")}</h2>
            <ul className="flex flex-col gap-3">
              {state.libraries.map((library) => (
                <Counts key={library.slug} library={library} />
              ))}
            </ul>
          </section>
        </>
      )}
    </ConsolePage>
  );
}
