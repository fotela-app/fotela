import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useAsset } from "../api/queries";
import { formatBytes, language, t } from "../i18n";
import { useWide } from "../shell/useWide";
import { AlertIcon, Button, ChevronDownIcon, CloseIcon, IconButton } from "../ui";
import { nameOf } from "./place";
import { forget, stopUploads, tryAgain, useUploads, type Destination, type Failure, type Uploads } from "./uploads";

/** The importer's own sentences the page says in its own words (`crates/fotela-core/src/import.rs`; a test holds them to it). */
export const SAID = {
  "not a photo or video": "notMedia",
  "empty file": "empty",
  "this content was purged; delete the file by hand if it should be gone": "purged",
} as const;

/** One that came in, opening its photo: in its album once the album has it, else on its day in the library. */
function Added({ id, to, inAlbum }: { id: string; to: Destination; inAlbum: boolean }) {
  const item = useAsset(id).data;
  const look = "block aspect-square overflow-hidden rounded bg-tile";
  if (item === undefined) return <span aria-hidden="true" className={look} />;
  const picture = item.thumb ? (
    <img src={`/t/${encodeURIComponent(id)}/256?v=${encodeURIComponent(item.version)}`} alt="" className="size-full object-cover" />
  ) : null;
  const shared = { className: look, "aria-label": item.name ?? t("upload.open"), title: item.name ?? t("upload.open") };
  if (inAlbum && to.album !== undefined) {
    return (
      <Link to="/albums/$slug/$albumId/$assetId" params={{ slug: to.slug, albumId: to.album.id, assetId: id }} {...shared}>
        {picture}
      </Link>
    );
  }
  return (
    <Link to={item.captured === undefined ? "/no-date/$slug/$assetId" : "/photos/$slug/$assetId"} params={{ slug: to.slug, assetId: id }} {...shared}>
      {picture}
    </Link>
  );
}

function Reason({ failure }: { failure: Failure }) {
  if (failure.why !== "refused") return <>{t(`upload.why.${failure.why}`)}</>;
  const said = failure.said ?? "";
  if (Object.hasOwn(SAID, said)) return <>{t(`upload.why.${SAID[said as keyof typeof SAID]}`)}</>;
  return (
    <>
      {t("upload.why.refused")}{" "}
      <span lang="en" translate="no">
        {said}
      </span>
    </>
  );
}

function titleOf(run: Uploads, names: string): string {
  if (run.paused) return t("upload.waitingForLogin");
  if (run.behind) return t("upload.waitingForStorage");
  if (run.running) {
    return run.finished < run.total ? t("upload.uploading", { at: run.finished + 1, total: run.total }) : t("upload.finishing");
  }
  if (run.added > 0) return run.destinations.length === 1 ? t("upload.addedTo", { count: run.added, name: names }) : t("upload.added", { count: run.added });
  return t(run.already > 0 ? "upload.nothingNew" : "upload.nothingAdded");
}

/**
 * What is being added and what became of it, in a corner over every page (above the tabs on a phone, where it begins as
 * one line). It stays until it is closed, which it can be once nothing is being sent.
 */
export function UploadPanel() {
  const run = useUploads();
  const wide = useWide();
  // What the person chose for this run, else large on a wide screen.
  const [chosen, setChosen] = useState<boolean | null>(null);
  if (run === null) return null;
  const large = chosen ?? (wide || !run.running);
  const names = new Intl.ListFormat(language, { type: "conjunction" }).format(run.destinations.map(nameOf));
  const title = titleOf(run, names);
  const failed = run.failures.reduce((sum, one) => sum + one.names.length, 0);
  const more = (run.added > 0 ? run.added : run.already) - run.newest.length;
  const close = () => {
    setChosen(null);
    forget();
  };
  return (
    <section
      aria-label={t("upload.region")}
      className="fixed inset-x-2 bottom-[calc(4rem+env(safe-area-inset-bottom))] z-30 flex max-h-[calc(100dvh-9rem)] flex-col rounded-xl border border-line bg-surface px-4 py-3 shadow-panel rail:inset-x-auto rail:right-14 rail:bottom-5 rail:w-92"
    >
      <div className="flex items-start gap-2">
        <div className="flex min-h-11 min-w-0 flex-1 flex-col justify-center">
          <h2 data-format className="m-0 break-words">
            {title}
          </h2>
          {large && run.running ? <p className="m-0 text-sm break-words text-muted">{t("upload.to", { name: names })}</p> : null}
          {run.behind && !run.paused ? <p className="m-0 text-sm break-words">{t("upload.storageBehind")}</p> : null}
          {!run.running && run.already > 0 ? (
            <p data-format className="m-0 text-sm text-muted">
              {t(run.added > 0 ? "upload.alreadyMore" : "upload.already", { count: run.already })}
            </p>
          ) : null}
        </div>
        <div className="-mr-2.5 flex-none">
          {run.running ? (
            <IconButton label={t(large ? "upload.smaller" : "upload.larger")} aria-expanded={large} onClick={() => setChosen(!large)}>
              <span className={large ? "inline-flex" : "inline-flex rotate-180"}>
                <ChevronDownIcon />
              </span>
            </IconButton>
          ) : (
            <IconButton label={t("upload.close")} onClick={close}>
              <CloseIcon />
            </IconButton>
          )}
        </div>
      </div>
      {run.running ? (
        <progress
          aria-label={t("upload.progress")}
          value={run.bytes}
          max={Math.max(1, run.bytesTotal)}
          className="mt-1 h-1 w-full flex-none appearance-none overflow-hidden rounded-full border-0 bg-line [&::-moz-progress-bar]:bg-accent [&::-webkit-progress-bar]:bg-line [&::-webkit-progress-value]:bg-accent"
        />
      ) : null}
      {large ? (
        <div className="flex min-h-0 flex-col gap-3 overflow-y-auto pt-2 pb-1">
          {run.running ? (
            <p data-format className="m-0 text-sm text-muted">
              {t("upload.sent", { sent: formatBytes(run.bytes), total: formatBytes(run.bytesTotal) })}
            </p>
          ) : null}
          {run.newest.length > 0 ? (
            <div className="grid grid-cols-6 gap-1">
              {run.newest.map((one) => (
                <Added key={one.id} id={one.id} to={one.to} inAlbum={!run.running && run.notInAlbum.length === 0} />
              ))}
              {more > 0 ? (
                <span data-format className="flex aspect-square items-center justify-center rounded bg-field text-sm font-semibold">
                  {t("upload.andMore", { count: more })}
                </span>
              ) : null}
            </div>
          ) : null}
          {!run.running && run.added > 0 ? <p className="m-0 text-sm text-muted">{t("upload.byDay")}</p> : null}
          {run.notInAlbum.length > 0 ? (
            <div className="flex items-start gap-2.5">
              <span className="mt-0.5 text-danger">
                <AlertIcon size={18} />
              </span>
              <p className="m-0 min-w-0 flex-1 break-words">
                {t("upload.notInAlbum", { name: new Intl.ListFormat(language, { type: "conjunction" }).format(run.notInAlbum) })}
              </p>
            </div>
          ) : null}
          {failed > 0 ? (
            <div className="flex items-start gap-2.5">
              <span className="mt-0.5 text-danger">
                <AlertIcon size={18} />
              </span>
              <div className="min-w-0 flex-1">
                <p data-format className="m-0 font-semibold">
                  {t("upload.notAdded", { count: failed })}
                </p>
                <ul className="m-0 flex list-none flex-col gap-1.5 p-0 text-sm">
                  {run.failures.map((one) => (
                    <li key={`${one.why} ${one.said ?? ""}`}>
                      <Reason failure={one} />
                      <span translate="no" className="block max-h-24 overflow-y-auto break-words text-muted">
                        {one.names.join(", ")}
                      </span>
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          ) : null}
          {run.running ? (
            <div className="flex items-center gap-3">
              <p className="m-0 min-w-0 flex-1 text-sm text-muted">{t("upload.keepOpen")}</p>
              <Button onClick={stopUploads}>{t("upload.stop")}</Button>
            </div>
          ) : run.again ? (
            <Button className="self-end" onClick={tryAgain}>
              {t("upload.tryAgain")}
            </Button>
          ) : null}
        </div>
      ) : null}
      {/* Said once when it begins and once when it ends, not for every file. */}
      <output className="sr-only">{run.running && !run.paused && !run.behind ? t("upload.to", { name: names }) : title}</output>
    </section>
  );
}
