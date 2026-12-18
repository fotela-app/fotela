// Settings → Search: the model, its switch or upgrade, how fast photos are looked at, and where search runs.
import { type FormEvent, useRef, useState } from "react";
import {
  useCancelSearchDownload,
  useChooseSearchModel,
  useLibraries,
  usePlaceSearchHelper,
  useRemoveSearchPack,
  useSearchModel,
  useSearchState,
  useSetSearchSpeed,
} from "../../api/queries";
import type { SearchModel, SearchPack } from "../../api/shapes";
import { formatBytes, formatMemory, formatNumber, formatPercent, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Button, Dialog, Field, inputClass } from "../../ui";
import { ConsolePage, NeedsLogin, OwnPassword, Said, useLoginOff, wrongPassword } from "./parts";

/** The policy that goes with the Gemma models, linked from their licence (opened by the person, never fetched). */
const GEMMA_POLICY = "https://ai.google.dev/gemma/prohibited_use_policy";

/** How far a switch has come, in percent: nothing known yet is 0. */
function share(progress: { done: number; total: number } | undefined): string {
  if (progress === undefined || progress.total === 0) return formatPercent(0);
  return formatPercent(Math.floor((100 * Math.min(progress.done, progress.total)) / progress.total));
}

const packName = (id: string, model: SearchModel) => model.packs.find((pack) => pack.id === id)?.name ?? id;

/** Whether search can be used, a switch or an upgrade under way, and a helper there that is out of date. */
function Standing({ model }: { model: SearchModel }) {
  const change = model.switch;
  const serving = model.serving ?? model.model;
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h2 className="text-lg font-semibold">{t("search.standing")}</h2>
      {model.ready ? (
        <p>{t("search.ready")}</p>
      ) : model.reason === undefined ? (
        <p>{t("search.checking")}</p>
      ) : (
        <p>
          {t("search.notReady")} <Said>{model.reason}</Said>
        </p>
      )}
      {change === undefined ? null : change.held !== undefined ? (
        <p>
          <span translate="no">{t("search.switchHeld", { model: packName(change.model, model) })}</span> <Said>{change.held}</Said>
        </p>
      ) : (
        <div className="flex min-w-0 flex-col gap-1.5">
          <p className="font-semibold">
            {change.why === "upgrade"
              ? t("search.updating", { percent: share(change.progress) })
              : t("search.switching", {
                  model: packName(change.model, model),
                  percent: share(change.progress),
                })}
          </p>
          {change.progress !== undefined && change.progress.total > 0 ? (
            <>
              <progress
                aria-label={
                  change.why === "upgrade"
                    ? t("search.updating", { percent: share(change.progress) })
                    : t("search.switching", {
                        model: packName(change.model, model),
                        percent: share(change.progress),
                      })
                }
                className="w-full accent-accent"
                value={Math.min(change.progress.done, change.progress.total)}
                max={change.progress.total}
              />
              <p className="text-sm text-muted" data-format>
                {t("search.progressOf", {
                  done: formatNumber(change.progress.done),
                  total: formatNumber(change.progress.total),
                })}
              </p>
            </>
          ) : null}
          <p className="text-sm text-muted">
            {change.why === "upgrade"
              ? t("search.updatingNote")
              : t("search.switchingNote", {
                  serving: packName(serving, model),
                  model: packName(change.model, model),
                })}
          </p>
        </div>
      )}
      {model.helper.outdated === true && model.helper.version !== undefined ? (
        <p className="text-danger">{t("search.outdated", { version: model.helper.version })}</p>
      ) : null}
    </section>
  );
}

/** About how long is left, in minutes under two hours, else in hours. */
function timeLeft(seconds: number): string {
  const minutes = Math.max(1, Math.ceil(seconds / 60));
  return minutes < 120 ? t("search.indexingMinutes", { count: minutes }) : t("search.indexingHours", { count: Math.round(minutes / 60) });
}

/** How far one library's photos are: looked at by the model, waiting, or not readable. Read again while photos are being looked at. */
function LibraryIndexing({ slug, name, speed }: { slug: string; name: string; speed: string }) {
  const state = useSearchState(slug, { poll: true }).data;
  if (state === undefined) return null;
  const { done, total, passed_over: unread, running, seconds_left: seconds } = state.progress;
  const looked = Math.min(done, total);
  const waiting = Math.max(0, total - done - unread);
  return (
    <li className="flex min-w-0 flex-col gap-1 py-2">
      <p className="m-0 flex min-w-0 flex-wrap justify-between gap-x-3">
        <b translate="no" className="break-words">
          {name}
        </b>
        <span className="text-muted" data-format>
          {total === 0 ? t("search.indexingNone") : waiting === 0 ? t("search.indexingAll", { count: total }) : t("search.indexingOf", { done: formatNumber(looked), total: formatNumber(total) })}
        </span>
      </p>
      {waiting > 0 ? (
        <>
          <progress aria-label={t("search.indexingOf", { done: formatNumber(looked), total: formatNumber(total) })} className="w-full accent-accent" value={looked} max={total} />
          <p className="m-0 text-sm text-muted" data-format>
            {speed === "paused"
              ? t("search.indexingPaused", { count: waiting })
              : running === true && seconds !== undefined
                ? timeLeft(seconds)
                : t("search.indexingWaiting", { count: waiting })}
          </p>
        </>
      ) : null}
      {unread > 0 ? (
        <p className="m-0 text-sm text-muted" data-format>
          {t("search.indexingUnread", { count: unread })}
        </p>
      ) : null}
    </li>
  );
}

/** Every library's photos and how far the model in use has looked at them. */
function Indexing({ model }: { model: SearchModel }) {
  const libraries = useLibraries().data ?? [];
  if (!model.ready || libraries.length === 0) return null;
  return (
    <section className="flex min-w-0 flex-col gap-1">
      <h2 className="text-lg font-semibold">{t("search.indexing")}</h2>
      <p className="m-0 text-muted">{t("search.indexingLead")}</p>
      <ul className="flex flex-col divide-y divide-edge">
        {libraries.map((library) => (
          <LibraryIndexing key={library.slug} slug={library.slug} name={library.name} speed={model.speed} />
        ))}
      </ul>
    </section>
  );
}

/** One model: what it is, what it needs, whether it is installed, and what may be done with it. */
/** A download under way: how far it has come, and Cancel. */
function Downloading({ download, name }: { download: NonNullable<SearchModel["download"]>; name: string }) {
  const cancel = useCancelSearchDownload();
  const percent = share(download);
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <progress
        aria-label={`${name}: ${t("search.downloading", { percent })}`}
        className="w-full accent-accent"
        value={Math.min(download.done, download.total)}
        max={Math.max(download.total, 1)}
      />
      <p className="text-sm text-muted" data-format>
        {t("search.downloading", { percent })} · {t("search.downloadingOf", { done: formatBytes(download.done), total: formatBytes(download.total) })}
      </p>
      <div>
        <Button disabled={cancel.isPending} onClick={() => cancel.mutate({})}>
          {t("search.downloadCancel")}
        </Button>
      </div>
      <ErrorText error={cancel.error} />
    </div>
  );
}

function Pack({
  pack,
  model,
  onUse,
  onDelete,
  onDownload,
}: {
  pack: SearchPack;
  model: SearchModel;
  onUse: () => void;
  onDelete: () => void;
  onDownload: () => void;
}) {
  const inUse = pack.id === (model.serving ?? model.model);
  const chosen = pack.id === model.model;
  const memory = model.helper.memory;
  const short = pack.memory !== undefined && memory !== undefined && memory < pack.memory.minimum;
  const remote = model.helper.where === "remote" ? model.helper.address : undefined;
  const downloading = model.download?.model === pack.id ? model.download : undefined;
  const failed = model.download_failed?.model === pack.id ? model.download_failed.reason : undefined;
  return (
    <li className="flex min-w-0 flex-col gap-1.5 border-b border-line py-3">
      <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
        <span translate="no" className="font-semibold">
          {pack.name}
        </span>
        <span className="text-sm text-muted">
          {!pack.installed ? t("search.notInstalled") : inUse ? t("search.inUse") : chosen ? t("search.chosen") : t("search.installed")}
        </span>
      </div>
      <p className="text-sm">
        {t("search.licence")} <Said>{pack.licence}</Said>
      </p>
      {pack.family === "eg2" ? (
        <p className="text-sm">
          {t("search.policyNote")}{" "}
          <a href={GEMMA_POLICY} target="_blank" rel="noopener noreferrer" className="text-accent underline">
            {t("search.policy")}
          </a>
        </p>
      ) : null}
      <p className="text-sm text-muted" data-format>
        {t("search.size", { size: formatBytes(pack.size) })}
      </p>
      {pack.memory !== undefined ? (
        <p className="text-sm text-muted" data-format>
          {t("search.memoryNeeds", {
            minimum: formatMemory(pack.memory.minimum),
            recommended: formatMemory(pack.memory.recommended),
          })}
        </p>
      ) : null}
      {short && memory !== undefined ? (
        <p className="text-sm text-danger" data-format>
          {t("search.memoryHas", { memory: formatMemory(memory) })} {t("search.memoryShort")}
        </p>
      ) : null}
      {downloading !== undefined ? <Downloading download={downloading} name={pack.name} /> : null}
      {failed !== undefined && downloading === undefined ? (
        <p className="text-sm text-danger">
          {t("search.downloadFailed")} <Said>{failed}</Said>
        </p>
      ) : null}
      {pack.installed || downloading !== undefined ? null : (
        <>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="go"
              aria-label={t("search.downloadNamed", { model: pack.name, size: formatBytes(pack.size) })}
              disabled={short || model.download !== undefined}
              onClick={onDownload}
            >
              {t("search.download", { size: formatBytes(pack.size) })}
            </Button>
          </div>
          {short ? <p className="text-sm text-muted">{t("search.downloadShort")}</p> : null}
          <p className="text-sm text-muted">{remote !== undefined ? t("search.installHowRemote", { address: remote }) : t("search.installHow")}</p>
        </>
      )}
      {(pack.installed && !chosen) || pack.removable ? (
        <div className="flex flex-wrap gap-2">
          {pack.installed && !chosen ? (
            <Button aria-label={t("search.useNamed", { model: pack.name })} onClick={onUse}>
              {t("search.use")}
            </Button>
          ) : null}
          {pack.removable ? (
            <Button variant="bad" aria-label={t("search.deleteNamed", { model: pack.name })} onClick={onDelete}>
              {t("search.delete")}
            </Button>
          ) : null}
        </div>
      ) : null}
    </li>
  );
}

/** The models the helper knows, the one in use first; choosing another and deleting one are confirmed. */
function Models({ model }: { model: SearchModel }) {
  const choose = useChooseSearchModel();
  const remove = useRemoveSearchPack();
  const [asking, setAsking] = useState<{
    what: "use" | "delete" | "download";
    pack: SearchPack;
  } | null>(null);
  const current = packName(model.serving ?? model.model, model);
  // Search was never ready here: nothing answers meanwhile.
  const first = !model.ready && model.serving === undefined;
  const memory = model.helper.memory;
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{t("search.models")}</h2>
        <p className="text-muted">{t("search.modelsLead")}</p>
        {memory !== undefined ? (
          <p className="text-sm text-muted" data-format>
            {t("search.memoryHas", { memory: formatMemory(memory) })}
          </p>
        ) : null}
      </div>
      <ul className="flex flex-col">
        {model.packs.map((pack) => (
          <Pack
            key={pack.id}
            pack={pack}
            model={model}
            onUse={() => setAsking({ what: "use", pack })}
            onDelete={() => setAsking({ what: "delete", pack })}
            onDownload={() => setAsking({ what: "download", pack })}
          />
        ))}
      </ul>
      <ErrorText error={choose.error ?? remove.error} />
      {asking !== null ? (
        <Dialog
          title={asking.what === "use" ? t("search.useTitle") : asking.what === "download" ? t("search.downloadTitle") : t("search.deleteTitle")}
          onClose={() => setAsking(null)}
        >
          <div className="mt-4 flex flex-col gap-4">
            <p className="m-0" data-format>
              {asking.what === "use"
                ? t("search.useAsk", { model: asking.pack.name, current })
                : asking.what === "download"
                  ? first
                    ? t("search.downloadAskFirst", { model: asking.pack.name, size: formatBytes(asking.pack.size) })
                    : t("search.downloadAsk", { model: asking.pack.name, size: formatBytes(asking.pack.size), current })
                  : t("search.deleteAsk", { model: asking.pack.name })}
            </p>
            <div className="flex flex-wrap justify-end gap-2">
              <Button onClick={() => setAsking(null)}>{t("common.cancel")}</Button>
              <Button
                variant={asking.what === "delete" ? "bad" : "go"}
                disabled={choose.isPending || remove.isPending}
                onClick={() => {
                  if (asking.what === "delete") remove.mutate({ model: asking.pack.id });
                  else choose.mutate({ model: asking.pack.id });
                  setAsking(null);
                }}
              >
                {asking.what === "use" ? t("search.useConfirm") : asking.what === "download" ? t("search.downloadConfirm") : t("search.deleteConfirm")}
              </Button>
            </div>
          </div>
        </Dialog>
      ) : null}
    </section>
  );
}

/** A speed's name and what it does; a speed this page does not know is called what the server calls it. */
function speedSaid(speed: string): [string, string] {
  if (speed === "paused") return [t("search.speedPaused"), t("search.speedPausedNote")];
  if (speed === "low") return [t("search.speedLow"), t("search.speedLowNote")];
  if (speed === "normal") return [t("search.speedNormal"), t("search.speedNormalNote")];
  if (speed === "full") return [t("search.speedFull"), t("search.speedFullNote")];
  return [speed, ""];
}

function Speed({ model }: { model: SearchModel }) {
  const set = useSetSearchSpeed();
  const shown = set.isPending ? (set.variables?.speed ?? model.speed) : model.speed;
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h2 className="text-lg font-semibold">{t("search.speed")}</h2>
      <p className="text-muted">{t("search.speedLead")}</p>
      {/* A list, as the console's other choices: every choice reached by Tab, and large enough on a phone. */}
      <Field label={t("search.speedChoose")} hint={speedSaid(shown)[1]}>
        {(props) => (
          <select {...props} className={inputClass} value={shown} disabled={set.isPending} onChange={(event) => set.mutate({ speed: event.target.value })}>
            {model.speeds.map((speed) => (
              <option key={speed} value={speed}>
                {speedSaid(speed)[0]}
              </option>
            ))}
          </select>
        )}
      </Field>
      <ErrorText error={set.error} />
    </section>
  );
}

/** Where the helper runs: here, or on another computer paired by its address and code; the password asked again. */
function Where({ model }: { model: SearchModel }) {
  const place = usePlaceSearchHelper();
  const loginOff = useLoginOff();
  const remote = model.helper.where === "remote";
  const [where, setWhere] = useState<"this" | "remote">(remote ? "remote" : "this");
  const [address, setAddress] = useState(model.helper.address ?? "");
  const [code, setCode] = useState("");
  const [own, setOwn] = useState("");
  const [problems, setProblems] = useState<{
    address?: string;
    code?: string;
    own?: string;
  }>({});
  const [saved, setSaved] = useState(false);
  const ownField = useRef<HTMLInputElement>(null);
  // Nothing to send: this computer already, or another one already paired with no new code.
  const unchanged = where === "this" ? !remote : remote && code === "" && address === (model.helper.address ?? "");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = {
      ...(where === "remote" && address.trim() === "" ? { address: t("search.addressEmpty") } : {}),
      ...(where === "remote" && code.trim() === "" ? { code: t("search.codeEmpty") } : {}),
      ...(own === "" ? { own: t("jobs.yourPasswordEmpty") } : {}),
    };
    setProblems(found);
    setSaved(false);
    if (Object.keys(found).length > 0) return;
    const body = where === "this" ? { password: own, where: "this" as const } : { password: own, address: address.trim(), code: code.trim() };
    place.mutate(body, {
      onSuccess: () => {
        setOwn("");
        setCode("");
        setSaved(true);
      },
      onError: (error) => {
        if (!wrongPassword(error)) return;
        setOwn("");
        ownField.current?.focus();
      },
    });
  };
  return (
    <section className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{t("search.where")}</h2>
        <p className="text-muted">{t("search.whereLead")}</p>
        {remote && model.helper.address !== undefined ? <p>{t("search.pairedWith", { address: model.helper.address })}</p> : null}
      </div>
      {loginOff ? (
        <NeedsLogin />
      ) : (
        <form onSubmit={submit} noValidate className="flex min-w-0 flex-col gap-4">
          <Field label={t("search.whereChoose")}>
            {(props) => (
              <select {...props} className={inputClass} value={where} onChange={(event) => setWhere(event.target.value === "remote" ? "remote" : "this")}>
                <option value="this">{t("search.thisComputer")}</option>
                <option value="remote">{t("search.anotherComputer")}</option>
              </select>
            )}
          </Field>
          {where === "remote" ? (
            <>
              <Field label={t("search.address")} hint={t("search.addressHint")} error={problems.address ?? null}>
                {(props) => (
                  <input
                    {...props}
                    className={inputClass}
                    value={address}
                    onChange={(event) => setAddress(event.target.value)}
                    autoComplete="off"
                    spellCheck={false}
                  />
                )}
              </Field>
              <Field label={t("search.code")} hint={t("search.codeHint")} error={problems.code ?? null}>
                {(props) => (
                  <input
                    {...props}
                    className={inputClass}
                    value={code}
                    onChange={(event) => setCode(event.target.value)}
                    autoComplete="off"
                    spellCheck={false}
                  />
                )}
              </Field>
            </>
          ) : null}
          {unchanged ? null : <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problems.own ?? null} />}
          <ErrorText error={place.error} />
          {saved && !place.isPending ? <output className="block">{t("search.whereSaved")}</output> : null}
          {unchanged ? null : (
            <div>
              <Button type="submit" variant="go" disabled={place.isPending}>
                {where === "this" ? t("search.useThisComputer") : t("search.pair")}
              </Button>
            </div>
          )}
        </form>
      )}
    </section>
  );
}

export function Search() {
  const model = useSearchModel({ enabled: useAdministrator() });
  return (
    <ConsolePage title={t("search.title")} lead={t("search.lead")} query={model}>
      {(data) => (
        <>
          <Standing model={data} />
          <Indexing model={data} />
          <Models model={data} />
          <Speed model={data} />
          <Where model={data} />
        </>
      )}
    </ConsolePage>
  );
}
