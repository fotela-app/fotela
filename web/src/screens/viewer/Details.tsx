import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { type KeyboardEvent, type ReactNode, useId, useState } from "react";
import { useAlbums, useAsset, useLibraries, useOp, useTags } from "../../api/queries";
import type { Asset, AssetFace } from "../../api/shapes";
import { formatBytes, formatCoordinate, formatDuration, formatMoment, formatOffset, language, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, ChevronDownIcon, CloseIcon, FileIcon, StarIcon } from "../../ui";
import { EditDetails, type EditFocus } from "./EditDetails";
import { exposureCells, formatName, lens, sizeParts } from "./facts";
import { chip, chipList, chipTarget, NamedPeople } from "./Faces";
import { placeLines } from "./place";

const Text = ({ children }: { children: ReactNode }) => <span translate="no">{children}</span>;

/** A group of the card on its own field, as the mockup draws the caption, the rating and the facts. */
const FIELD = "rounded-[9px] bg-field";
/** A group's own label, small. */
const LABEL = "m-0 text-xs text-muted";
/** A row of the facts, with a line between rows. */
const ROW = "flex min-w-0 items-start justify-between gap-2.5 px-2.5 py-2";
/** "Edit" beside what it edits: large enough to press on a phone, small beside the text elsewhere. */
const EDIT =
  "-my-2 inline-flex min-h-11 min-w-11 flex-none cursor-pointer items-center justify-end border-0 bg-transparent p-0 text-base font-medium text-accent hover:underline rail:pointer-fine:my-0 rail:pointer-fine:min-h-0 rail:pointer-fine:min-w-0";

function Caption({ asset, writer, onEdit }: { asset: Asset; writer: boolean; onEdit(): void }) {
  if (asset.title === undefined && asset.description === undefined) {
    if (!writer) return null;
    return (
      <button type="button" onClick={onEdit} className={`${FIELD} flex min-h-11 w-full cursor-pointer items-center border-0 px-2.5 text-left text-base font-medium text-accent hover:underline rail:pointer-fine:min-h-8`}>
        {t("viewer.addCaption")}
      </button>
    );
  }
  return (
    <div className={`${FIELD} ${ROW}`}>
      <dl className="m-0 flex min-w-0 flex-col gap-1">
        {asset.title !== undefined ? (
          <>
            <dt className="sr-only">{t("viewer.title")}</dt>
            <dd className="m-0 font-semibold break-words">
              <Text>{asset.title}</Text>
            </dd>
          </>
        ) : null}
        {asset.description !== undefined ? (
          <>
            <dt className="sr-only">{t("viewer.description")}</dt>
            <dd translate="no" className="m-0 break-words whitespace-pre-line">
              {asset.description}
            </dd>
          </>
        ) : null}
      </dl>
      {writer ? (
        <button type="button" aria-label={t("viewer.editCaption")} onClick={onEdit} className={EDIT}>
          {t("viewer.edit")}
        </button>
      ) : null}
    </div>
  );
}

const STARS = [1, 2, 3, 4, 5] as const;

/** The asset as it is once rated `rating`, or unrated. */
function rated(asset: Asset, rating: number | undefined): Asset {
  const { rating: _was, ...rest } = asset;
  return rating === undefined ? rest : { ...rest, rating };
}

/**
 * Five stars. A writer sets 1 to 5 (`field.set rating`), and pressing the lit star again clears it (`field.clear rating`):
 * each star is a button that is pressed when it is the rating. They are one stop of Tab; the arrows move between them
 * and Enter or Space presses. The stars change at once and the asset is read again. A reader sees the rating, or
 * nothing when there is none.
 */
function Rating({ asset, slug, writer }: { asset: Asset; slug: string; writer: boolean }) {
  const op = useOp(slug);
  const client = useQueryClient();
  const label = useId();
  const value = asset.rating ?? 0;
  if (!writer && value === 0) return null;

  const choose = async (n: number) => {
    if (op.isPending) return;
    const clear = n === value;
    // A read of the asset already on its way (after the favourite, say) would bring back the old rating.
    await client.cancelQueries({ queryKey: ["asset", asset.id] });
    client.setQueryData<Asset>(["asset", asset.id], (now) => (now === undefined ? now : rated(now, clear ? undefined : n)));
    op.mutate(clear ? { op: "field.clear", args: { asset: asset.id, name: "rating" } } : { op: "field.set", args: { asset: asset.id, name: "rating", value: n } }, {
      // What the server holds is shown again.
      onError: () => void client.invalidateQueries({ queryKey: ["asset", asset.id] }),
    });
  };
  const keys = (event: KeyboardEvent<HTMLButtonElement>) => {
    const by = event.key === "ArrowRight" || event.key === "ArrowUp" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowDown" ? -1 : 0;
    if (by === 0 && event.key !== "Home" && event.key !== "End") return;
    // The arrows are the stars' here, not the viewer's.
    event.preventDefault();
    event.stopPropagation();
    const all = [...(event.currentTarget.parentElement?.querySelectorAll<HTMLElement>("button") ?? [])];
    const at = all.indexOf(document.activeElement as HTMLElement);
    const to = event.key === "Home" ? 0 : event.key === "End" ? all.length - 1 : Math.min(all.length - 1, Math.max(0, at + by));
    all[to]?.focus();
  };
  const star = (n: number) => <StarIcon size={19} filled={n <= value} />;
  const lit = (n: number) => (n <= value ? "text-accent" : "text-muted");

  return (
    <div className={`${FIELD} flex flex-col px-2.5`}>
      <div className="flex min-h-11 flex-wrap items-center gap-x-2.5 rail:pointer-fine:min-h-8">
        <span id={label} className="text-base text-muted">
          {t("viewer.rating")}
        </span>
        {writer ? (
          <fieldset aria-labelledby={label} className="m-0 ml-auto flex min-w-0 border-0 p-0">
            {STARS.map((n) => (
              <button
                key={n}
                type="button"
                aria-pressed={n === value}
                aria-label={t("viewer.stars", { count: n })}
                aria-disabled={op.isPending}
                tabIndex={n === (value === 0 ? 1 : value) ? 0 : -1}
                onClick={() => void choose(n)}
                onKeyDown={keys}
                className={`inline-flex h-11 w-8 cursor-pointer items-center justify-center rounded border-0 bg-transparent p-0 hover:text-ink rail:pointer-fine:h-7 rail:pointer-fine:w-6 ${lit(n)}`}
              >
                {star(n)}
              </button>
            ))}
          </fieldset>
        ) : (
          <span className="ml-auto flex gap-1">
            <span className="sr-only">{t("viewer.rated", { rating: value })}</span>
            {STARS.map((n) => (
              <span key={n} aria-hidden="true" className={lit(n)}>
                {star(n)}
              </span>
            ))}
          </span>
        )}
      </div>
      {op.isError ? (
        <div className="pb-2">
          <ErrorText error={op.error} />
        </div>
      ) : null}
    </div>
  );
}

/** The date and the file, the camera and the format, the lens and the size, and the exposure strip. */
function Facts({ asset, writer, onEdit }: { asset: Asset; writer: boolean; onEdit(): void }) {
  const primary = asset.files.find((file) => file.role === "primary") ?? asset.files[0];
  const others = asset.files.filter((file) => file !== primary);
  const name = asset.name ?? primary?.name;
  const moment = asset.captured === undefined ? null : formatMoment(asset.captured);
  const camera = [asset.camera_make, asset.camera_model].filter((part) => part !== undefined);
  const format = formatName(asset);
  const lensLine = lens(asset);
  const size = sizeParts(asset, primary?.size);
  const cells = exposureCells(asset);
  return (
    <div className={`${FIELD} flex flex-col divide-y divide-line`}>
      <div className={ROW}>
        <dl className="m-0 flex min-w-0 flex-col gap-0.5">
          {moment !== null && asset.captured !== undefined ? (
            <>
              <dt className="sr-only">{t("viewer.taken")}</dt>
              <dd className="m-0 font-semibold">
                <time dateTime={asset.captured}>{moment}</time>
                {asset.captured_offset_min !== undefined ? (
                  <>
                    {" "}
                    <span data-format className="font-normal text-muted">
                      {formatOffset(asset.captured_offset_min)}
                    </span>
                  </>
                ) : null}
              </dd>
            </>
          ) : null}
          {name !== undefined ? (
            <>
              <dt className="sr-only">{t("viewer.file")}</dt>
              <dd className="m-0 flex min-w-0 items-center gap-1.5 text-sm text-muted">
                <FileIcon size={14} />
                <span translate="no" className="min-w-0 break-words">
                  {name}
                </span>
              </dd>
            </>
          ) : null}
          {others.length > 0 ? (
            <>
              <dt className="sr-only">{t("viewer.otherFiles")}</dt>
              {others.map((file) => (
                <dd key={file.content_hash} className="m-0 flex min-w-0 flex-wrap items-center gap-x-1.5 text-sm text-muted">
                  <FileIcon size={14} />
                  <span translate="no" className="min-w-0 break-words">
                    {file.name ?? file.mime}
                  </span>
                  <span data-format>{formatBytes(file.size)}</span>
                </dd>
              ))}
            </>
          ) : null}
        </dl>
        {writer ? (
          <button type="button" aria-label={t("viewer.editTaken")} onClick={onEdit} className={EDIT}>
            {t("viewer.edit")}
          </button>
        ) : null}
      </div>
      <dl className={`${ROW} m-0 items-center`}>
        {camera.length > 0 ? (
          <>
            <dt className="sr-only">{t("viewer.camera")}</dt>
            <dd translate="no" className="m-0 min-w-0 break-words">
              {camera.join(" ")}
            </dd>
          </>
        ) : null}
        <dt className="sr-only">{t("viewer.type")}</dt>
        <dd className="m-0 ml-auto flex-none">
          <span translate={format === null ? undefined : "no"} className="text-xs font-semibold tracking-[0.05em] text-muted">
            {format ?? t("viewer.video")}
          </span>
        </dd>
      </dl>
      {lensLine !== null || size.length > 0 || asset.duration_ms ? (
        <dl className={`${ROW} m-0 flex-col justify-start gap-1 text-sm text-muted`}>
          {lensLine !== null ? (
            <>
              <dt className="sr-only">{t("viewer.lens")}</dt>
              <dd translate={asset.lens_model === undefined ? undefined : "no"} className="m-0 break-words">
                {lensLine}
              </dd>
            </>
          ) : null}
          {size.length > 0 || asset.duration_ms ? (
            <>
              <dt className="sr-only">{t("viewer.size")}</dt>
              <dd className="m-0 flex flex-wrap gap-x-1.5">
                {[...(asset.duration_ms ? [{ key: "duration", text: formatDuration(asset.duration_ms), data: true }] : []), ...size].map((part, index) => (
                  <span key={part.key} className="flex gap-x-1.5">
                    {index > 0 ? <span aria-hidden="true">·</span> : null}
                    <span {...(part.data ? { "data-format": true } : {})}>{part.text}</span>
                  </span>
                ))}
              </dd>
            </>
          ) : null}
        </dl>
      ) : null}
      {cells.length > 0 ? (
        <dl className="m-0">
          <dt className="sr-only">{t("viewer.exposure")}</dt>
          <dd className="m-0">
            <ul className="m-0 grid list-none auto-cols-fr grid-flow-col p-0 py-1.75 text-center text-sm text-muted">
              {cells.map((cell, index) => (
                <li key={cell.key} className={`px-1 tabular-nums ${index > 0 ? "border-l border-line" : ""}`}>
                  {cell.text}
                </li>
              ))}
            </ul>
          </dd>
        </dl>
      ) : null}
    </div>
  );
}

function Tags({ asset, slug, writer }: { asset: Asset; slug: string; writer: boolean }) {
  const op = useOp(slug);
  const known = useTags(slug, { enabled: writer });
  const [tag, setTag] = useState("");
  const [invalid, setInvalid] = useState<string | null>(null);
  const send = (name: "tag.add" | "tag.remove", value: string) => op.mutateAsync({ op: name, args: { tag: value, assets: [asset.id] } });
  async function add(event: React.FormEvent) {
    event.preventDefault();
    const value = tag.trim();
    if (value === "") return;
    if (new TextEncoder().encode(value).length > 256) return setInvalid(t("organise.tagTooLong"));
    setInvalid(null);
    try {
      await send("tag.add", value);
    } catch {
      return; // the error shows under the form
    }
    setTag("");
  }
  return (
    <dl className="m-0 flex min-w-0 flex-col gap-1.5">
      <dt className={LABEL}>{t("viewer.tags")}</dt>
      <dd className="m-0 flex min-w-0 flex-col gap-1.5">
        {asset.tags.length > 0 ? (
          <ul className={chipList}>
            {asset.tags.map((one) => (
              <li key={one} className={`inline-flex min-h-5.5 min-w-0 items-center rounded-[11px] bg-field pl-2.25 ${writer ? "" : "pr-2.25"}`}>
                <span translate="no" className="min-w-0 break-words">
                  {one}
                </span>
                {writer ? (
                  <button
                    type="button"
                    aria-label={t("viewer.removeTag", { tag: one })}
                    title={t("viewer.removeTag", { tag: one })}
                    disabled={op.isPending}
                    onClick={() => void send("tag.remove", one).catch(() => {})}
                    // Larger than the chip for a finger: it reaches above and below it.
                    className="-my-2.75 -ml-2 inline-flex size-11 cursor-pointer items-center justify-center rounded-full border-0 bg-transparent p-0 text-muted hover:text-ink disabled:opacity-45 rail:pointer-fine:my-0 rail:pointer-fine:ml-0 rail:pointer-fine:size-5.5"
                  >
                    <CloseIcon size={14} />
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}
        {writer ? (
          <form onSubmit={(event) => void add(event)} className="flex items-center gap-2">
            <input
              data-tag-input
              aria-label={t("viewer.addTag")}
              placeholder={t("viewer.addTag")}
              aria-invalid={invalid !== null ? true : undefined}
              list={`tags-${asset.id}`}
              className="min-h-11 min-w-0 flex-1 rounded-[7px] border-0 bg-field px-2.25 text-input text-ink placeholder:text-accent rail:pointer-fine:min-h-7 rail:pointer-fine:text-base"
              value={tag}
              onChange={(event) => setTag(event.target.value)}
            />
            <datalist id={`tags-${asset.id}`} translate="no">
              {known.data?.map((one) => <option key={one.name} value={one.name}>{one.name}</option>)}
            </datalist>
            {tag.trim() !== "" ? (
              <Button type="submit" variant="bare" disabled={op.isPending} className="hover:underline rail:pointer-fine:px-2">
                {t("viewer.add")}
              </Button>
            ) : null}
          </form>
        ) : null}
        {invalid !== null ? (
          <p role="alert" className="m-0 text-danger">
            {invalid}
          </p>
        ) : null}
        <ErrorText error={op.error} />
      </dd>
    </dl>
  );
}

/** Where it was taken, in two short lines; opened, every name and the position. Without names, the position. */
function Where({ asset }: { asset: Asset }) {
  if (asset.gps === undefined) return null;
  const numbers = t("viewer.placeValue", { lat: formatCoordinate(asset.gps.lat), lon: formatCoordinate(asset.gps.lon) });
  const lines = asset.place === undefined ? undefined : placeLines(asset.place, language);
  return (
    <dl className={`${FIELD} m-0`}>
      <dt className="sr-only">{t("viewer.place")}</dt>
      <dd className="m-0">
        {lines === undefined ? (
          <div className="flex flex-col gap-0.5 px-2.5 py-2">
            <span data-format className="font-semibold">
              {numbers}
            </span>
            <span className="text-xs text-muted">{t("viewer.placeNumbers")}</span>
          </div>
        ) : (
          <details className="group rounded-[9px] has-[summary:hover]:bg-hover">
            <summary className="flex cursor-pointer list-none items-center gap-2.5 rounded-[9px] px-2.5 py-2 focus-visible:-outline-offset-2 [&::-webkit-details-marker]:hidden">
              <span translate="no" className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="font-semibold break-words">{lines.first}</span>
                {lines.second === "" ? null : <span className="truncate text-xs text-muted group-open:whitespace-normal">{lines.second}</span>}
              </span>
              <span className="flex flex-none text-muted transition-transform duration-150 group-open:rotate-180">
                <ChevronDownIcon size={16} />
              </span>
            </summary>
            <div className="flex flex-col gap-0.5 px-2.5 pb-2 text-xs text-muted">
              {lines.all === undefined ? null : (
                <span translate="no" className="break-words">
                  {lines.all}
                </span>
              )}
              <span data-format>{numbers}</span>
            </div>
          </details>
        )}
      </dd>
    </dl>
  );
}

function Lines({ asset, library, slug, writer, faces, onEdit }: { asset: Asset; library: string | undefined; slug: string; writer: boolean; faces: readonly AssetFace[]; onEdit(focus: EditFocus): void }) {
  const albums = useAlbums(slug, { enabled: asset.albums.length > 0 });
  const albumNames = asset.albums.flatMap((id) => {
    const title = albums.data?.find((one) => one.album_id === id)?.title;
    return title === undefined ? [] : [{ id, title }];
  });
  return (
    <>
      <Caption asset={asset} writer={writer} onEdit={() => onEdit("title")} />
      <Rating key={`rating ${asset.id}`} asset={asset} slug={slug} writer={writer} />
      <Facts asset={asset} writer={writer} onEdit={() => onEdit("captured")} />
      <Where key={`place ${asset.id}`} asset={asset} />
      <NamedPeople slug={slug} asset={asset.id} faces={faces} />
      {albumNames.length > 0 ? (
        <dl className="m-0 flex min-w-0 flex-col gap-1.5">
          <dt className={LABEL}>{t("viewer.albums")}</dt>
          <dd className="m-0">
            <ul className={chipList}>
              {albumNames.map(({ id, title }) => (
                <li key={id} className="flex min-w-0">
                  <Link to="/albums/$slug/$albumId" params={{ slug, albumId: id }} className={chipTarget}>
                    <span className={chip}>
                      <Text>{title}</Text>
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </dd>
        </dl>
      ) : null}
      {asset.tags.length > 0 || writer ? <Tags key={`tags ${asset.id}`} asset={asset} slug={slug} writer={writer} /> : null}
      {library !== undefined || asset.favorite ? (
        <dl className="m-0 flex flex-col gap-1 text-sm">
          {library !== undefined ? (
            <div className="flex min-w-0 flex-wrap gap-x-2">
              <dt className="text-muted">{t("viewer.library")}</dt>
              <dd className="m-0 min-w-0 break-words">
                <Text>{library}</Text>
              </dd>
            </div>
          ) : null}
          {asset.favorite ? (
            <div className="flex gap-x-2">
              <dt className="text-muted">{t("viewer.favourite")}</dt>
              <dd className="m-0">{t("viewer.yes")}</dd>
            </div>
          ) : null}
        </dl>
      ) : null}
    </>
  );
}

/** What is in the card: the details of one asset, read while it is shown; a writer can rate it and change its tags, title, description and capture time. */
function Details({ assetId, slug, writer, faces }: { assetId: string; slug: string; writer: boolean; faces: readonly AssetFace[] }) {
  const query = useAsset(assetId);
  const [editing, setEditing] = useState<{ id: string; focus: EditFocus } | null>(null);
  const libraries = useLibraries();
  const library = libraries.data?.find((one) => one.slug === slug)?.name;
  // What was read stays when reading it again fails.
  if (query.data === undefined) {
    return query.isError ? (
      <div className="flex flex-col items-start gap-4 px-1">
        <ErrorText error={query.error} />
        <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
      </div>
    ) : (
      <p aria-busy="true" className="m-0 px-1 text-muted">
        {t("common.loading")}
      </p>
    );
  }
  if (writer && editing?.id === assetId) {
    return <EditDetails asset={query.data} slug={slug} focus={editing.focus} onDone={() => setEditing(null)} />;
  }
  return <Lines asset={query.data} library={library} slug={slug} writer={writer} faces={faces} onEdit={(focus) => setEditing({ id: assetId, focus })} />;
}

/**
 * The information card: from 900 px beside the photo at the stage's right, narrower windows have it over the photo, and a
 * phone has it as a sheet from the bottom. It scrolls inside itself.
 */
export function InfoCard({ assetId, slug, writer, faces, onClose }: { assetId: string; slug: string; writer: boolean; faces: readonly AssetFace[]; onClose(): void }) {
  const heading = useId();
  return (
    <aside
      aria-labelledby={heading}
      className="absolute top-1 right-3 bottom-1 z-10 flex w-74 max-w-[calc(100%-1.5rem)] flex-col overflow-hidden rounded-[14px] bg-group text-ink rail:max-side:shadow-panel max-rail:top-auto max-rail:right-0 max-rail:bottom-0 max-rail:left-0 max-rail:max-h-[62%] max-rail:w-auto max-rail:max-w-none max-rail:rounded-t-[18px] max-rail:rounded-b-none max-rail:shadow-panel"
    >
      <header className="relative flex min-h-12 flex-none items-center pr-14 pl-3.5 rail:pointer-fine:min-h-11">
        <h2 id={heading} className="m-0 text-base">
          {t("viewer.info")}
        </h2>
        <button
          type="button"
          aria-label={t("viewer.closeInfo")}
          title={t("viewer.closeInfo")}
          onClick={onClose}
          className="absolute top-1/2 right-1 inline-flex size-11 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full border-0 bg-transparent text-muted hover:bg-hover hover:text-ink rail:pointer-fine:right-2.5 rail:pointer-fine:size-7"
        >
          <CloseIcon size={16} />
        </button>
      </header>
      <div className="flex min-h-0 flex-auto flex-col gap-3 overflow-y-auto px-3.5 pb-3.5">
        <Details assetId={assetId} slug={slug} writer={writer} faces={faces} />
      </div>
    </aside>
  );
}
