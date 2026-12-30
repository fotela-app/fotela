// The list of the wizard's photos step: every way to bring photos in, at once, and what each has started.
import { Link, useNavigate } from "@tanstack/react-router";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useDevices, useMoving, useWatch } from "../../api/queries";
import type { Library, MigrateState } from "../../api/shapes";
import { formatNumber, t } from "../../i18n";
import { setPhotosLater } from "../../shell/later";
import { AlertIcon, Button, CheckIcon, FolderIcon, NextIcon, PhoneIcon, PhotosIcon, progressBar, rowLook, Rows, UploadIcon } from "../../ui";
import { useUploadPicker } from "../../upload/UploadButton";
import { Said, useFixed } from "../console/parts";
import { MARK, Sentence } from "../devices/AddPhone";
import { onPhone } from "./PhoneWay";

/** The one source there is a text of its own for. */
const TAKEOUT = "takeout";

/** A step's heading, which takes the focus when the step appears, so that it is announced; and what it says. */
export function Heading({ title, lead, over }: { title: string; lead?: string; over?: string | undefined }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return (
    <div className="flex flex-col gap-1.5 text-center">
      {over === undefined ? null : <p className="text-sm text-muted">{over}</p>}
      <h1 ref={heading} tabIndex={-1} className="outline-none">
        {title}
      </h1>
      {lead === undefined ? null : <p className="text-muted">{lead}</p>}
    </div>
  );
}

/** What a row of a way shows: its icon, or a check once it has started or an alert when it failed, its title (`own`: a service's own name) and the line under it. */
function WayBody({ icon, title, own = false, line, started = false, failed = false }: { icon: ReactNode; title: string; own?: boolean; line?: ReactNode; started?: boolean; failed?: boolean }) {
  return (
    <>
      <span className={`flex flex-none ${failed ? "text-danger" : started ? "text-good" : "text-accent"}`}>{failed ? <AlertIcon /> : started ? <CheckIcon /> : icon}</span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span {...(own ? { translate: "no" } : {})} className="font-semibold">
          {title}
        </span>
        {line === undefined ? null : <span className="min-w-0 break-words text-sm text-muted">{line}</span>}
      </span>
      <span className="flex flex-none text-muted">
        <NextIcon />
      </span>
    </>
  );
}

function Way({ onClick, ...body }: Parameters<typeof WayBody>[0] & { onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className={`${rowLook} cursor-pointer`}>
      <WayBody {...body} />
    </button>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-1.5">
      <h2 className="px-1 text-sm font-semibold text-muted">{title}</h2>
      <Rows>{children}</Rows>
    </section>
  );
}

/** A move from `source` that runs or has ended, as its row says it; undefined when there is neither. */
function moveOf(source: string, state: MigrateState | undefined): { line: ReactNode; running: boolean; failed: boolean } | undefined {
  const running = state?.running;
  if (running?.source === source) {
    const { step, done, total } = running.progress;
    if (!running.apply || step === "listing" || total === 0) return { line: t("welcome.looking"), running: true, failed: false };
    return {
      line: (
        <span data-format>
          {t("welcome.brought", { done: formatNumber(done), total: formatNumber(total) })}
          <progress aria-label={t("moving.progressBar")} className={`${progressBar} mt-1 w-full`} value={Math.min(done, total)} max={total} />
        </span>
      ),
      running: true,
      failed: false,
    };
  }
  const last = state?.last;
  if (last?.source !== source) return undefined;
  const failed = last.refused !== undefined || last.report === undefined || last.report.stopped !== null;
  return { line: failed ? t("welcome.stopped") : last.apply ? t("welcome.done") : t("welcome.checked"), running: false, failed };
}

/**
 * `over`: the line over the heading, if the run has one. `added`: the folder just added, which the server's list shows
 * only once the watcher has read it.
 */
export function Ways({ library, over, added, onWay }: { library: Library; over: string | undefined; added: string | null; onWay: (way: string) => void }) {
  const navigate = useNavigate();
  const fixed = useFixed("folders");
  const [phone] = useState(onPhone);
  const devices = useDevices().data ?? [];
  const watched = (useWatch({ enabled: !fixed }).data?.folders ?? []).filter((folder) => folder.library === library.slug).map((folder) => folder.dir);
  const moving = useMoving({ enabled: !fixed }).data;
  const folders = added === null || watched.includes(added) ? watched : [added, ...watched];
  const sources = fixed ? [] : (moving?.sources ?? []);
  const moves = sources.map((source) => ({ source, move: moveOf(source.id, moving) }));
  const started = devices.length > 0 || (!fixed && folders.length > 0) || moves.some(({ move }) => move !== undefined);
  const leave = () => {
    setPhotosLater();
    void navigate({ to: "/photos/$slug", params: { slug: library.slug } });
  };
  const { picker, open } = useUploadPicker(library.uploads ? { slug: library.slug, library: library.name } : null, leave);
  return (
    <div className="flex flex-col gap-4">
      <Heading over={over} title={t("welcome.photosTitle")} lead={started ? t("welcome.moreLead") : t("welcome.photosLead")} />
      <Section title={t("welcome.byThemselves")}>
        <Way
          icon={<PhoneIcon />}
          title={t("welcome.fromPhone")}
          started={devices.length > 0}
          line={
            devices.length === 0 ? (
              t("welcome.fromPhoneHint")
            ) : devices.length === 1 ? (
              <Sentence text={t("devices.isIn", { name: MARK })}>
                <span translate="no">{devices[0]?.name}</span>
              </Sentence>
            ) : (
              t("welcome.devices", { count: devices.length })
            )
          }
          onClick={() => onWay("phone")}
        />
        {fixed ? null : (
          <Way
            icon={<FolderIcon />}
            title={t("welcome.fromFolder")}
            started={folders.length > 0}
            line={
              folders.length === 0 ? (
                t("welcome.fromFolderHint")
              ) : folders.length === 1 ? (
                <Said className="break-all">{folders[0] ?? ""}</Said>
              ) : (
                t("welcome.folders", { count: folders.length })
              )
            }
            onClick={() => onWay("folder")}
          />
        )}
      </Section>
      {moves.length === 0 ? null : (
        <Section title={t("welcome.move")}>
          {moves.map(({ source, move }) => {
            const body = {
              icon: <PhotosIcon />,
              title: source.service,
              own: true,
              line: move?.line ?? (source.id === TAKEOUT ? t("welcome.takeoutHint") : undefined),
              started: move !== undefined && !move.running,
              failed: move?.failed === true,
            };
            return move === undefined ? (
              <Way key={source.id} {...body} onClick={() => onWay(source.id)} />
            ) : (
              <Link key={source.id} to="/admin/imports/last" search={{ library: library.slug }} className={rowLook}>
                <WayBody {...body} />
              </Link>
            );
          })}
        </Section>
      )}
      {library.uploads ? (
        <Section title={t("welcome.once")}>
          <Way icon={<UploadIcon />} title={phone ? t("welcome.uploadPhone") : t("welcome.upload")} line={t("welcome.uploadHint")} onClick={open} />
        </Section>
      ) : null}
      {picker}
      <div className="flex justify-center">
        <Button variant={started ? "go" : "bare"} onClick={leave}>
          {started ? t("welcome.open") : t("welcome.notNow")}
        </Button>
      </div>
    </div>
  );
}
