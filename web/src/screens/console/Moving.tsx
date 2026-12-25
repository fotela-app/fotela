// Settings → From another service: what GET /api/admin/migrate answers, from choosing the export to what
// came of it. The server holds the move and its last end; the page only shows them and asks for the next.
import { Link } from "@tanstack/react-router";
import { type FormEvent, type ReactNode, useRef, useState } from "react";
import { type MovingStart, useBackup, useLibraries, useMoving, useStartMoving, useStopMoving } from "../../api/queries";
import type { Library, MigrateReport, MigrateState } from "../../api/shapes";
import { formatBytes, formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { useAdministrator } from "../../shell/SettingsFrame";
import {
  AlbumIcon,
  AlertIcon,
  Button,
  CheckIcon,
  ClockIcon,
  CopyIcon,
  Dialog,
  Disclosure,
  DownloadIcon,
  Field,
  FileIcon,
  Group,
  HeartIcon,
  inputClass,
  NextIcon,
  PencilIcon,
  PeopleIcon,
  PhotosIcon,
  PinIcon,
  progressBar,
  Row,
  Rows,
  SearchIcon,
  StarIcon,
  StatusCard,
  StopIcon,
  TagIcon,
  TextIcon,
  TrashIcon,
} from "../../ui";
import { ConsolePage, FixedNote, Moment, NeedsLogin, OwnPassword, PathAndReason, Said, useFixed, useLack, useLoginOff, wrongPassword } from "./parts";

/** The one source there is a text of its own for. */
const TAKEOUT = "takeout";
/** The two reasons for leaving a file out that the server words and the page words again. */
const IN_BIN = "in Google's bin";
const EDITED = "an edited copy; the original comes along";

type Running = NonNullable<MigrateState["running"]>;
type Last = NonNullable<MigrateState["last"]>;

const goLink =
  "inline-flex min-h-11 items-center justify-center rounded border border-accent bg-accent px-4 font-semibold text-on-accent hover:brightness-110";

function ChooseDialog({
  source,
  service,
  last,
  libraries,
  onClose,
}: {
  source: string;
  service: string;
  last: Last | undefined;
  libraries: Library[];
  onClose: () => void;
}) {
  const start = useStartMoving();
  const lack = useLack();
  const [folder, setFolder] = useState(last?.folder ?? "");
  const [chosen, setChosen] = useState<string | null>(null);
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<{ field: "folder" | "own"; text: string } | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  // Settled at each drawing: the libraries may arrive after the dialog opens.
  const offered = (slug: string | null | undefined) => libraries.find((one) => one.slug === slug)?.slug;
  const library = offered(chosen) ?? offered(last?.library) ?? libraries[0]?.slug ?? "";
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const lacking = lack(own);
    const found =
      folder.trim() === "" ? { field: "folder" as const, text: t("moving.folderEmpty") } : lacking !== null ? { field: "own" as const, text: lacking } : null;
    setProblem(found);
    if (found !== null) return;
    start.mutate(
      { source, folder: folder.trim(), library, apply: false, password: own },
      {
        onSuccess: () => {
          setOwn("");
          onClose();
        },
        onError: (error) => {
          if (!wrongPassword(error)) return;
          setOwn("");
          ownField.current?.focus();
        },
      },
    );
  };
  return (
    <Dialog title={t("moving.dialogTitle", { service })} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <p className="text-muted">{t("moving.dialogLead")}</p>
        <Field label={t("moving.folder")} hint={t("moving.folderHint")} error={problem?.field === "folder" ? problem.text : null}>
          {(props) => <FolderInput {...props} value={folder} onChange={setFolder} prompt={t("moving.folderPrompt")} />}
        </Field>
        <Field label={t("moving.library")}>
          {(props) => (
            <select {...props} value={library} onChange={(event) => setChosen(event.target.value)} className={inputClass}>
              {libraries.map((one) => (
                <option key={one.slug} value={one.slug} translate="no">
                  {one.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem?.field === "own" ? problem.text : null} hint={t("moving.passwordHint")} />
        <ErrorText error={start.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={start.isPending || library === ""}>
            {t("moving.look")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** A sentence in two parts, so that its links sit inside it. */
function Elsewhere() {
  return (
    <>
      {t("moving.elsewhere")}{" "}
      <Link to="/settings/$section" params={{ section: "watched-folders" }} search={(search) => search} className="underline">
        {t("moving.elsewhereWatched")}
      </Link>{" "}
      {t("moving.elsewhereMiddle")}{" "}
      <Link to="/settings/$section" params={{ section: "libraries" }} search={(search) => search} className="underline">
        {t("moving.elsewhereExternal")}
      </Link>{" "}
      {t("moving.elsewhereEnd")}
    </>
  );
}

function Start({ sources, loginOff, onChoose }: { sources: MigrateState["sources"]; loginOff: boolean; onChoose: (source: string) => void }) {
  return (
    <>
      <StatusCard tone="neutral" icon={<DownloadIcon size={24} />} title={t("moving.lead")} detail={t("moving.leadDetail")}>
        {loginOff ? <NeedsLogin /> : null}
      </StatusCard>
      <Group title={t("moving.where")} foot={<Elsewhere />}>
        <Rows>
          {sources.map((source) => (
            <Row
              key={source.id}
              head
              icon={
                <span className="flex size-10 items-center justify-center rounded-lg bg-tint text-tint-ink">
                  <PhotosIcon size={22} />
                </span>
              }
              label={<span translate="no">{source.service}</span>}
              hint={source.id === TAKEOUT ? t("moving.takeoutHint") : undefined}
            >
              {loginOff ? null : (
                <Button variant="go" onClick={() => onChoose(source.id)}>
                  {t("moving.choose")}
                </Button>
              )}
            </Row>
          ))}
        </Rows>
      </Group>
      {sources.some((source) => source.id === TAKEOUT) ? (
        <Disclosure summary={t("moving.howTitle")} open>
          <ol className="list-decimal pl-5 text-sm">
            <li>
              {t("moving.howOpen")}{" "}
              <a href="https://takeout.google.com" target="_blank" rel="noreferrer" translate="no" className="text-accent underline">
                {t("moving.howSite")}
              </a>
              {t("moving.howSelect")}
            </li>
            <li>{t("moving.howDownload")}</li>
            <li>{t("moving.howUnpack")}</li>
          </ol>
        </Disclosure>
      ) : null}
    </>
  );
}

/** Which move this is: the service, the folder and the library it goes into. */
function Job({ service, folder, library }: { service: string; folder: string; library: string }) {
  return (
    <p className="break-all px-1 text-sm text-muted" translate="no">
      {t("moving.job", { service, folder, library })}
    </p>
  );
}

/** A move that runs: looking (`apply` false) or importing. `now` is when it was last read. */
function Underway({
  running,
  service,
  now,
  stopping,
  onStop,
  refusal,
}: {
  running: Running;
  service: string;
  now: number;
  stopping: boolean;
  onStop: () => void;
  refusal: ReactNode;
}) {
  const progress = running.progress;
  const counted = progress.step !== "listing" && progress.total > 0;
  const line = (() => {
    if (progress.step === "listing") return t("moving.found", { count: progress.done });
    if (!counted) return "";
    const of = { done: formatNumber(progress.done), total: formatNumber(progress.total) };
    return progress.step === "decisions" ? t("moving.progressDetails", of) : t("moving.progress", of);
  })();
  const minutes = Math.floor((now - Date.parse(running.started)) / 60_000);
  return (
    <>
      <StatusCard
        tone="ok"
        icon={running.apply ? <DownloadIcon size={24} /> : <SearchIcon size={24} />}
        title={running.apply ? t("moving.importing", { service }) : t("moving.checking")}
        detail={<span data-format>{line}</span>}
        action={
          <Button disabled={running.stopping || stopping} onClick={onStop}>
            {running.stopping ? t("moving.stopping") : t("moving.stop")}
          </Button>
        }
      >
        <div className="flex w-full min-w-0 flex-col gap-2">
          <progress
            aria-label={t("moving.progressBar")}
            className={`${progressBar} w-full`}
            {...(counted ? { value: Math.min(progress.done, progress.total), max: progress.total } : {})}
          />
          <p className="flex flex-wrap justify-between gap-x-3 text-sm text-muted">
            {running.apply ? (
              <>
                <span data-format>{progress.step === "files" ? t("moving.read", { size: formatBytes(running.bytes_read) }) : ""}</span>
                <span>{t("moving.detailsLast")}</span>
              </>
            ) : (
              <>
                <span>{t("moving.nothingWritten")}</span>
                {minutes > 0 ? <span data-format>{t("moving.elapsed", { count: minutes })}</span> : null}
              </>
            )}
          </p>
        </div>
        {refusal}
      </StatusCard>
      {running.apply ? <p className="px-1 text-sm text-muted">{t("moving.meanwhile")}</p> : <p className="px-1 text-sm text-muted">{t("moving.leave")}</p>}
    </>
  );
}

/** A row that counts something; none when there is nothing of it. */
function Count({ icon, label, hint, count, strong = false }: { icon: ReactNode; label: ReactNode; hint?: string | undefined; count: number; strong?: boolean }) {
  if (count === 0) return null;
  return (
    <Row icon={icon} label={label} hint={hint}>
      <span className={strong ? "font-semibold" : ""} data-format>
        {formatNumber(count)}
      </span>
    </Row>
  );
}

function ComesAlong({ report }: { report: MigrateReport }) {
  const { decided, albums, applied } = report;
  const own = (count: number) => (count > 0 ? t("moving.hadOwn", { count }) : undefined);
  const counts = [albums.new, decided.captured, decided.description, decided.place, decided.favorite, decided.rating, decided.names, decided.tags];
  if (counts.every((one) => ("count" in one ? one.count : one.recorded) === 0)) return null;
  return (
    <Group title={applied ? t("moving.cameAlong") : t("moving.comesAlong")}>
      <Rows>
        <Count strong icon={<AlbumIcon />} label={t("moving.albums")} count={albums.new.count} />
        <Count
          strong
          icon={<ClockIcon />}
          label={t("moving.dates")}
          hint={own(decided.captured.already_had) ?? (applied ? undefined : t("moving.datesKept"))}
          count={decided.captured.recorded}
        />
        <Count strong icon={<TextIcon />} label={t("moving.descriptions")} count={decided.description.recorded} />
        <Count strong icon={<PinIcon />} label={t("moving.places")} hint={own(decided.place.already_had)} count={decided.place.recorded} />
        <Count strong icon={<HeartIcon />} label={t("moving.favourites")} count={decided.favorite.recorded} />
        <Count strong icon={<StarIcon />} label={t("moving.ratings")} count={decided.rating.recorded} />
        <Count strong icon={<PeopleIcon />} label={t("moving.names")} hint={applied ? undefined : t("moving.namesHint")} count={decided.names.recorded} />
        <Count strong icon={<TagIcon />} label={t("moving.tags")} count={decided.tags.recorded} />
      </Rows>
    </Group>
  );
}

function More({ count }: { count: number }) {
  return count > 0 ? <p className="text-sm text-muted">{t("moving.more", { count })}</p> : null;
}

function WhichAlbums({ titles }: { titles: MigrateReport["albums"]["new"] }) {
  if (titles.count === 0) return null;
  return (
    <Disclosure summary={t("moving.whichAlbums")}>
      <ul className="columns-[12rem] text-sm">
        {titles.first.map((title, index) => (
          <li key={index} className="break-words" translate="no">
            {title}
          </li>
        ))}
      </ul>
      <More count={titles.count - titles.first.length} />
    </Disclosure>
  );
}

function StaysOut({ report, source }: { report: MigrateReport; source: string }) {
  const { files, applied } = report;
  const hint = (text: string) => (applied ? undefined : text);
  const counts = [files.already_there, files.another_copy, files.in_trash, files.purged, ...files.left_out.map((one) => one.files)];
  const foot = applied ? t("moving.doneFoot") : t("moving.checkFoot");
  if (counts.every((count) => count === 0)) return <p className="max-w-[62ch] px-1 text-sm text-muted">{foot}</p>;
  return (
    <Group title={applied ? t("moving.stayedOut") : t("moving.staysOut")} foot={foot}>
      <Rows>
        <Count icon={<CheckIcon />} label={t("moving.alreadyThere")} hint={hint(t("moving.alreadyThereHint"))} count={files.already_there} />
        <Count icon={<CopyIcon />} label={t("moving.copies")} hint={source === TAKEOUT ? hint(t("moving.copiesHint")) : undefined} count={files.another_copy} />
        <Count icon={<TrashIcon />} label={t("moving.inTrash")} hint={t("moving.inTrashHint")} count={files.in_trash} />
        <Count icon={<TrashIcon />} label={t("moving.purged")} hint={t("moving.purgedHint")} count={files.purged} />
        {files.left_out.map((one) =>
          one.reason === IN_BIN ? (
            <Count key={one.reason} icon={<TrashIcon />} label={t("moving.googleBin")} count={one.files} />
          ) : one.reason === EDITED ? (
            <Count key={one.reason} icon={<PencilIcon />} label={t("moving.edited")} hint={hint(t("moving.editedHint"))} count={one.files} />
          ) : (
            <Count key={one.reason} icon={<FileIcon />} label={<Said>{one.reason}</Said>} count={one.files} />
          ),
        )}
      </Rows>
    </Group>
  );
}

/** The files that are no photos and those that could not be read, with why. */
function Files({ files, summary, open = false }: { files: MigrateReport["files"]; summary: string; open?: boolean }) {
  const shown = [...files.not_a_photo.first, ...files.unreadable.first];
  if (shown.length === 0) return null;
  return (
    <Disclosure summary={summary} open={open}>
      <ul className="flex flex-col">
        {shown.map((file, index) => (
          <li key={index} className="flex min-w-0 flex-col gap-0.5 border-b border-line py-2 text-sm last:border-b-0">
            <PathAndReason path={file.path} reason={file.reason} />
          </li>
        ))}
      </ul>
      <More count={files.not_a_photo.count + files.unreadable.count - shown.length} />
    </Disclosure>
  );
}

function WorthALook({ report, library }: { report: MigrateReport; library: string }) {
  const tagged = report.months.reduce((sum, month) => sum + month.tagged, 0);
  const refused = report.files.not_a_photo.count + report.files.unreadable.count;
  const suggested = report.months.filter((month) => month.offset_min !== null).length;
  const zones = suggested === 0 ? "moving.noZoneChoose" : suggested < report.months.length ? "moving.noZoneSome" : "moving.noZoneHint";
  if (tagged === 0 && refused === 0) return null;
  return (
    <>
      <Group title={t("moving.worthALook")}>
        <Rows>
          {tagged > 0 ? (
            <Link
              to="/settings/$section"
              params={{ section: "time-zones" }}
              search={{ library }}
              className="flex min-h-12 min-w-0 items-center gap-3.5 bg-warn px-4 py-2.5 text-warn-ink hover:brightness-95"
            >
              <span className="flex">
                <ClockIcon />
              </span>
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span data-format>{t("moving.noZone", { count: tagged })}</span>
                <span className="text-sm">{t(zones)}</span>
              </span>
              <span className="flex">
                <NextIcon size={16} />
              </span>
            </Link>
          ) : null}
          {refused > 0 ? <Row icon={<AlertIcon />} label={<span data-format>{t("moving.notImported", { count: refused })}</span>} /> : null}
        </Rows>
      </Group>
      <Files files={report.files} summary={t("moving.whichFiles")} open />
    </>
  );
}

function Notes({ notes }: { notes: MigrateReport["notes"] }) {
  if (notes.count === 0) return null;
  return (
    <Disclosure summary={t("moving.goodToKnow")} open>
      <ul className="flex list-disc flex-col gap-1 pl-5 text-sm">
        {notes.first.map((note, index) => (
          <li key={index} className="break-words">
            <Said>{note}</Said>
          </li>
        ))}
      </ul>
      <More count={notes.count - notes.first.length} />
    </Disclosure>
  );
}

/** Whether there was nothing to bring in: no new file, nothing to record and no new album. */
const nothingNew = (report: MigrateReport) =>
  report.files.new === 0 && report.albums.new.count === 0 && Object.values(report.decided).every((one) => one.recorded === 0);

/** Tells one end from another. */
const endOf = (last: Last) => `${last.run} ${last.finished}`;

/** How the last move ended. */
function Ended({
  last,
  loginOff,
  busy,
  refusal,
  onAgain,
  onChoose,
  onAside,
}: {
  last: Last;
  loginOff: boolean;
  busy: boolean;
  refusal: ReactNode;
  /** The same move once more, without the password. */
  onAgain: (apply: boolean) => void;
  onChoose: () => void;
  onAside: () => void;
}) {
  const report = last.report;
  // The dialog asks for the password, which there is none of without a login.
  const choose = loginOff ? null : <Button onClick={onChoose}>{t("moving.chooseAnother")}</Button>;
  const again = (label: string, apply: boolean) => (
    <Button variant="go" disabled={busy} onClick={() => onAgain(apply)}>
      {label}
    </Button>
  );
  if (last.refused !== undefined) {
    return (
      <>
        <StatusCard tone="attention" icon={<AlertIcon size={24} />} title={t("moving.refused")} detail={<Said>{last.refused}</Said>} action={choose}>
          {refusal}
        </StatusCard>
        <p className="px-1 text-sm text-muted">
          <Elsewhere />
        </p>
      </>
    );
  }
  if (report === undefined) {
    return (
      <StatusCard
        tone="attention"
        icon={<AlertIcon size={24} />}
        title={t("moving.brokeOff")}
        detail={last.failed === undefined ? null : <Said>{last.failed}</Said>}
        action={
          <>
            {choose}
            {again(t("moving.tryAgain"), last.apply)}
          </>
        }
      >
        {refusal}
      </StatusCard>
    );
  }
  // Why it did not get through, unless the person is the reason.
  const why =
    report.stopped === null || last.stop_asked ? null : (
      <p className="break-words">
        <Said>{report.stopped}</Said>
      </p>
    );
  if (report.stopped !== null && report.applied) {
    return (
      <>
        <StatusCard
          tone="attention"
          icon={<StopIcon size={24} />}
          title={t("moving.stoppedEarly")}
          detail={<span data-format>{t("moving.stoppedStay", { count: report.files.new })}</span>}
          action={
            <>
              {choose}
              {again(t("moving.goOn"), true)}
            </>
          }
        >
          {why}
          {refusal}
        </StatusCard>
        {report.files.new + report.files.not_reached > 0 ? (
          <Group title={t("moving.soFar")} foot={t("moving.soFarFoot")}>
            <Rows>
              <Count strong icon={<PhotosIcon />} label={t("moving.cameIn")} count={report.files.new} />
              <Count strong icon={<ClockIcon />} label={t("moving.toCome")} count={report.files.not_reached} />
            </Rows>
          </Group>
        ) : null}
      </>
    );
  }
  if (report.stopped !== null) {
    return (
      <StatusCard
        tone="neutral"
        icon={<StopIcon size={24} />}
        title={t("moving.stoppedLooking")}
        detail={t("moving.nothingWasWritten")}
        action={
          <>
            {choose}
            {again(t("moving.lookAgain"), false)}
          </>
        }
      >
        {why}
        {refusal}
      </StatusCard>
    );
  }
  if (!report.applied) {
    const short = last.free !== undefined && last.free < report.files.new_bytes;
    const nothing = nothingNew(report);
    const size = formatBytes(report.files.new_bytes);
    const detail = nothing || report.files.new === 0
      ? null
      : last.free === undefined
        ? size
        : t(short ? "moving.noRoom" : "moving.sizeAndFree", { size, free: formatBytes(last.free) });
    return (
      <>
        <StatusCard
          tone={short ? "attention" : "ok"}
          icon={short ? <AlertIcon size={24} /> : <DownloadIcon size={24} />}
          title={
            nothing ? t("moving.allThere") : report.files.new === 0 ? t("moving.onlyDetails") : <span data-format>{t("moving.canComeIn", { count: report.files.new })}</span>
          }
          detail={detail === null ? null : <span data-format>{detail}</span>}
          action={
            <>
              <Button onClick={onAside}>{t("moving.notNow")}</Button>
              {nothing ? choose : again(t("moving.import"), true)}
            </>
          }
        >
          {refusal}
        </StatusCard>
        <ComesAlong report={report} />
        <WhichAlbums titles={report.albums.new} />
        <StaysOut report={report} source={last.source} />
        <Files files={report.files} summary={t("moving.cannotComeIn", { count: report.files.not_a_photo.count + report.files.unreadable.count })} />
        <Notes notes={report.notes} />
      </>
    );
  }
  return (
    <>
      <StatusCard
        tone="ok"
        icon={<CheckIcon size={24} />}
        title={nothingNew(report) ? t("moving.cameNothing") : report.files.new === 0 ? t("moving.cameDetails") : <span data-format>{t("moving.came", { count: report.files.new })}</span>}
        detail={
          <>
            <Moment iso={last.finished} />
            {report.albums.new.count > 0 ? <span data-format> · {t("moving.albumCount", { count: report.albums.new.count })}</span> : null}
          </>
        }
        action={
          <>
            {loginOff ? null : <Button onClick={onChoose}>{t("moving.again")}</Button>}
            <Link to="/photos/$slug" params={{ slug: last.library }} className={goLink}>
              {t("moving.show")}
            </Link>
          </>
        }
      >
        {refusal}
      </StatusCard>
      <WorthALook report={report} library={last.library} />
      <ComesAlong report={report} />
      <StaysOut report={report} source={last.source} />
      <Notes notes={report.notes} />
    </>
  );
}

export function Moving() {
  const administrator = useAdministrator();
  const loginOff = useLoginOff();
  const fixed = useFixed("folders");
  const moving = useMoving({ enabled: administrator });
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  const external = useBackup({ enabled: administrator }).data?.external_libraries;
  const start = useStartMoving();
  const stop = useStopMoving();
  const [choosing, setChoosing] = useState<string | null>(null);
  // The end a person said "Not now" to: its number, and when it finished, as the numbers begin again with the server.
  const [aside, setAside] = useState<string | null>(null);
  // An external library takes nothing in. Until it is known which those are, none is offered.
  const takers = external === undefined ? [] : libraries.filter((one) => !external.includes(one.slug));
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
  return (
    <ConsolePage title={t("moving.title")} query={moving}>
      {(state) => {
        const service = (id: string) => state.sources.find((one) => one.id === id)?.service ?? id;
        const named = (slug: string) => libraries.find((one) => one.slug === slug)?.name ?? slug;
        const { running, last } = state;
        const ended = running === undefined && last !== undefined && endOf(last) !== aside ? last : undefined;
        const shown = running ?? ended;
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
            ) : ended !== undefined ? (
              <Ended
                last={ended}
                loginOff={loginOff}
                busy={start.isPending}
                refusal={refusal}
                onAgain={(apply) => again({ source: ended.source, folder: ended.folder, library: ended.library, apply })}
                onChoose={() => choose(ended.source)}
                onAside={() => setAside(endOf(ended))}
              />
            ) : fixed ? (
              // Fixed since the server started, so nothing was moved in either.
              <StatusCard tone="neutral" icon={<DownloadIcon size={24} />} title={t("moving.lead")} detail={t("moving.leadDetail")}>
                <FixedNote />
              </StatusCard>
            ) : (
              <Start sources={state.sources} loginOff={loginOff} onChoose={choose} />
            )}
            {shown === undefined ? null : <Job service={service(shown.source)} folder={shown.folder} library={named(shown.library)} />}
            {choosing !== null ? (
              <ChooseDialog source={choosing} service={service(choosing)} last={last} libraries={takers} onClose={() => setChoosing(null)} />
            ) : null}
          </>
        );
      }}
    </ConsolePage>
  );
}
