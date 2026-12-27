// Settings → Search: whether it can be used, how far photos have been looked at, the models, and how search runs.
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
import { Button, Dialog, Disclosure, DownloadIcon, Field, Group, inputClass, PackageIcon, PhotosIcon, Pill, ProcessorIcon, progressBar, Row, Rows, Segmented, SearchIcon, ServerIcon, StatusCard, type Tone } from "../../ui";
import { ConsolePage, FixedNote, NeedsLogin, OwnPassword, PhotosWait, Said, useFixed, useLack, useLoginOff, wrongPassword } from "./parts";

type Asking = { what: "use" | "delete" | "download"; pack: SearchPack };

/** The policy that goes with the Gemma models, linked from their licence (opened by the person, never fetched). */
const GEMMA_POLICY = "https://ai.google.dev/gemma/prohibited_use_policy";

/** How far a switch has come, in percent: nothing known yet is 0. */
function share(progress: { done: number; total: number } | undefined): string {
  if (progress === undefined || progress.total === 0) return formatPercent(0);
  return formatPercent(Math.floor((100 * Math.min(progress.done, progress.total)) / progress.total));
}

const packName = (id: string, model: SearchModel) => model.packs.find((pack) => pack.id === id)?.name ?? id;

/** A switch to another model, or an upgrade, as it goes and why its photos wait: or why it is held. */
function Change({ model }: { model: SearchModel }) {
  const change = model.switch;
  if (change === undefined) return null;
  const serving = model.serving ?? model.model;
  if (change.held !== undefined)
    return (
      <p className="rounded-lg bg-warn px-3 py-2 text-warn-ink">
        <span translate="no">{t("search.switchHeld", { model: packName(change.model, model) })}</span> <Said>{change.held}</Said>
      </p>
    );
  const said =
    change.why === "upgrade"
      ? t("search.updating", { percent: share(change.progress) })
      : t("search.switching", { model: packName(change.model, model), percent: share(change.progress) });
  return (
    <div className="flex min-w-0 flex-col gap-1.5 border-t border-line pt-3">
      <p className="font-semibold">{said}</p>
      {change.progress !== undefined && change.progress.total > 0 ? (
        <>
          <progress aria-label={said} className={`${progressBar} w-full`} value={Math.min(change.progress.done, change.progress.total)} max={change.progress.total} />
          <p className="text-sm text-muted" data-format>
            {t("search.progressOf", { done: formatNumber(change.progress.done), total: formatNumber(change.progress.total) })}
          </p>
        </>
      ) : null}
      {change.waiting === undefined ? null : (
        <p className="text-sm" data-format>
          <PhotosWait why={change.waiting} />
        </p>
      )}
      <p className="text-sm text-muted">
        {change.why === "upgrade" ? t("search.updatingNote") : t("search.switchingNote", { serving: packName(serving, model), model: packName(change.model, model) })}
      </p>
    </div>
  );
}

/** The processor that would look at the photos is slow for the model, as fotela found out itself. It may be used all the same. */
function SlowCpu({ model }: { model: SearchModel }) {
  return (
    <p className="rounded-lg bg-warn px-3 py-2 text-sm text-warn-ink">
      {t("search.slowCpu")}
      {model.helper.operator === true ? null : <> {t("search.slowCpuElsewhere")}</>}
    </p>
  );
}

/** Whether search can be used, first; on a server where it never was, the download that sets it up. */
function Standing({ model, fixed, onDownload }: { model: SearchModel; fixed: boolean; onDownload: (pack: SearchPack) => void }) {
  const chosen = model.packs.find((pack) => pack.id === model.model);
  const first = !model.ready && model.serving === undefined;
  // A shared helper's models are installed by whoever runs it.
  const offer = first && model.helper.shared !== true && chosen !== undefined && !chosen.installed && model.download === undefined ? chosen : undefined;
  const short = offer?.memory?.short === true;
  const tone: Tone = model.ready ? "ok" : model.reason === undefined ? "busy" : "attention";
  return (
    <StatusCard
      tone={tone}
      icon={<SearchIcon size={24} />}
      title={
        model.ready
          ? t("search.readyTitle")
          : offer !== undefined
            ? t("search.notSetUpTitle")
            : model.reason === undefined
              ? t("search.checkingTitle")
              : t("search.notReadyTitle")
      }
      detail={
        model.ready ? (
          t("search.answersWith", { model: packName(model.serving ?? model.model, model) })
        ) : offer !== undefined ? (
          t("search.notSetUpDetail")
        ) : model.reason === undefined ? undefined : (
          <Said>{model.reason}</Said>
        )
      }
      action={
        offer === undefined || fixed ? undefined : (
          <Button
            variant="go"
            aria-label={t("search.downloadNamed", { model: offer.name, size: formatBytes(offer.size) })}
            disabled={short}
            onClick={() => onDownload(offer)}
          >
            <DownloadIcon />
            {t("search.download", { size: formatBytes(offer.size) })}
          </Button>
        )
      }
    >
      <Change model={model} />
      {offer !== undefined && !fixed && model.helper.slow_cpu === true ? <SlowCpu model={model} /> : null}
      {model.helper.outdated === true && model.helper.version !== undefined ? (
        <p className="rounded-lg bg-warn px-3 py-2 text-warn-ink">{t("search.outdated", { version: model.helper.version })}</p>
      ) : null}
    </StatusCard>
  );
}

const HOUR = 3600;

/** About how long is left: in minutes under two hours, in hours under two days, else in days. */
function timeLeft(seconds: number): string {
  if (seconds < 2 * HOUR) return t("search.indexingMinutes", { count: Math.max(1, Math.ceil(seconds / 60)) });
  if (seconds < 48 * HOUR) return t("search.indexingHours", { count: Math.round(seconds / HOUR) });
  return t("search.indexingDays", { count: Math.round(seconds / HOUR / 24) });
}

/** What would shorten a long wait, of what the administrator can change here; nothing when that is nothing. */
function faster(model: SearchModel, fixed: boolean): string | undefined {
  if (fixed || model.workers === true || model.helper.shared === true) return undefined;
  const speed = model.speed !== "full";
  const elsewhere = model.helper.where === "this";
  if (speed && elsewhere) return t("search.indexingFaster");
  if (speed) return t("search.indexingFasterSpeed");
  return elsewhere ? t("search.indexingFasterElsewhere") : undefined;
}

/** How far one library's photos are: looked at by the model, waiting, or not readable. Read again while photos are being looked at. */
function LibraryIndexing({ slug, name, speed, advice }: { slug: string; name: string; speed: string; advice: string | undefined }) {
  const state = useSearchState(slug, { poll: true }).data;
  if (state === undefined) return null;
  const { done, total, passed_over: unread, running, seconds_left: seconds } = state.progress;
  const looked = Math.min(done, total);
  const waiting = Math.max(0, total - done - unread);
  const why = waiting > 0 && speed !== "paused" ? state.waiting : undefined;
  const of = t("search.indexingOf", { done: formatNumber(looked), total: formatNumber(total) });
  return (
    <li>
      <Row
        icon={<PhotosIcon />}
        label={<span translate="no">{name}</span>}
        hint={
          waiting > 0 || unread > 0 ? (
            <>
              {waiting > 0 ? (
                <span className="block" data-format>
                  {speed === "paused"
                    ? t("search.indexingPaused", { count: waiting })
                    : running === true && seconds !== undefined
                      ? timeLeft(seconds)
                      : t("search.indexingWaiting", { count: waiting })}
                </span>
              ) : null}
              {waiting > 0 && speed !== "paused" && running === true && seconds !== undefined && seconds > 24 * HOUR && advice !== undefined ? (
                <span className="block">{advice}</span>
              ) : null}
              {why !== undefined ? (
                <span className="block" data-format>
                  <PhotosWait why={why} />
                </span>
              ) : null}
              {unread > 0 ? (
                <span className="block" data-format>
                  {t("search.indexingUnread", { count: unread })}
                </span>
              ) : null}
            </>
          ) : undefined
        }
      >
        <div className="flex flex-col items-end gap-1.5">
          <span className={waiting > 0 ? "" : "text-muted"} data-format>
            {total === 0 ? t("search.indexingNone") : waiting === 0 ? t("search.indexingAll", { count: total }) : of}
          </span>
          {waiting > 0 ? <progress aria-label={of} className={`${progressBar} w-36`} value={looked} max={total} /> : null}
        </div>
      </Row>
    </li>
  );
}

/** A shared helper takes no photos: with no photo workers either, they wait for one, and the speed is nobody's. */
const nobodyLooks = (model: SearchModel) => model.helper.shared === true && model.workers !== true;

/** Every library's photos and how far the model in use has looked at them. */
function Indexing({ model, fixed }: { model: SearchModel; fixed: boolean }) {
  const libraries = useLibraries().data ?? [];
  if (!model.ready || libraries.length === 0) return null;
  const waits = nobodyLooks(model);
  const foot = model.workers === true ? t("search.indexingWorkers") : waits ? t("search.indexingShared") : t("search.indexingLead");
  return (
    <Group title={t("search.indexing")} foot={foot}>
      <Rows list>
        {libraries.map((library) => (
          // The speed is not a shared helper's: photos there wait for a worker, paused or not.
          <LibraryIndexing key={library.slug} slug={library.slug} name={library.name} speed={waits ? "" : model.speed} advice={faster(model, fixed)} />
        ))}
      </Rows>
    </Group>
  );
}

/** A download under way: how far it has come, and Cancel. */
function Downloading({ download, name, fixed }: { download: NonNullable<SearchModel["download"]>; name: string; fixed: boolean }) {
  const cancel = useCancelSearchDownload();
  const percent = share(download);
  return (
    <Row icon={<DownloadIcon />}>
      <div className="flex min-w-0 flex-[1_1_14rem] flex-col gap-1.5">
        <progress
          aria-label={`${name}: ${t("search.downloading", { percent })}`}
          className={`${progressBar} w-full`}
          value={Math.min(download.done, download.total)}
          max={Math.max(download.total, 1)}
        />
        <p className="text-sm text-muted" data-format>
          {t("search.downloading", { percent })} · {t("search.downloadingOf", { done: formatBytes(download.done), total: formatBytes(download.total) })}
        </p>
        <ErrorText error={cancel.error} />
      </div>
      {fixed ? null : (
        <Button className="min-h-11 px-3 text-sm rail:min-h-9" disabled={cancel.isPending} onClick={() => cancel.mutate({})}>
          {t("search.downloadCancel")}
        </Button>
      )}
    </Row>
  );
}

/** One model: its name and state, its licence, what it needs, and what may be done with it. */
function Pack({ pack, model, fixed, ask }: { pack: SearchPack; model: SearchModel; fixed: boolean; ask: (asking: Asking) => void }) {
  const inUse = pack.id === (model.serving ?? model.model);
  const chosen = pack.id === model.model;
  const memory = model.helper.memory;
  const short = pack.memory?.short === true;
  const downloading = model.download?.model === pack.id ? model.download : undefined;
  const failed = model.download_failed?.model === pack.id ? model.download_failed.reason : undefined;
  // The first download is offered in the status card.
  const first = !model.ready && model.serving === undefined && chosen;
  const state: [string, Tone] = !pack.installed
    ? [t("search.notInstalled"), "neutral"]
    : inUse
      ? [t("search.inUse"), "ok"]
      : chosen
        ? [t("search.chosen"), "busy"]
        : [t("search.installed"), "neutral"];
  return (
    <li>
      <Row
        head
        icon={
          <span className={`flex size-10 items-center justify-center rounded-lg ${inUse && pack.installed ? "bg-tint text-tint-ink" : "bg-field text-muted"}`}>
            <PackageIcon size={22} />
          </span>
        }
        label={
          <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <span translate="no">{pack.name}</span>
            <Pill tone={state[1]}>{state[0]}</Pill>
          </span>
        }
        hint={
          <span className="mt-1 flex flex-col gap-1">
            <span data-format>
              {t("search.size", { size: formatBytes(pack.size) })}
              {pack.memory !== undefined ? (
                <>
                  {" · "}
                  <span className={short ? "font-semibold text-ink" : undefined}>
                    {t("search.memoryNeeds", { minimum: formatMemory(pack.memory.minimum), recommended: formatMemory(pack.memory.recommended) })}
                  </span>
                </>
              ) : null}
            </span>
            <span>
              {t("search.licence")} <Said>{pack.licence}</Said>
            </span>
            {pack.family === "eg2" ? (
              <span>
                {t("search.policyNote")}{" "}
                <a href={GEMMA_POLICY} target="_blank" rel="noopener noreferrer" className="text-accent underline">
                  {t("search.policy")}
                </a>
              </span>
            ) : null}
          </span>
        }
      >
        {pack.installed && !chosen && !fixed ? (
          <Button className="min-h-11 px-3 text-sm rail:min-h-9" aria-label={t("search.useNamed", { model: pack.name })} onClick={() => ask({ what: "use", pack })}>
            {t("search.use")}
          </Button>
        ) : null}
        {pack.removable && !fixed ? (
          <Button variant="bare" className="min-h-11 px-3 text-sm rail:min-h-9 text-danger" aria-label={t("search.deleteNamed", { model: pack.name })} onClick={() => ask({ what: "delete", pack })}>
            {t("search.delete")}
          </Button>
        ) : null}
        {fixed || pack.installed || downloading !== undefined || first || model.helper.shared === true ? null : (
          <Button
            variant="go"
            className="min-h-11 px-3 text-sm rail:min-h-9"
            aria-label={t("search.downloadNamed", { model: pack.name, size: formatBytes(pack.size) })}
            disabled={short || model.download !== undefined}
            onClick={() => ask({ what: "download", pack })}
          >
            {t("search.download", { size: formatBytes(pack.size) })}
          </Button>
        )}
      </Row>
      {downloading !== undefined ? <Downloading download={downloading} name={pack.name} fixed={fixed} /> : null}
      {failed !== undefined && downloading === undefined ? (
        <Row tone="attention">
          <p className="text-sm">
            {t("search.downloadFailed")} <Said>{failed}</Said>
          </p>
        </Row>
      ) : null}
      {short && memory !== undefined ? (
        <Row tone="attention">
          <p className="text-sm" data-format>
            {t("search.memoryHas", { memory: formatMemory(memory) })} {t("search.memoryShort")}
            {pack.installed ? null : <> {t("search.downloadShort")}</>}
          </p>
        </Row>
      ) : null}
      {model.helper.slow_cpu === true && !fixed && !first && !chosen && !inUse ? (
        <Row>
          <SlowCpu model={model} />
        </Row>
      ) : null}
    </li>
  );
}

/** The models the helper knows; how one is installed without a connection, folded away. */
function Models({ model, fixed, ask, error }: { model: SearchModel; fixed: boolean; ask: (asking: Asking) => void; error: unknown }) {
  const memory = model.helper.memory;
  const remote = model.helper.where === "remote" ? model.helper.address : undefined;
  // One that another took the place of is not offered again; it stays while it is there or chosen.
  const packs = model.packs.filter((pack) => pack.replaced_by === undefined || pack.installed || pack.id === model.model || pack.id === model.download?.model);
  return (
    <Group
      title={t("search.models")}
      foot={
        <>
          {fixed ? t("jobs.fixed") : model.helper.shared === true ? t("search.modelsShared") : t("search.modelsLead")}
          {memory !== undefined ? (
            <>
              {" "}
              <span data-format>{t("search.memoryHas", { memory: formatMemory(memory) })}</span>
            </>
          ) : null}
        </>
      }
    >
      <Rows list>
        {packs.map((pack) => (
          <Pack key={pack.id} pack={pack} model={model} fixed={fixed} ask={ask} />
        ))}
      </Rows>
      <ErrorText error={error} />
      {!fixed && model.helper.shared !== true && packs.some((pack) => !pack.installed) ? (
        <Disclosure summary={t("search.installOffline")}>
          <p className="text-sm">{remote !== undefined ? t("search.installHowRemote", { address: remote }) : t("search.installHow")}</p>
        </Disclosure>
      ) : null}
    </Group>
  );
}

/** Asked before a model is used, downloaded or deleted. */
function AskDialog({
  asking,
  model,
  choose,
  remove,
  onClose,
}: {
  asking: Asking;
  model: SearchModel;
  choose: ReturnType<typeof useChooseSearchModel>;
  remove: ReturnType<typeof useRemoveSearchPack>;
  onClose: () => void;
}) {
  const current = packName(model.serving ?? model.model, model);
  // Search was never ready here: nothing answers meanwhile.
  const first = !model.ready && model.serving === undefined;
  return (
    <Dialog title={asking.what === "use" ? t("search.useTitle") : asking.what === "download" ? t("search.downloadTitle") : t("search.deleteTitle")} onClose={onClose}>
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
        {asking.what === "delete" || model.fetch_bytes === undefined ? null : (
          <p className="m-0" data-format>
            {t("server.farFetch", { size: formatBytes(model.fetch_bytes) })}
          </p>
        )}
        {asking.what !== "delete" && model.helper.slow_cpu === true ? <SlowCpu model={model} /> : null}
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button
            variant={asking.what === "delete" ? "bad" : "go"}
            disabled={choose.isPending || remove.isPending}
            onClick={() => {
              if (asking.what === "delete") remove.mutate({ model: asking.pack.id });
              else choose.mutate({ model: asking.pack.id });
              onClose();
            }}
          >
            {asking.what === "use" ? t("search.useConfirm") : asking.what === "download" ? t("search.downloadConfirm") : t("search.deleteConfirm")}
          </Button>
        </div>
      </div>
    </Dialog>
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
  // Photo workers have their own pace: paused or not is all there is to choose.
  const on = model.speed === "paused" ? "low" : model.speed;
  const said = (speed: string) => (model.workers === true && speed !== "paused" ? ([t("search.speedOn"), t("search.speedOnNote")] as const) : speedSaid(speed));
  const speeds = model.workers === true ? ["paused", on] : model.speeds;
  return (
    <>
      <Row icon={<ProcessorIcon />} label={t("search.speed")} hint={said(shown)[1]}>
        <Segmented
          label={t("search.speedChoose")}
          value={shown}
          disabled={set.isPending}
          options={speeds.map((speed) => ({ value: speed, label: said(speed)[0] }))}
          onChange={(speed) => set.mutate({ speed })}
        />
      </Row>
      {set.error ? (
        <Row>
          <ErrorText error={set.error} />
        </Row>
      ) : null}
    </>
  );
}

/** Where the helper runs: here, or on another computer paired by its address and code; the password asked again. */
function Where({ model }: { model: SearchModel }) {
  const place = usePlaceSearchHelper();
  const lack = useLack();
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
    const lacking = lack(own);
    const found = {
      ...(where === "remote" && address.trim() === "" ? { address: t("search.addressEmpty") } : {}),
      ...(where === "remote" && code.trim() === "" ? { code: t("search.codeEmpty") } : {}),
      ...(lacking !== null ? { own: lacking } : {}),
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
    <>
      <Row
        icon={<ServerIcon />}
        label={t("search.runsOn")}
        hint={remote && model.helper.address !== undefined ? t("search.pairedWith", { address: model.helper.address }) : t("search.whereLead")}
      >
        <Segmented
          label={t("search.whereChoose")}
          value={where}
          disabled={loginOff}
          options={[
            { value: "this", label: t("search.thisComputer") },
            { value: "remote", label: t("search.anotherComputer") },
          ]}
          onChange={(value) => setWhere(value === "remote" ? "remote" : "this")}
        />
      </Row>
      {loginOff ? (
        <Row>
          <NeedsLogin />
        </Row>
      ) : where === "remote" || !unchanged ? (
        <Row>
          <form onSubmit={submit} noValidate className="flex min-w-0 flex-1 flex-col gap-4 py-1 text-left">
            {where === "remote" ? (
              <>
                <Field label={t("search.address")} hint={t("search.addressHint")} error={problems.address ?? null}>
                  {(props) => (
                    <input {...props} className={inputClass} value={address} onChange={(event) => setAddress(event.target.value)} autoComplete="off" spellCheck={false} />
                  )}
                </Field>
                <Field label={t("search.code")} hint={t("search.codeHint")} error={problems.code ?? null}>
                  {(props) => <input {...props} className={inputClass} value={code} onChange={(event) => setCode(event.target.value)} autoComplete="off" spellCheck={false} />}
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
        </Row>
      ) : saved ? (
        <Row>
          <output className="block text-sm text-muted">{t("search.whereSaved")}</output>
        </Row>
      ) : null}
    </>
  );
}

/** Where the helper runs, when whoever runs the server says so in config.toml: nothing to choose. */
function Told({ address }: { address: string }) {
  return <Row icon={<ServerIcon />} label={t("search.runsOn")} hint={t("search.operatorLead", { address })} />;
}

/** Where the helper runs, when that is fixed. */
function Runs({ model }: { model: SearchModel }) {
  const address = model.helper.where === "remote" ? model.helper.address : undefined;
  return (
    <Row icon={<ServerIcon />} label={t("search.runsOn")} hint={<FixedNote />}>
      {address === undefined ? t("search.thisComputer") : <Said className="break-all">{address}</Said>}
    </Row>
  );
}

export function Search() {
  const model = useSearchModel({ enabled: useAdministrator() });
  const fixed = useFixed("search");
  const [asking, setAsking] = useState<Asking | null>(null);
  const choose = useChooseSearchModel();
  const remove = useRemoveSearchPack();
  return (
    <ConsolePage title={t("search.title")} query={model}>
      {(data) => (
        <>
          <Standing model={data} fixed={fixed} onDownload={(pack) => setAsking({ what: "download", pack })} />
          <Indexing model={data} fixed={fixed} />
          <Models model={data} fixed={fixed} ask={setAsking} error={choose.error ?? remove.error} />
          <Group title={t("search.howRuns")} foot={nobodyLooks(data) ? undefined : t(data.workers === true ? "search.speedWorkers" : "search.speedLead")}>
            <Rows>
              {nobodyLooks(data) ? null : <Speed model={data} />}
              {data.helper.operator === true ? <Told address={data.helper.address ?? ""} /> : fixed ? <Runs model={data} /> : <Where model={data} />}
            </Rows>
          </Group>
          {asking !== null ? <AskDialog asking={asking} model={data} choose={choose} remove={remove} onClose={() => setAsking(null)} /> : null}
        </>
      )}
    </ConsolePage>
  );
}
