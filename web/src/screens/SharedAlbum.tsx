import { Link } from "@tanstack/react-router";
import { useCallback } from "react";
import { ApiError } from "../api/client";
import { useSharedAlbum } from "../api/queries";
import { t } from "../i18n";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { BackIcon, capsule, circle, DownloadIcon, type Heading, tool } from "../ui";
import { Grid } from "./collection/Grid";

/** One album shown to this account: its title and Download in the toolbar, its count under it, and a grid with nothing to select or change. Read by album id; no library route is asked. */
export function SharedAlbum({ albumId }: { albumId: string }) {
  const query = useSharedAlbum(albumId);
  const link = useCallback((id: string) => ({ to: "/shared/$albumId/$assetId", params: { albumId, assetId: id } }), [albumId]);
  if (query.data === undefined) {
    if (query.error instanceof ApiError && query.error.kind === "answer" && query.error.status === 404) return <NotFound />;
    return query.isError ? <ErrorPage error={query.error} onRetry={() => void query.refetch()} /> : <LoadingPage />;
  }
  const album = query.data;
  const heading: Heading = {
    title: album.title,
    translate: false,
    subtitle: t("collections.items", { count: album.count }),
    back: (
      <Link to="/shared" aria-label={t("collections.backToShared")} title={t("collections.backToShared")} className={circle}>
        <BackIcon size={18} />
      </Link>
    ),
    actions:
      album.count > 0 ? (
        <div className={capsule}>
          <a href={`/api/v1/albums/${encodeURIComponent(albumId)}/archive`} download aria-label={t("collections.downloadAlbum")} title={t("collections.downloadAlbum")} className={tool}>
            <DownloadIcon size={18} />
          </a>
        </div>
      ) : undefined,
  };
  return (
    <Grid
      slug=""
      filter={{ shared: albumId }}
      scope={{ key: `shared:${albumId}`, slug: "", writer: false }}
      heading={heading}
      empty={t("collections.emptyShared")}
      link={link}
    />
  );
}
