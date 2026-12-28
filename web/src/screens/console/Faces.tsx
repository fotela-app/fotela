// A library's page, "Faces": the one switch that finds faces, and the model. Nothing else is a setting.
import { useId, useState } from "react";
import { useFaces, useSetFaces } from "../../api/queries";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog, FaceBoxIcon, Group, ProcessorIcon, progressBar, RefreshIcon, Row, Rows, Segmented, Switch } from "../../ui";
import { PhotosWait } from "./parts";

/** A model's name for a person; a model this page does not know is called what the server calls it. */
function modelName(name: string): string {
  if (name === "sface") return t("faces.modelSface");
  if (name === "edgeface") return t("faces.modelEdgeface");
  return name;
}

/** The faces of one library: on or off, and with which model. A server without faces (404) shows nothing here. */
export function FacesSetting({ slug, name }: { slug: string; name: string }) {
  const id = useId();
  const faces = useFaces(slug, { poll: true });
  const change = useSetFaces();
  // The model asked for, until the person says yes.
  const [asking, setAsking] = useState<string | null>(null);
  const state = faces.data;
  if (state === undefined) return null;
  const mine = change.variables?.slug === slug;
  // What a person should know before choosing a model: its licence, and why the server cannot use it.
  const notes = state.models.flatMap((model) => {
    const said = [model.personal_use_only === true ? t("faces.personalUseOnly") : null, model.available ? null : (model.reason ?? t("faces.unavailable"))].filter(
      (line): line is string => line !== null,
    );
    return said.length > 0 ? [{ name: model.name, text: t("faces.modelNote", { model: modelName(model.name), note: said.join(" ") }) }] : [];
  });
  const running = state.progress.running;
  const known = state.models.some((model) => model.name === state.model);
  const options = [
    // A model recorded for the library that this server does not offer is shown as itself, not as another.
    ...(known ? [] : [{ value: state.model, label: state.model, disabled: true }]),
    ...state.models.map((model) => ({ value: model.name, label: modelName(model.name), disabled: !model.available })),
  ];
  return (
    <>
      <Group title={t("faces.consoleTitle")}>
        <Rows>
          <Row icon={<FaceBoxIcon />} label={t("faces.consoleFind")} hint={state.enabled ? t("faces.consoleOffNote") : t("faces.consoleFindHint")}>
            <Switch
              label={t("faces.consoleFindNamed", { name })}
              checked={state.enabled}
              disabled={change.isPending}
              onChange={(enabled) => change.mutate({ slug, enabled })}
            />
          </Row>
          {state.enabled && running ? (
            <Row icon={<RefreshIcon />}>
              <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                <p data-format className="text-sm">
                  {t("faces.finding", { done: state.progress.done, total: state.progress.total })}
                </p>
                <progress
                  max={Math.max(state.progress.total, 1)}
                  value={Math.min(state.progress.done, state.progress.total)}
                  className={`${progressBar} w-full`}
                  aria-label={t("faces.finding", { done: state.progress.done, total: state.progress.total })}
                />
                {state.waiting !== undefined ? (
                  <p data-format className="text-xs text-muted">
                    <PhotosWait why={state.waiting} />
                  </p>
                ) : null}
              </div>
            </Row>
          ) : null}
          <Row
            icon={<ProcessorIcon />}
            label={t("faces.consoleModel")}
            hint={
              notes.length > 0
                ? notes.map((note) => (
                    <span key={note.name} id={`${id}-${note.name}`} className="block">
                      {note.text}
                    </span>
                  ))
                : undefined
            }
          >
            <Segmented
              label={t("faces.consoleModelNamed", { name })}
              describedBy={notes.length > 0 ? notes.map((note) => `${id}-${note.name}`).join(" ") : undefined}
              value={state.model} options={options} disabled={change.isPending} onChange={(model) => setAsking(model)} />
          </Row>
          {mine && change.error ? (
            <Row>
              <ErrorText error={change.error} />
            </Row>
          ) : null}
        </Rows>
      </Group>
      {asking !== null ? (
        <Dialog title={t("faces.modelChangeTitle", { model: modelName(asking) })} onClose={() => setAsking(null)}>
          <div className="mt-4 flex flex-col gap-4">
            <p className="m-0">{state.enabled ? t("faces.modelChangeAsk", { name }) : t("faces.modelChangeAskOff", { name })}</p>
            <p className="m-0">{t("faces.modelChangeKept")}</p>
            {state.fetch_bytes === undefined || !state.enabled ? null : (
              <p className="m-0" data-format>
                {t("server.farFetch", { size: formatBytes(state.fetch_bytes) })}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <Button onClick={() => setAsking(null)}>{t("common.cancel")}</Button>
              <Button
                variant="go"
                disabled={change.isPending}
                onClick={() => {
                  change.mutate({ slug, model: asking });
                  setAsking(null);
                }}
              >
                {state.enabled ? t("faces.modelChangeAgain") : t("faces.modelChange")}
              </Button>
            </div>
          </div>
        </Dialog>
      ) : null}
    </>
  );
}
