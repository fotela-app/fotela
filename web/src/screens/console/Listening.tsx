// Where the server listens, in Settings → Server: the address and port, the names it answers to and the
// trusted proxies, each with where it came from.
import type { ReactNode } from "react";
import type { ServerState } from "../../api/shapes";
import { t } from "../../i18n";
import { Said } from "./parts";

type Setting = ServerState["listen"] | ServerState["origins"];

function fromText(setting: Setting): ReactNode {
  if (setting.from === "flag") return t("server.fromFlag", { flag: setting.flag ?? "" });
  if (setting.from === "saved") return t("server.fromSaved");
  return t("server.fromDefault");
}

function Values({ values }: { values: string[] }) {
  if (values.length === 0) return <p>{t("server.noneSet")}</p>;
  return (
    <ul className="flex flex-col">
      {values.map((value) => (
        <li key={value} className="break-all">
          <Said>{value}</Said>
        </li>
      ))}
    </ul>
  );
}

function Entry({ term, setting, children }: { term: string; setting: Setting; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <dt className="text-sm text-muted">{term}</dt>
      <dd className="min-w-0">
        {children}
        <p className="text-sm text-muted">{fromText(setting)}</p>
      </dd>
    </div>
  );
}

/** The flags the server was started with that set where it listens, in the order of the form. */
export function flagsOf(state: ServerState): string[] {
  const flags = [state.listen, state.origins, state.trust_proxy].flatMap((setting) => (setting.from === "flag" && setting.flag !== undefined ? [setting.flag] : []));
  return [...new Set(flags)];
}

export function Listening({ state }: { state: ServerState }) {
  const flags = flagsOf(state);
  return (
    <section className="flex min-w-0 flex-col gap-3">
      <h2 className="text-lg font-semibold">{t("server.listening")}</h2>
      <dl className="flex flex-col gap-3">
        <Entry term={t("server.listen")} setting={state.listen}>
          <p className="break-all">
            <Said>{state.listen.value}</Said>
          </p>
        </Entry>
        <Entry term={t("server.origins")} setting={state.origins}>
          <Values values={state.origins.value} />
        </Entry>
        <Entry term={t("server.trustProxy")} setting={state.trust_proxy}>
          <Values values={state.trust_proxy.value} />
        </Entry>
      </dl>
      {flags.length > 0 ? (
        <p className="rounded bg-warn px-3.5 py-3 text-warn-ink">
          {t("server.flagNote", { flags: flags.join(", ") })}
        </p>
      ) : null}
    </section>
  );
}
