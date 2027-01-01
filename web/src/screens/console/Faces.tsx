// A library's page, "Faces": the one switch that finds faces, and which model the server uses.
import { useFaces, useSetFaces } from "../../api/queries";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { RowLink } from "../../shell/RowLink";
import { FaceBoxIcon, Group, ProcessorIcon, progressBar, RefreshIcon, Row, Rows, Switch } from "../../ui";
import { PhotosWait } from "./parts";

/** A model's name for a person; a model this page does not know is called what the server calls it. */
export function modelName(name: string): string {
  if (name === "sface") return t("faces.modelSface");
  if (name === "edgeface") return t("faces.modelEdgeface");
  return name;
}

/** The faces of one library: on or off. A server without faces (404) shows nothing here. */
export function FacesSetting({ slug, name }: { slug: string; name: string }) {
  const faces = useFaces(slug, { poll: true });
  const change = useSetFaces();
  const state = faces.data;
  if (state === undefined) return null;
  const mine = change.variables?.slug === slug;
  const running = state.progress.running;
  const model = state.models.find((one) => one.name === state.model);
  return (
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
        {/* The model is the server's: chosen for every library on its own page. */}
        <RowLink
          link={{ to: "/admin/$section", params: { section: "faces" }, search: true }}
          icon={<ProcessorIcon />}
          label={t("faces.consoleModel")}
          hint={model?.available === true ? undefined : (model?.reason ?? t("faces.unavailable"))}
        >
          {modelName(state.model)}
        </RowLink>
        {mine && change.error ? (
          <Row>
            <ErrorText error={change.error} />
          </Row>
        ) : null}
      </Rows>
    </Group>
  );
}
