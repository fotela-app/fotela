// Administration → Faces: the one face model of the server, what each model is, the download of one that does not come
// with fotela, its deletion, and how far each library is.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useCancelFaceModelDownload, useChooseFaceModel, useFaceModels, useRemoveFaceModel } from "../../api/queries";
import type { FaceModel, FaceModels as State } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { RowLink } from "../../shell/RowLink";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AlertIcon, Button, Dialog, DownloadIcon, FaceBoxIcon, Group, PackageIcon, PhotosIcon, Pill, progressBar, Row, Rows, StatusCard, type Tone } from "../../ui";
import { modelName } from "./Faces";
import { ConsolePage, FixedNote, Said, useFixed } from "./parts";

type Asking = { what: "use" | "download" | "delete"; model: FaceModel };
type Ask = (asking: Asking) => void;

/** Which model finds faces, in how many libraries, and how many photos are left; or what is wrong with the choice. */
function Standing({ state, fixed, ask }: { state: State; fixed: boolean; ask: Ask }) {
  const on = state.libraries.filter((one) => one.enabled);
  const model = state.models.find((one) => one.name === state.model);
  const left = on.reduce((sum, one) => sum + Math.max(one.progress.total - one.progress.done, 0), 0);
  const running = on.some((one) => one.progress.running);
  const differ = state.model === undefined;
  const missing = !differ && model?.available !== true && state.download === undefined && !state.checking;
  const tone: Tone = differ || missing ? "attention" : running || state.checking || state.download !== undefined ? "busy" : on.length > 0 ? "ok" : "neutral";
  return (
    <StatusCard
      tone={tone}
      icon={<FaceBoxIcon size={24} />}
      title={differ ? t("faces.modelsDiffer") : t(missing ? "faces.modelMissing" : "faces.modelInUse", { model: modelName(state.model ?? "") })}
      detail={
        differ ? (
          t("faces.modelsDifferNote")
        ) : missing ? (
          <>
            {model?.reason === undefined ? null : <Said>{model.reason}</Said>} {t("faces.modelMissingNote")}
          </>
        ) : (
          <span data-format>
            {on.length === 0 ? t("faces.onNowhere") : t("faces.onIn", { on: on.length, total: state.libraries.length })}
            {on.length === 0 || state.checking ? null : <> {running ? (left > 0 ? t("faces.photosLeft", { count: left }) : t("faces.working")) : t("faces.photosDone")}</>}
          </span>
        )
      }
      action={
        missing && !fixed && model?.offer !== undefined ? (
          <Button variant="go" onClick={() => ask({ what: "download", model })}>
            {t("faces.downloadAgain")}
          </Button>
        ) : undefined
      }
    />
  );
}

/** A download under way: how far it has come, and Cancel. */
function Downloading({ download, fixed }: { download: NonNullable<State["download"]>; fixed: boolean }) {
  const cancel = useCancelFaceModelDownload();
  const said = download.checking ? t("faces.modelChecking") : t("faces.downloading", { done: formatBytes(download.done), total: formatBytes(download.total) });
  return (
    <Row icon={<DownloadIcon />}>
      <div className="flex min-w-0 flex-[1_1_14rem] flex-col gap-1.5">
        <progress aria-label={said} className={`${progressBar} w-full`} value={Math.min(download.done, download.total)} max={Math.max(download.total, 1)} />
        <p className="text-xs text-muted" data-format>
          {said}
        </p>
        <ErrorText error={cancel.error} />
      </div>
      {fixed ? null : (
        <Button disabled={cancel.isPending} onClick={() => cancel.mutate({})}>
          {t("common.cancel")}
        </Button>
      )}
    </Row>
  );
}

/** One model: its name and state, its licence and size, and what may be done with it. */
function Model({ model, state, fixed, ask }: { model: FaceModel; state: State; fixed: boolean; ask: Ask }) {
  const name = modelName(model.name);
  const inUse = state.model === model.name;
  const downloading = state.download?.model === model.name ? state.download : undefined;
  const failed = state.failed?.model === model.name ? state.failed.reason : undefined;
  const busy = state.download !== undefined;
  const here = model.ships === true || model.downloaded !== undefined;
  const pill: [string, Tone] | undefined = model.available
    ? inUse
      ? [t("faces.inUse"), "ok"]
      : undefined
    : inUse
      ? [t("faces.chosenMissing"), "attention"]
      : here || state.workers
        ? [t("faces.cannotBeUsed"), "attention"]
        : [t("faces.notDownloaded"), "neutral"];
  return (
    <li>
      <Row
        head
        icon={
          <span className={`flex size-10 items-center justify-center rounded-lg ${inUse && model.available ? "bg-tint text-tint-ink" : "bg-field text-muted"}`}>
            <PackageIcon size={22} />
          </span>
        }
        label={
          <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
            {name}
            {pill === undefined ? null : <Pill tone={pill[1]}>{pill[0]}</Pill>}
          </span>
        }
        hint={
          <span className="mt-1 flex flex-col gap-1">
            {model.personal_use_only === true ? <span>{t("faces.personalUseOnly")}</span> : null}
            <span data-format>
              {t("faces.licence")} <Said>{model.licence}</Said>
              {model.downloaded !== undefined ? <> · {t("faces.onDisk", { size: formatBytes(model.downloaded) })}</> : model.ships === true ? <> · {t("faces.comesWith")}</> : null}
            </span>
            {model.reason !== undefined && (here || state.workers) ? <Said>{model.reason}</Said> : null}
          </span>
        }
      >
        {model.available && !inUse && !fixed ? (
          <Button aria-label={t("faces.useNamed", { model: name })} disabled={busy} onClick={() => ask({ what: "use", model })}>
            {t("faces.use")}
          </Button>
        ) : null}
        {model.removable === true && !fixed ? (
          <Button variant="bare" className="text-danger" aria-label={t("faces.deleteNamed", { model: name })} disabled={busy} onClick={() => ask({ what: "delete", model })}>
            {t("faces.delete")}
          </Button>
        ) : null}
        {/* The chosen one that is missing is offered in the status card. */}
        {model.offer === undefined || inUse || busy || fixed ? null : (
          <Button variant="go" aria-label={t("faces.downloadNamed", { model: name, size: formatBytes(model.offer.download) })} onClick={() => ask({ what: "download", model })}>
            {t("faces.download", { size: formatBytes(model.offer.download) })}
          </Button>
        )}
      </Row>
      {downloading === undefined ? null : <Downloading download={downloading} fixed={fixed} />}
      {failed === undefined || downloading !== undefined ? null : (
        <Row icon={<AlertIcon />} tone="attention">
          <p className="min-w-0 break-words text-sm">
            {t("faces.downloadFailed")} <Said>{failed}</Said>
          </p>
        </Row>
      )}
    </li>
  );
}

/** Each library, with its switch's state and how far it is, leading to its own page. */
function Libraries({ state }: { state: State }) {
  const differ = state.model === undefined;
  return (
    <Group title={t("shell.libraries")} foot={t("faces.librariesFoot")}>
      <Rows list>
        {state.libraries.map((one) => (
          <li key={one.slug}>
            <RowLink
              link={{ to: "/admin/libraries/$library", params: { library: one.slug }, search: true }}
              icon={<PhotosIcon />}
              label={one.name}
              hint={
                one.enabled && one.progress.running && one.progress.total > 0 ? (
                  <span data-format>{t("faces.finding", { done: one.progress.done, total: one.progress.total })}</span>
                ) : differ && one.enabled ? (
                  modelName(one.model)
                ) : undefined
              }
            >
              {one.enabled ? t("faces.on") : t("faces.off")}
            </RowLink>
          </li>
        ))}
      </Rows>
    </Group>
  );
}

/** Asked before a model is downloaded, used or deleted. */
function AskDialog({ asking, state, choose, remove, onClose }: { asking: Asking; state: State; choose: ReturnType<typeof useChooseFaceModel>; remove: ReturnType<typeof useRemoveFaceModel>; onClose: () => void }) {
  const { what, model } = asking;
  const name = modelName(model.name);
  const on = state.libraries.some((one) => one.enabled);
  return (
    <Dialog
      title={what === "download" ? t("faces.downloadTitle", { model: name }) : what === "use" ? t("faces.modelChangeTitle", { model: name }) : t("faces.deleteTitle", { model: name })}
      onClose={onClose}
    >
      <div className="mt-4 flex flex-col gap-4">
        {what === "delete" ? (
          <p className="m-0" data-format>
            {t("faces.deleteAsk", { size: formatBytes(model.downloaded ?? 0) })}
          </p>
        ) : (
          <>
            {what === "download" && model.offer !== undefined ? (
              <p className="m-0" data-format>
                {t("faces.downloadAsk", { download: formatBytes(model.offer.download), size: formatBytes(model.offer.size) })}
              </p>
            ) : null}
            {model.personal_use_only === true ? <p className="m-0 font-semibold">{t("faces.personalUseOnly")}</p> : null}
            <p className="m-0">{on ? t("faces.modelChangeAsk") : t("faces.modelChangeAskOff")}</p>
            <p className="m-0">{t("faces.modelChangeKept")}</p>
            {state.fetch_bytes === undefined ? null : (
              <p className="m-0" data-format>
                {t("server.farFetch", { size: formatBytes(state.fetch_bytes) })}
              </p>
            )}
          </>
        )}
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button
            variant={what === "delete" ? "bad" : "go"}
            disabled={choose.isPending || remove.isPending}
            onClick={() => {
              if (what === "delete") remove.mutate({ model: model.name });
              else choose.mutate({ model: model.name });
              onClose();
            }}
          >
            {what === "download" ? t("faces.downloadConfirm") : what === "delete" ? t("faces.delete") : t("faces.modelChange")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

export function FaceModels() {
  const models = useFaceModels({ enabled: useAdministrator() });
  const fixed = useFixed("faces");
  const choose = useChooseFaceModel();
  const remove = useRemoveFaceModel();
  const [asking, setAsking] = useState<Asking | null>(null);
  // A download that ended may have changed every library's model.
  const client = useQueryClient();
  const downloading = models.data?.download !== undefined;
  const was = useRef(downloading);
  useEffect(() => {
    if (was.current && !downloading) void client.invalidateQueries({ queryKey: ["faces"] });
    was.current = downloading;
  }, [client, downloading]);
  return (
    <ConsolePage title={t("faces.consoleTitle")} lead={t("faces.modelsLead")} query={models}>
      {(state) => (
        <>
          <Standing state={state} fixed={fixed} ask={setAsking} />
          <ErrorText error={choose.error} />
          <ErrorText error={remove.error} />
          <Group title={t("faces.models")} foot={state.workers ? t("faces.modelsWorkers") : undefined}>
            <Rows list>
              {state.models.map((model) => (
                <Model key={model.name} model={model} state={state} fixed={fixed} ask={setAsking} />
              ))}
            </Rows>
          </Group>
          <Libraries state={state} />
          {fixed ? <FixedNote /> : null}
          {asking === null ? null : <AskDialog asking={asking} state={state} choose={choose} remove={remove} onClose={() => setAsking(null)} />}
        </>
      )}
    </ConsolePage>
  );
}
