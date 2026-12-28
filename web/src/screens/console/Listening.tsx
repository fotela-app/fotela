// The parts of /admin/address that say where the server listens: the address and port, the names it answers to, the
// trusted proxies, the address for guests and the login, each with where it came from; a change and its keeping.
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { leaveFor } from "../../api/client";
import { useChangeListening, useKeepListening } from "../../api/queries";
import type { PendingListening, ServerState } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { AlertIcon, Button, Dialog, Field, GlobeIcon, Group, inputClass, KeyIcon, PeopleIcon, Pill, Row, Rows, ServerIcon, ShieldIcon } from "../../ui";
import { FixedNote, NeedsLogin, OwnPassword, Said, useLack, wrongPassword } from "./parts";

type Setting = { from: string; flag?: string };

function fromText(setting: Setting): ReactNode {
  if (setting.from === "flag") return t("server.fromFlag", { flag: setting.flag ?? "" });
  if (setting.from === "saved") return t("server.fromSaved");
  return t("server.fromDefault");
}

function Values({ values }: { values: string[] }) {
  if (values.length === 0) return <p className="text-muted">{t("server.noneSet")}</p>;
  return (
    <ul className="flex flex-col items-end">
      {values.map((value) => (
        <li key={value} className="break-all">
          <Said>{value}</Said>
        </li>
      ))}
    </ul>
  );
}

/** One setting as a row, with where it came from; one given by a flag has the flag beside its value too, since only the command line changes it. */
function Entry({ icon, term, setting, hint, children }: { icon: ReactNode; term: string; setting: Setting; hint?: string; children: ReactNode }) {
  return (
    <Row
      icon={icon}
      label={term}
      hint={
        <>
          {hint === undefined ? null : <span className="block">{hint}</span>}
          <span className="block">{fromText(setting)}</span>
        </>
      }
    >
      <div className="min-w-0 text-muted">{children}</div>
      {setting.from === "flag" && setting.flag !== undefined ? (
        <Pill>
          <span translate="no">{setting.flag}</span>
        </Pill>
      ) : null}
    </Row>
  );
}

/** The flags the server was started with that set where it listens, in the order of the form. */
export function flagsOf(state: ServerState): string[] {
  const flags = [state.listen, state.origins, state.trust_proxy, state.share_listen, state.share_origins].flatMap((setting) => (setting.from === "flag" && setting.flag !== undefined ? [setting.flag] : []));
  return [...new Set(flags)];
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");

const portOf = (listen: string) => /:(\d+)$/.exec(listen.trim())?.[1];

/** A textarea that takes one value per line. */
function Lines({ label, hint, value, onChange }: { label: string; hint: string; value: string; onChange: (value: string) => void }) {
  return (
    <Field label={label} hint={hint}>
      {(props) => (
        <textarea
          {...props}
          translate="no"
          rows={2}
          className={inputClass}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
        />
      )}
    </Field>
  );
}

/**
 * The change: on 200 the page goes at once to where the server now answers, there to keep it, and sends nothing
 * more to where it was (`leaveFor`): the old address is let go once the change is kept.
 */
export function ChangeDialog({ state, onClose }: { state: ServerState; onClose: () => void }) {
  const change = useChangeListening();
  const [listen, setListen] = useState(state.listen.value);
  const [origins, setOrigins] = useState(state.origins.value.join("\n"));
  const [proxies, setProxies] = useState(state.trust_proxy.value.join("\n"));
  const [shareListen, setShareListen] = useState(state.share_listen.value ?? "");
  const [shareOrigins, setShareOrigins] = useState(state.share_origins.value.join("\n"));
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<{ field: "listen" | "share" | "own"; text: string } | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const lack = useLack();
  const portMoves = portOf(listen) !== portOf(state.listen.value);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const shareNames = lines(shareOrigins);
    const shareChanged = shareListen.trim() !== (state.share_listen.value ?? "") || shareNames.join("\n") !== state.share_origins.value.join("\n");
    const lacking = lack(own);
    const found =
      listen.trim() === ""
        ? { field: "listen" as const, text: t("server.listenEmpty") }
        : shareNames.length > 0 && shareListen.trim() === "" && state.share_listen.value === null
          ? { field: "share" as const, text: t("server.shareNamesFirst") }
          : lacking !== null
            ? { field: "own" as const, text: lacking }
            : null;
    setProblem(found);
    if (found !== null) return;
    change.mutate(
      {
        listen: listen.trim(),
        origins: lines(origins),
        trust_proxy: lines(proxies),
        // Emptied, the address is taken away with its names (names with null are refused).
        ...(shareChanged ? (shareListen.trim() === "" ? { share_listen: null, share_origins: [] } : { share_listen: shareListen.trim(), share_origins: shareNames }) : {}),
        password: own,
      },
      {
        onSuccess: (answer) => leaveFor(new URL("/admin/address", answer?.origin ?? window.location.origin).href),
        onError: (error) => {
          if (!wrongPassword(error)) return;
          setOwn("");
          ownField.current?.focus();
        },
      },
    );
  };
  return (
    <Dialog title={t("server.dialogTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <Field label={t("server.listen")} hint={t("server.listenHint")} error={problem?.field === "listen" ? problem.text : null}>
          {(props) => (
            <input
              {...props}
              translate="no"
              className={inputClass}
              value={listen}
              onChange={(event) => setListen(event.target.value)}
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Field>
        <Lines label={t("server.originsLabel")} hint={t("server.originsHint")} value={origins} onChange={setOrigins} />
        <Lines label={t("server.proxiesLabel")} hint={t("server.proxiesHint")} value={proxies} onChange={setProxies} />
        <Field label={t("server.shareListen")} hint={t("server.shareListenHint")} error={problem?.field === "share" ? problem.text : null}>
          {(props) => (
            <input
              {...props}
              translate="no"
              className={inputClass}
              value={shareListen}
              onChange={(event) => setShareListen(event.target.value)}
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Field>
        <Lines label={t("server.shareOrigins")} hint={t("server.shareOriginsHint")} value={shareOrigins} onChange={setShareOrigins} />
        <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem?.field === "own" ? problem.text : null} />
        <div className="flex flex-col gap-2 rounded bg-warn px-3.5 py-3 text-warn-ink">
          <p>{t("server.keepNote")}</p>
          {portMoves ? <p>{t("server.portNote")}</p> : null}
          <p>{t("server.undoNote")}</p>
        </div>
        <ErrorText error={change.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={change.isPending || change.isSuccess}>
            {t("server.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** Seconds until `seconds` from the first render have gone by, counted down each second. */
function useSecondsLeft(seconds: number): number {
  const [ends] = useState(() => Date.now() + seconds * 1000);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(tick);
  }, []);
  return Math.max(0, Math.ceil((ends - now) / 1000));
}

/**
 * A change that waits to be kept. From the new address it is kept here; from anywhere else the page says where it
 * is tried. When the time is up the server has gone back on its own, and its state is read again.
 */
function Waiting({ pending }: { pending: PendingListening }) {
  const keep = useKeepListening();
  const client = useQueryClient();
  const left = useSecondsLeft(pending.seconds_left);
  useEffect(() => {
    if (left > 0) return;
    // A moment after the server's own end of it.
    const later = window.setTimeout(() => void client.invalidateQueries({ queryKey: ["admin", "server"] }), 1500);
    return () => window.clearTimeout(later);
  }, [left, client]);
  return (
    <section aria-labelledby="keep-listening" className="flex min-w-0 flex-col gap-3 rounded-[11px] bg-warn px-3.5 py-3 text-warn-ink">
      <h3 id="keep-listening" className="font-semibold">
        {t("server.keepTitle")}
      </h3>
      <dl className="flex flex-col gap-2">
        <div className="flex min-w-0 flex-col gap-0.5">
          <dt className="text-xs">{t("server.listen")}</dt>
          <dd className="break-all">
            <Said>{pending.listen}</Said>
          </dd>
        </div>
        <div className="flex min-w-0 flex-col gap-0.5">
          <dt className="text-xs">{t("server.origins")}</dt>
          <dd>
            <Values values={pending.origins} />
          </dd>
        </div>
        <div className="flex min-w-0 flex-col gap-0.5">
          <dt className="text-xs">{t("server.trustProxy")}</dt>
          <dd>
            <Values values={pending.trust_proxy} />
          </dd>
        </div>
        {pending.share_listen !== undefined ? (
          <div className="flex min-w-0 flex-col gap-0.5">
            <dt className="text-xs">{t("server.shareListen")}</dt>
            <dd className="break-all">{pending.share_listen === null ? t("server.shareNone") : <Said>{pending.share_listen}</Said>}</dd>
          </div>
        ) : null}
        {pending.share_origins !== undefined && pending.share_listen !== null ? (
          <div className="flex min-w-0 flex-col gap-0.5">
            <dt className="text-xs">{t("server.shareOrigins")}</dt>
            <dd>
              <Values values={pending.share_origins} />
            </dd>
          </div>
        ) : null}
      </dl>
      {left === 0 ? (
        <p>{t("server.keepGone")}</p>
      ) : pending.here ? (
        <p>{t("server.keepHere", { seconds: left })}</p>
      ) : (
        <p>{t("server.keepThere", { listen: pending.listen, seconds: left })}</p>
      )}
      <ErrorText error={keep.error} />
      {pending.here && left > 0 ? (
        <div>
          <Button variant="go" onClick={() => keep.mutate()} disabled={keep.isPending}>
            {t("server.keep")}
          </Button>
        </div>
      ) : null}
    </section>
  );
}

/** Whether the page offers to change where the server listens. */
export function changeable(state: ServerState, loginOff: boolean): boolean {
  return !state.fixed.includes("listen") && state.pending === undefined && flagsOf(state).length === 0 && !loginOff;
}

/** What stands in the way of a change, or waits for one: at most one of these. */
export function Hindrance({ state, loginOff }: { state: ServerState; loginOff: boolean }) {
  const flags = flagsOf(state);
  if (state.fixed.includes("listen")) return <FixedNote />;
  if (state.pending !== undefined) {
    const { pending } = state;
    return <Waiting key={`${pending.listen} ${pending.origins.join(" ")} ${pending.trust_proxy.join(" ")} ${pending.share_listen ?? ""} ${(pending.share_origins ?? []).join(" ")}`} pending={pending} />;
  }
  if (flags.length > 0) return <p className="rounded-[11px] bg-warn px-3.5 py-2.5 text-warn-ink">{t("server.flagNote", { flags: flags.join(", ") })}</p>;
  return loginOff ? <NeedsLogin /> : null;
}

/** What an address and port stands for, said of the two that people type without knowing. */
function listenHint(listen: string): string | undefined {
  const host = listen.replace(/:\d+$/, "");
  if (host === "127.0.0.1") return t("server.onlyThisComputer");
  if (host === "0.0.0.0" || host === "[::]") return t("server.everyNetwork");
  return undefined;
}

export function Listening({ state }: { state: ServerState }) {
  const hint = listenHint(state.listen.value);
  const accounts = state.login === "accounts";
  return (
    <>
      <Group title={t("server.listening")}>
        <Rows>
          <Entry icon={<GlobeIcon />} term={t("server.origins")} setting={state.origins}>
            <Values values={state.origins.value} />
          </Entry>
          <Entry icon={<ServerIcon />} term={t("server.listen")} setting={state.listen} {...(hint === undefined ? {} : { hint })}>
            <Said className="break-all">{state.listen.value}</Said>
          </Entry>
          <Entry icon={<ShieldIcon />} term={t("server.trustProxy")} setting={state.trust_proxy} {...(state.trust_proxy.value.length === 0 ? {} : { hint: t("server.proxyHint") })}>
            <Values values={state.trust_proxy.value} />
          </Entry>
        </Rows>
      </Group>
      <Group title={t("server.guests")}>
        <Rows>
          <Entry icon={<PeopleIcon />} term={t("server.shareListen")} setting={state.share_listen} hint={t("server.shareHint")}>
            {state.share_listen.value === null ? <p className="text-muted">{t("server.shareSame")}</p> : <Said className="break-all">{state.share_listen.value}</Said>}
          </Entry>
          {state.share_listen.value !== null ? (
            <Entry icon={<PeopleIcon />} term={t("server.shareOrigins")} setting={state.share_origins}>
              <Values values={state.share_origins.value} />
            </Entry>
          ) : null}
        </Rows>
      </Group>
      <Group title={t("server.login")}>
        <Rows>
          <Row icon={accounts ? <KeyIcon /> : <AlertIcon />} {...(accounts ? {} : { tone: "attention" as const })} label={t("server.login")} hint={loginText(state.login)}>
            <Pill tone={accounts ? "ok" : "attention"}>{accounts ? t("server.loginOn") : t("server.loginOffShort")}</Pill>
          </Row>
        </Rows>
      </Group>
    </>
  );
}

const loginText = (login: string): ReactNode =>
  login === "accounts" ? t("server.loginAccounts") : login === "off" ? t("server.loginOff") : login === "none" ? t("server.loginNone") : <Said>{login}</Said>;
