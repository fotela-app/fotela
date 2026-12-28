// /admin/imports/last: one import from another service, from looking through the export to its report.
import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { type MovingStart, useLibraries, useMoving, useStartMoving, useStopMoving } from "../../api/queries";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { BackLink } from "../../shell/RowLink";
import { useAdministrator } from "../../shell/SettingsFrame";
import { DownloadIcon, goLink, StatusCard } from "../../ui";
import { ChooseDialog, Ended, Job, Underway } from "./Moving";
import { ConsolePage, useLoginOff } from "./parts";

export function LastImport() {
  const administrator = useAdministrator();
  const loginOff = useLoginOff();
  const navigate = useNavigate();
  const moving = useMoving({ enabled: administrator });
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  const start = useStartMoving();
  const stop = useStopMoving();
  const [choosing, setChoosing] = useState<string | null>(null);
  const choose = (source: string) => {
    start.reset();
    stop.reset();
    setChoosing(source);
  };
  const again = (body: MovingStart) => {
    stop.reset();
    start.mutate(body);
  };
  const error = start.error ?? stop.error;
  const refusal = error === null ? null : <ErrorText error={error} />;
  // The title says which step it is at; of a move that ended without a report, which one was asked for.
  const running = moving.data?.running;
  const applies = running?.apply ?? moving.data?.last?.apply ?? true;
  const title = !applies ? t("moving.pageLooking") : running !== undefined ? t("moving.pageImporting") : t("moving.pageLast");
  const imports = { to: "/admin/$section", params: { section: "imports" }, search: (search: Record<string, unknown>) => search } as const;
  return (
    <ConsolePage title={title} query={moving} back={<BackLink link={imports} label={t("watched.pageTitle")} />}>
      {(state) => {
        const service = (id: string) => state.sources.find((one) => one.id === id)?.service ?? id;
        const named = (slug: string) => libraries.find((one) => one.slug === slug)?.name ?? slug;
        const { running, last } = state;
        const shown = running ?? last;
        return (
          <>
            {running !== undefined ? (
              <Underway
                running={running}
                service={service(running.source)}
                now={moving.dataUpdatedAt}
                stopping={stop.isPending}
                onStop={() => {
                  start.reset();
                  stop.mutate();
                }}
                refusal={refusal}
              />
            ) : last !== undefined ? (
              <Ended
                last={last}
                loginOff={loginOff}
                busy={start.isPending}
                refusal={refusal}
                onAgain={(apply) => again({ source: last.source, folder: last.folder, library: last.library, apply })}
                onChoose={() => choose(last.source)}
                onNotNow={() => void navigate(imports)}
              />
            ) : (
              <StatusCard
                tone="neutral"
                icon={<DownloadIcon size={24} />}
                title={t("moving.none")}
                action={
                  <Link {...imports} className={goLink}>
                    {t("watched.pageTitle")}
                  </Link>
                }
              />
            )}
            {shown === undefined ? null : <Job service={service(shown.source)} folder={shown.folder} library={named(shown.library)} />}
            {choosing !== null ? <ChooseDialog source={choosing} service={service(choosing)} last={last} onClose={() => setChoosing(null)} /> : null}
          </>
        );
      }}
    </ConsolePage>
  );
}
