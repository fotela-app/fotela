import type { ReactNode } from "react";
import { useAsset, useLibraries } from "../../api/queries";
import type { Asset } from "../../api/shapes";
import { formatBytes, formatCoordinate, formatMoment, formatOffset, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button } from "../../ui";
import { typeLabel } from "../timeline/groups";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <dt className="text-sm text-muted">{label}</dt>
      <dd className="m-0 min-w-0 break-words">{children}</dd>
    </div>
  );
}

const Text = ({ children }: { children: ReactNode }) => <span translate="no">{children}</span>;

function Lines({ asset, library }: { asset: Asset; library: string | undefined }) {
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
      {asset.tags.length > 0 ? (
        <Row label={t("viewer.tags")}>
          <ul className="m-0 flex list-none flex-wrap gap-1 p-0">
            {asset.tags.map((tag) => (
              <li key={tag} className="rounded bg-tint px-2 text-tint-ink">
                <Text>{tag}</Text>
              </li>
            ))}
          </ul>
        </Row>
      ) : null}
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
  );
}

/** The read-only details of one asset; read only while this is shown. */
export function Details({ assetId, slug }: { assetId: string; slug: string }) {
  const query = useAsset(assetId);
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
  return <Lines asset={query.data} library={library} />;
}
