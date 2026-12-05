// Settings → Libraries, per library: the one switch that finds faces, and the model. Nothing else is a setting.
import { useId, useState } from "react";
import { useFaces, useSetFaces } from "../../api/queries";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog, inputClass } from "../../ui";
import { Finding } from "../People";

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
  return (
    <div className="flex min-w-0 flex-col gap-3 border-t border-line pt-3">
      <h3 className="m-0 font-semibold">{t("faces.consoleTitle")}</h3>
      <div className="flex flex-col gap-1">
        <label className="flex min-h-11 items-center gap-3">
          <input
            type="checkbox"
            checked={state.enabled}
            disabled={change.isPending}
            aria-label={t("faces.consoleFindNamed", { name })}
            onChange={(event) => change.mutate({ slug, enabled: event.target.checked })}
            className="size-5 flex-none"
          />
          <span>{t("faces.consoleFind")}</span>
        </label>
        <p className="text-sm text-muted">{state.enabled ? t("faces.consoleOffNote") : t("faces.consoleFindHint")}</p>
      </div>
      {state.enabled ? <Finding state={state} /> : null}
      <div className="flex min-w-0 flex-col gap-1.5">
        <label htmlFor={`${id}-model`} className="font-semibold">
          {t("faces.consoleModel")}
        </label>
        <select
          id={`${id}-model`}
          value={state.model}
          disabled={change.isPending}
          aria-describedby={notes.length > 0 ? notes.map((note) => `${id}-${note.name}`).join(" ") : undefined}
          onChange={(event) => setAsking(event.target.value)}
          className={inputClass}
        >
          {/* A model recorded for the library that this server does not offer is shown as itself, not as another. */}
          {state.models.some((model) => model.name === state.model) ? null : (
            <option value={state.model} disabled translate="no">
              {state.model}
            </option>
          )}
          {state.models.map((model) => (
            <option key={model.name} value={model.name} disabled={!model.available} translate={modelName(model.name) === model.name ? "no" : undefined}>
              {modelName(model.name)}
            </option>
          ))}
        </select>
        {notes.map((note) => (
          <p key={note.name} id={`${id}-${note.name}`} className="text-sm text-muted">
            {note.text}
          </p>
        ))}
      </div>
      {mine ? <ErrorText error={change.error} /> : null}
      {asking !== null ? (
        <Dialog title={t("faces.modelChangeTitle")} onClose={() => setAsking(null)}>
          <div className="mt-4 flex flex-col gap-4">
            <p className="m-0">{t("faces.modelChangeAsk", { model: modelName(asking) })}</p>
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
                {t("faces.modelChange")}
              </Button>
            </div>
          </div>
        </Dialog>
      ) : null}
    </div>
  );
}
