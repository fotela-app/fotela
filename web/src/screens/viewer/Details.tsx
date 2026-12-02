import { Link } from "@tanstack/react-router";
import { useState, type ReactNode } from "react";
import { useAlbums, useAsset, useLibraries, useOp, useTags } from "../../api/queries";
import type { Asset } from "../../api/shapes";
import { formatBytes, formatCoordinate, formatMoment, formatOffset, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, CloseIcon, inputClass } from "../../ui";
import { typeLabel } from "../timeline/groups";
import { EditDetails } from "./EditDetails";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <dt className="text-sm text-muted">{label}</dt>
      <dd className="m-0 min-w-0 break-words">{children}</dd>
    </div>
  );
}

const Text = ({ children }: { children: ReactNode }) => <span translate="no">{children}</span>;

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
    <Row label={t("viewer.tags")}>
      <ul className="m-0 flex list-none flex-wrap gap-1 p-0">
        {asset.tags.map((one) => (
          <li key={one} className="inline-flex items-center gap-1 rounded bg-tint px-2 text-tint-ink">
            <Text>{one}</Text>
            {writer ? (
              <button
                type="button"
                aria-label={t("viewer.removeTag", { tag: one })}
                title={t("viewer.removeTag", { tag: one })}
                disabled={op.isPending}
                onClick={() => void send("tag.remove", one).catch(() => {})}
                className="-my-2 inline-flex size-11 cursor-pointer items-center justify-center border-0 bg-transparent text-inherit disabled:opacity-45"
              >
                <CloseIcon size={16} />
              </button>
            ) : null}
          </li>
        ))}
      </ul>
      {writer ? (
        <form onSubmit={(event) => void add(event)} className="mt-2 flex gap-2">
          <input
            aria-label={t("viewer.addTag")}
            aria-invalid={invalid !== null ? true : undefined}
            list={`tags-${asset.id}`}
            className={`${inputClass} min-w-0 flex-1`}
            value={tag}
            onChange={(event) => setTag(event.target.value)}
          />
          <datalist id={`tags-${asset.id}`} translate="no">
            {known.data?.map((one) => <option key={one.name} value={one.name}>{one.name}</option>)}
          </datalist>
          <Button type="submit" disabled={op.isPending}>
            {t("viewer.add")}
          </Button>
        </form>
      ) : null}
      {invalid !== null ? (
        <p role="alert" className="text-danger">
          {invalid}
        </p>
      ) : null}
      <ErrorText error={op.error} />
    </Row>
  );
}

function Lines({ asset, library, slug, writer, onEdit }: { asset: Asset; library: string | undefined; slug: string; writer: boolean; onEdit(): void }) {
  const albums = useAlbums(slug, { enabled: asset.albums.length > 0 });
  const albumNames = asset.albums.flatMap((id) => {
    const title = albums.data?.find((one) => one.album_id === id)?.title;
    return title === undefined ? [] : [{ id, title }];
  });
  const moment = asset.captured === undefined ? null : formatMoment(asset.captured);
  const primary = asset.files.find((file) => file.role === "primary") ?? asset.files[0];
  const others = asset.files.filter((file) => file !== primary);
  const format = typeLabel(asset);
  const camera = [asset.camera_make, asset.camera_model].filter((part) => part !== undefined);
  const size =
    asset.width !== undefined && asset.height !== undefined
      ? t("viewer.size", { width: asset.width, height: asset.height })
      : null;
  return (
    <div className="flex flex-col gap-4">
      <dl className="m-0 flex flex-col gap-4">
        {moment !== null && asset.captured !== undefined ? (
          <Row label={t("viewer.taken")}>
            <time dateTime={asset.captured}>{moment}</time>
            {asset.captured_offset_min !== undefined ? (
              <>
                {" "}
                <span data-format>{formatOffset(asset.captured_offset_min)}</span>
              </>
            ) : null}
          </Row>
        ) : null}
        {camera.length > 0 ? (
          <Row label={t("viewer.camera")}>
            {camera.map((part, index) => (
              <span key={index}>
                {index > 0 ? " " : ""}
                <Text>{part}</Text>
              </span>
            ))}
          </Row>
        ) : null}
        {asset.name !== undefined || size !== null || primary !== undefined ? (
          <Row label={t("viewer.file")}>
            <div className="flex flex-wrap gap-x-2">
              {asset.name !== undefined ? <Text>{asset.name}</Text> : null}
              {size !== null ? <span data-format>{size}</span> : null}
              {primary !== undefined ? <span data-format>{formatBytes(primary.size)}</span> : null}
            </div>
          </Row>
        ) : null}
        <Row label={t("viewer.type")}>
          <span translate={format === null ? undefined : "no"}>{format ?? t("viewer.video")}</span>
        </Row>
        {library !== undefined ? (
          <Row label={t("viewer.library")}>
            <Text>{library}</Text>
          </Row>
        ) : null}
        {asset.gps !== undefined ? (
          <Row label={t("viewer.place")}>
            <span data-format>
              {t("viewer.placeValue", { lat: formatCoordinate(asset.gps.lat), lon: formatCoordinate(asset.gps.lon) })}
            </span>
          </Row>
        ) : null}
        {albumNames.length > 0 ? (
          <Row label={t("viewer.albums")}>
            <ul className="m-0 flex list-none flex-wrap gap-1 p-0">
              {albumNames.map(({ id, title }) => (
                <li key={id} className="rounded bg-tint px-2 text-tint-ink">
                  <Link to="/albums/$slug/$albumId" params={{ slug, albumId: id }} className="inline-flex min-h-11 items-center hover:underline">
                    <Text>{title}</Text>
                  </Link>
                </li>
              ))}
            </ul>
          </Row>
        ) : null}
        {asset.tags.length > 0 || writer ? <Tags key={asset.id} asset={asset} slug={slug} writer={writer} /> : null}
        {asset.description !== undefined ? (
          <Row label={t("viewer.description")}>
            <span translate="no" className="whitespace-pre-line">
              {asset.description}
            </span>
          </Row>
        ) : null}
        {asset.title !== undefined ? (
          <Row label={t("viewer.title")}>
            <Text>{asset.title}</Text>
          </Row>
        ) : null}
        {asset.favorite ? <Row label={t("viewer.favourite")}>{t("viewer.yes")}</Row> : null}
        {others.length > 0 ? (
          <Row label={t("viewer.otherFiles")}>
            <ul className="m-0 flex list-none flex-col gap-1 p-0">
              {others.map((file) => (
                <li key={file.content_hash} className="flex flex-wrap gap-x-2">
                  <Text>{file.name ?? file.mime}</Text>
                  <span data-format>{formatBytes(file.size)}</span>
                </li>
              ))}
            </ul>
          </Row>
        ) : null}
      </dl>
      {writer ? (
        <div>
          <Button onClick={onEdit}>{t("viewer.edit")}</Button>
        </div>
      ) : null}
    </div>
  );
}

/** The details of one asset, read only while this is shown; a writer can change its tags, title, description and capture time. */
export function Details({ assetId, slug, writer }: { assetId: string; slug: string; writer: boolean }) {
  const query = useAsset(assetId);
  const [editing, setEditing] = useState<string | null>(null);
  const libraries = useLibraries();
  const library = libraries.data?.find((one) => one.slug === slug)?.name;
  // What was read stays when reading it again fails.
  if (query.data === undefined) {
    return query.isError ? (
      <div className="flex flex-col items-start gap-4">
        <ErrorText error={query.error} />
        <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
      </div>
    ) : (
      <p aria-busy="true" className="m-0 text-muted">
        {t("common.loading")}
      </p>
    );
  }
  if (writer && editing === assetId) {
    return <EditDetails asset={query.data} slug={slug} onDone={() => setEditing(null)} />;
  }
  return <Lines asset={query.data} library={library} slug={slug} writer={writer} onEdit={() => setEditing(assetId)} />;
}
