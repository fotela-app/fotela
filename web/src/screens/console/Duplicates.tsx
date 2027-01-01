// Administration → Duplicates: whether they are looked for, how fast, whether in external
// libraries too, and how each library stands.
import { Link } from "@tanstack/react-router";
import { useId } from "react";
import { useSetSimilar, useSimilarSettings } from "../../api/queries";
import type { SimilarSettings } from "../../api/shapes";
import { formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { StateLine } from "../../similar/StateLine";
import { Group, NextIcon, Row, rowLook, Rows, Segmented, Switch } from "../../ui";
import { ConsolePage } from "./parts";

type SetSimilar = ReturnType<typeof useSetSimilar>;

const LINK = "flex min-h-11 rail:pointer-fine:min-h-7 items-center text-accent underline";

/** The speed with what the chosen one means under it, and external libraries where there is one. */
function Speed({ settings, set }: { settings: SimilarSettings; set: SetSimilar }) {
  const meansId = useId();
  const speeds = [
    { value: "paused", label: t("similar.speedPaused"), means: t("similar.pausedMeans") },
    { value: "low", label: t("similar.speedLow"), means: t("similar.lowMeans") },
    { value: "normal", label: t("similar.speedNormal"), means: t("similar.normalMeans") },
    { value: "full", label: t("similar.speedFull"), means: t("similar.fullMeans") },
  ];
  return (
    <Group
      label={t("similar.speed")}
      foot={
        <>
          <span id={meansId}>{speeds.find((one) => one.value === settings.speed)?.means}</span> {t("similar.needsSearch")}
        </>
      }
    >
      <Rows>
        <Row label={t("similar.speed")}>
          <Segmented label={t("similar.speed")} describedBy={meansId} value={settings.speed} options={speeds} onChange={(speed) => set.mutate({ speed })} />
        </Row>
        {settings.has_external ? (
          <Row label={t("similar.external")} hint={t("similar.externalHint")}>
            <Switch label={t("similar.external")} checked={settings.external} onChange={(external) => set.mutate({ external })} />
          </Row>
        ) : null}
      </Rows>
    </Group>
  );
}

/** One library: its groups, how far the looking is, and what was kept. */
function LibraryBox({ library }: { library: SimilarSettings["libraries"][number] }) {
  const { slug, name, external, state } = library;
  const copies = state.found?.copies ?? 0;
  const shots = state.found?.shots ?? 0;
  return (
    <Rows label={name}>
      <Row head label={<span translate="no">{name}</span>} hint={external ? t("similar.externalLibrary") : undefined}>
        {copies === 0 ? null : (
          <Link to="/duplicates/$slug" params={{ slug }} className={LINK} data-format>
            {t("similar.foundCopies", { count: copies })}
          </Link>
        )}
        {shots === 0 ? null : (
          <Link to="/duplicates/$slug" params={{ slug }} search={{ list: "shots" }} className={LINK} data-format>
            {t("similar.foundShots", { count: shots })}
          </Link>
        )}
      </Row>
      <div className="px-3.5">
        <StateLine state={state} />
      </div>
      {state.kept === 0 ? null : (
        <Link to="/duplicates/$slug/kept" params={{ slug }} className={rowLook}>
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span>{t("similar.keptGroups")}</span>
            <span className="text-xs text-muted">{t("similar.keptHint")}</span>
          </span>
          <span className="text-muted" data-format>
            {formatNumber(state.kept)}
          </span>
          <span className="flex flex-none text-muted">
            <NextIcon size={14} />
          </span>
        </Link>
      )}
    </Rows>
  );
}

export function Duplicates() {
  const similar = useSimilarSettings({ follow: true, enabled: useAdministrator() });
  const set = useSetSimilar();
  return (
    <ConsolePage title={t("similar.title")} lead={t("similar.adminLead")} query={similar}>
      {(data) => {
        // A change shows at once; when it is refused, what the server says shows again.
        const shown = { ...data, ...(set.isPending ? set.variables : {}) };
        return (
          <>
            <Rows>
              <Row label={t("similar.yes")} hint={t("similar.onHint")}>
                <Switch label={t("similar.yes")} checked={shown.on} onChange={(on) => set.mutate({ on })} />
              </Row>
            </Rows>
            <ErrorText error={set.error} />
            {shown.on ? (
              <>
                <Speed settings={shown} set={set} />
                <Group title={t("similar.libraries")}>
                  <div className="flex min-w-0 flex-col gap-3">
                    {data.libraries.map((library) => (
                      <LibraryBox key={library.slug} library={library} />
                    ))}
                  </div>
                </Group>
              </>
            ) : (
              <p className="px-1 text-xs text-muted">{t("similar.offKeeps")}</p>
            )}
          </>
        );
      }}
    </ConsolePage>
  );
}
