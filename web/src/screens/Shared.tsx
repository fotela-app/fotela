import { Link } from "@tanstack/react-router";
import { useShared } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";

/** The albums shown to this account, across libraries: cover, title and count, each opening the album by its id. */
export function Shared() {
  const query = useShared();
  const albums = query.data?.albums;
  return (
    <main className="mx-auto flex max-w-6xl flex-col gap-4 p-4">
      <h1 className="m-0 text-2xl font-semibold">{t("shell.shared")}</h1>
      {albums === undefined ? (
        query.isError ? (
          <div className="flex flex-col items-start gap-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        ) : (
          <p aria-busy="true">{t("common.loading")}</p>
        )
      ) : albums.length === 0 ? (
        <p className="m-0">{t("collections.sharedEmpty")}</p>
      ) : (
        <ul
          className="m-0 grid list-none gap-x-5 gap-y-7 p-0"
          style={{ gridTemplateColumns: "repeat(auto-fill, minmax(min(250px, 100%), 1fr))" }}
        >
          {albums.map((album) => (
            <li key={album.album_id} className="min-w-0">
              <Link to="/shared/$albumId" params={{ albumId: album.album_id }} className="flex min-w-0 flex-col gap-2 hover:underline">
                {album.cover?.thumb ? (
                  <img
                    src={`/t/${encodeURIComponent(album.cover.id)}/256?v=${encodeURIComponent(album.cover.version)}`}
                    alt=""
                    className="aspect-[4/3] w-full rounded-md object-cover"
                  />
                ) : (
                  <div className="aspect-[4/3] w-full rounded-md bg-tint" />
                )}
                <span translate="no" className="min-w-0 break-words font-semibold">
                  {album.title}
                </span>
                <span data-format className="text-sm text-muted">
                  {t("collections.items", { count: album.count })}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </main>
  );
}
