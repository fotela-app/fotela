// Administration → Place names: whether they are on, the download that turns them on, how many
// photos are left, newer borders, and turning them off; and the same of landmarks, a second file
// that place names can have.
import { Fragment, useState } from "react";
import { useCancelLandmarks, useCancelPlaces, usePlaces, useTurnOffLandmarks, useTurnOffPlaces, useTurnOnLandmarks, useTurnOnPlaces } from "../../api/queries";
import type { LandmarksState, PlacesState } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AlertIcon, Button, Dialog, DownloadIcon, Group, PinIcon, progressBar, Row, Rows, StatusCard, type Tone } from "../../ui";
import { ConsolePage, FixedNote, Said, useFixed } from "./parts";

/** Whose the borders are, and their licence (opened by the person, never fetched). */
const OSM_COPYRIGHT = "https://www.openstreetmap.org/copyright";
const OVERTURE = "https://overturemaps.org";
/** The release a landmark file comes from: the notices of its sources are beside it there. */
const releaseOf = (id: string) => `https://github.com/fotela-app/fotela/releases/tag/${id}`;

type Change = ReturnType<typeof useTurnOnPlaces>;

/** Whether they are on, first, and how many photos are left; while off, what turning them on downloads. */
function Standing({ places, fixed, turnOn }: { places: PlacesState; fixed: boolean; turnOn: Change }) {
  const on = places.on && places.damaged === undefined;
  const downloading = places.download !== undefined;
  const { waiting } = places;
  const tone: Tone = places.damaged !== undefined ? "attention" : downloading || (on && (waiting ?? 0) > 0) ? "busy" : on ? "ok" : "neutral";
  return (
    <StatusCard
      tone={tone}
      icon={<PinIcon size={24} />}
      title={on ? t("places.onTitle") : t("places.offTitle")}
      detail={
        places.damaged !== undefined ? (
          <>
            {t("places.damaged")} <Said>{places.damaged}</Said>
          </>
        ) : on ? (
          waiting === undefined ? undefined : (
            <span data-format>{waiting > 0 ? t("places.waiting", { count: waiting }) : t("places.allDone")}</span>
          )
        ) : downloading ? undefined : (
          <span data-format>{t("places.offDetail", { download: formatBytes(places.offered.download), size: formatBytes(places.offered.size) })}</span>
        )
      }
      action={
        places.on || downloading || fixed ? undefined : (
          <Button variant="go" disabled={turnOn.isPending} onClick={() => turnOn.mutate()}>
            {places.failed !== undefined ? t("common.tryAgain") : places.damaged !== undefined ? t("places.downloadAgain") : t("places.turnOn")}
          </Button>
        )
      }
    >
      {places.removing ? <p className="text-sm">{t("places.removing")}</p> : null}
    </StatusCard>
  );
}

/** A download under way: how far it has come, and Cancel. */
function Downloading({ download, fixed, cancel }: { download: NonNullable<PlacesState["download"]>; fixed: boolean; cancel: Change }) {
  const said = t("places.downloading", { done: formatBytes(download.done), total: formatBytes(download.total) });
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
        <Button disabled={cancel.isPending} onClick={() => cancel.mutate()}>
          {t("common.cancel")}
        </Button>
      )}
    </Row>
  );
}

/** Why the last download failed. */
function Failed({ why }: { why: string }) {
  return (
    <Row icon={<AlertIcon />} tone="attention">
      <p className="min-w-0 break-words text-sm">
        <Said>{why}</Said>
      </p>
    </Row>
  );
}

/** The file in use, with Turn off; newer borders, a download under way, and why the last one failed. */
function File({ places, fixed, turnOn, ask }: { places: PlacesState; fixed: boolean; turnOn: Change; ask: () => void }) {
  const cancel = useCancelPlaces();
  const { file, download, failed } = places;
  const update = places.update && download === undefined;
  if (file === undefined && download === undefined && failed === undefined) return null;
  return (
    <Rows>
      {file === undefined ? null : (
        <Row
          icon={<PinIcon />}
          label={<span data-format>{t("places.borders", { release: file.release })}</span>}
          hint={<span data-format>{t("places.onDisk", { size: formatBytes(file.size) })}</span>}
        >
          {fixed ? null : <Button onClick={ask}>{t("places.turnOff")}</Button>}
        </Row>
      )}
      {update ? (
        <Row icon={<DownloadIcon />} label={<span data-format>{t("places.newer", { download: formatBytes(places.offered.download) })}</span>}>
          {fixed ? null : (
            <Button variant="go" disabled={turnOn.isPending} onClick={() => turnOn.mutate()}>
              {failed !== undefined ? t("common.tryAgain") : t("places.update")}
            </Button>
          )}
        </Row>
      ) : null}
      {download === undefined ? null : <Downloading download={download} fixed={fixed} cancel={cancel} />}
      {failed === undefined || download !== undefined ? null : <Failed why={failed} />}
    </Rows>
  );
}

/** Landmarks, while place names are on: what turning them on downloads, or the file in use, and what there is to say of it. */
function Landmarks({ landmarks, fixed }: { landmarks: LandmarksState; fixed: boolean }) {
  const turnOn = useTurnOnLandmarks();
  const turnOff = useTurnOffLandmarks();
  const cancel = useCancelLandmarks();
  const [asking, setAsking] = useState(false);
  const { file, download, failed, damaged, offered, waiting = 0 } = landmarks;
  const fetchIt = (words: string) =>
    fixed ? null : (
      <Button variant="go" disabled={turnOn.isPending} onClick={() => turnOn.mutate()}>
        {failed !== undefined ? t("common.tryAgain") : words}
      </Button>
    );
  return (
    <Group title={t("places.landmarks")} foot={t("places.landmarksFoot")}>
      <Rows>
        {file === undefined ? null : (
          <Row
            icon={<PinIcon />}
            label={<span data-format>{t("places.landmarksFile", { release: file.release })}</span>}
            hint={
              <span data-format>
                {waiting > 0 ? t("places.landmarksWaiting", { size: formatBytes(file.size), count: waiting }) : t("places.onDisk", { size: formatBytes(file.size) })}
              </span>
            }
          >
            {fixed ? null : <Button onClick={() => setAsking(true)}>{t("places.turnOff")}</Button>}
          </Row>
        )}
        {damaged === undefined || download !== undefined ? null : (
          <Row icon={<AlertIcon />} tone="attention">
            <p className="min-w-0 break-words text-sm">
              {t("places.landmarksDamaged")} <Said>{damaged}</Said>
            </p>
          </Row>
        )}
        {file !== undefined || download !== undefined ? null : (
          <Row
            icon={<DownloadIcon />}
            label={t("places.landmarksOffer")}
            hint={<span data-format>{t("places.landmarksOffDetail", { download: formatBytes(offered.download), size: formatBytes(offered.size) })}</span>}
          >
            {fetchIt(damaged !== undefined ? t("places.downloadAgain") : t("places.turnOn"))}
          </Row>
        )}
        {file !== undefined && landmarks.update && download === undefined ? (
          <Row icon={<DownloadIcon />} label={<span data-format>{t("places.landmarksNewer", { download: formatBytes(offered.download) })}</span>}>
            {fetchIt(t("places.update"))}
          </Row>
        ) : null}
        {download === undefined ? null : <Downloading download={download} fixed={fixed} cancel={cancel} />}
        {failed === undefined || download !== undefined ? null : <Failed why={failed} />}
      </Rows>
      {landmarks.removing ? <p className="px-1 text-sm">{t("places.removing")}</p> : null}
      <ErrorText error={turnOn.error} />
      <ErrorText error={turnOff.error} />
      {asking && file !== undefined ? (
        <AskDialog
          title={t("places.landmarksOffTitle")}
          ask={t("places.landmarksOffAsk", { size: formatBytes(file.size) })}
          turnOff={turnOff}
          onClose={() => setAsking(false)}
        />
      ) : null}
    </Group>
  );
}

/** Whose work the borders are, and the landmarks with the id of their file, with the names as links. */
function Credit({ landmarks }: { landmarks: string | undefined }) {
  const links = [
    { href: OSM_COPYRIGHT, name: t("places.creditOsm") },
    { href: OVERTURE, name: t("places.creditOverture") },
    ...(landmarks === undefined ? [] : [{ href: releaseOf(landmarks), name: t("places.creditNotices") }]),
  ];
  // The sentence is one in the catalogue: the links go where its names would.
  const names = { osm: "\0", overture: "\0" };
  const parts = (landmarks === undefined ? t("places.credit", names) : t("places.creditBoth", { ...names, notices: "\0" })).split("\0");
  return (
    <p className="px-1 text-xs text-muted">
      {parts.map((part, index) => {
        const link = links[index];
        return (
          <Fragment key={index}>
            {part}
            {link === undefined ? null : (
              <a href={link.href} target="_blank" rel="noreferrer" className="text-accent underline">
                {link.name}
              </a>
            )}
          </Fragment>
        );
      })}
    </p>
  );
}

/** Asked before a file and its names are deleted. */
function AskDialog({ title, ask, turnOff, onClose }: { title: string; ask: string; turnOff: Change; onClose: () => void }) {
  return (
    <Dialog title={title} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        <p className="m-0" data-format>
          {ask}
        </p>
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button
            variant="bad"
            disabled={turnOff.isPending}
            onClick={() => {
              turnOff.mutate();
              onClose();
            }}
          >
            {t("places.turnOff")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

/** What turning place names off deletes: the borders, and the landmarks where they are there. */
function whatGoes(borders: number, landmarks: number | undefined): string {
  return landmarks === undefined ? t("places.turnOffAsk", { size: formatBytes(borders) }) : t("places.turnOffBothAsk", { size: formatBytes(borders + landmarks) });
}

export function Places() {
  const places = usePlaces({ enabled: useAdministrator() });
  const fixed = useFixed("places");
  const [asking, setAsking] = useState(false);
  const turnOn = useTurnOnPlaces();
  const turnOff = useTurnOffPlaces();
  return (
    <ConsolePage title={t("places.title")} lead={t("places.lead")} query={places}>
      {(data) => (
        <>
          <Standing places={data} fixed={fixed} turnOn={turnOn} />
          <File places={data} fixed={fixed} turnOn={turnOn} ask={() => setAsking(true)} />
          <ErrorText error={turnOn.error} />
          <ErrorText error={turnOff.error} />
          {data.on ? <Landmarks landmarks={data.landmarks} fixed={fixed} /> : null}
          {data.on || data.download !== undefined ? <Credit landmarks={data.landmarks.file?.id} /> : null}
          {fixed ? <FixedNote /> : null}
          {asking && data.file !== undefined ? (
            <AskDialog title={t("places.turnOffTitle")} ask={whatGoes(data.file.size, data.landmarks.file?.size)} turnOff={turnOff} onClose={() => setAsking(false)} />
          ) : null}
        </>
      )}
    </ConsolePage>
  );
}
