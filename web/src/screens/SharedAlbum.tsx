import { Link } from "@tanstack/react-router";
import { useCallback } from "react";
import { ApiError } from "../api/client";
import { useSharedAlbum } from "../api/queries";
import { t } from "../i18n";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { BackIcon } from "../ui";
import { Grid } from "./collection/Grid";

/** One album shown to this account: title, count and a grid with nothing to select or change. Read by album id; no library route is asked. */
export function SharedAlbum({ albumId }: { albumId: string }) {
  const query = useSharedAlbum(albumId);
  const link = useCallback((id: string) => ({ to: "/shared/$albumId/$assetId", params: { albumId, assetId: id } }), [albumId]);
  if (query.data === undefined) {
    if (query.error instanceof ApiError && query.error.kind === "answer" && query.error.status === 404) return <NotFound />;
    return query.isError ? <ErrorPage error={query.error} onRetry={() => void query.refetch()} /> : <LoadingPage />;
  }
  const album = query.data;
  const heading = (
    <div className="flex flex-col items-start gap-1 px-4 pt-4 pb-1">
      <Link to="/shared" className="inline-flex min-h-11 items-center gap-1 text-muted hover:underline">
        <BackIcon size={18} />
        {t("collections.backToShared")}
      </Link>
      <h1 translate="no" className="m-0 min-w-0 break-words text-2xl font-semibold">
        {album.title}
      </h1>
      <p data-format className="m-0 text-muted">
        {t("collections.items", { count: album.count })}
      </p>
    </div>
  );
  return (
    <Grid
      slug=""
      filter={{ shared: albumId }}
      scope={{ key: `shared:${albumId}`, slug: "", writer: false }}
      title={heading}
      empty={t("collections.emptyShared")}
      link={link}
    />
  );
}
