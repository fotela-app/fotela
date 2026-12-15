import { Link } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { useSession, useShared, useSharedSeen } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { LeaveDialog } from "../sharing/LeaveDialog";
import { Button } from "../ui";

const newMark = "rounded-full bg-accent px-2 text-sm text-on-accent";

type Leaving = { kind: "library"; slug: string; name: string } | { kind: "album"; albumId: string; name: string };

/** The libraries and albums shown to this account: what was new when it was opened stays marked while it stays open. */
export function Shared() {
  const query = useShared();
  const session = useSession();
  const seen = useSharedSeen();
  const [wasNew, setWasNew] = useState<ReadonlySet<string> | null>(null);
  const [leaving, setLeaving] = useState<Leaving | null>(null);
  const looked = useRef(false);
  const albums = query.data?.albums;
  const libraries = (query.data?.libraries ?? []).filter((library) => library.level !== "owner");
  const hasAccount = session.data?.account !== undefined;

  useEffect(() => {
    if (query.data === undefined || looked.current || session.isPending) return;
    looked.current = true;
    const fresh = new Set([
      ...query.data.albums.filter((album) => album.new).map((album) => album.album_id),
      ...query.data.libraries.filter((library) => library.new).map((library) => library.slug),
    ]);
    setWasNew(fresh);
    if (hasAccount && fresh.size > 0) seen.mutate();
  }, [query.data, session.isPending, hasAccount, seen]);

  const isNew = (id: string) => wasNew?.has(id) === true;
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
      ) : albums.length === 0 && libraries.length === 0 ? (
        <p className="m-0">{t("collections.sharedEmpty")}</p>
      ) : (
        <>
          {libraries.length > 0 && (
            <section className="flex flex-col gap-3">
              <h2 className="m-0 text-lg font-semibold">{t("shared.libraries")}</h2>
              <ul className="m-0 flex list-none flex-col gap-3 p-0">
                {libraries.map((library) => (
                  <li key={library.slug} className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-2">
                    <span translate="no" className="min-w-0 break-words font-semibold">
                      {library.name}
                    </span>
                    <span className="text-sm text-muted">{library.level === "writer" ? t("shared.canAdd") : t("shared.canView")}</span>
                    {isNew(library.slug) && <span className={newMark}>{t("shared.new")}</span>}
                    <Link to="/photos/$slug" params={{ slug: library.slug }} className="underline">
                      {t("shared.open")}
                    </Link>
                    <Button
                      aria-label={t("shared.leaveNamed", { name: library.name })}
                      onClick={() => setLeaving({ kind: "library", slug: library.slug, name: library.name })}
                    >
                      {t("shared.leave")}
                    </Button>
                  </li>
                ))}
              </ul>
            </section>
          )}
          {albums.length > 0 && (
            <section className="flex flex-col gap-3">
              <h2 className="m-0 text-lg font-semibold">{t("shared.albums")}</h2>
              <ul
                className="m-0 grid list-none gap-x-5 gap-y-7 p-0"
                style={{ gridTemplateColumns: "repeat(auto-fill, minmax(min(250px, 100%), 1fr))" }}
              >
                {albums.map((album) => (
                  <li key={album.album_id} className="flex min-w-0 flex-col items-start gap-2">
                    <Link to="/shared/$albumId" params={{ albumId: album.album_id }} className="flex min-w-0 max-w-full flex-col gap-2 self-stretch hover:underline">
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
                      {isNew(album.album_id) && <span className={`self-start ${newMark}`}>{t("shared.new")}</span>}
                    </Link>
                    <Button
                      aria-label={t("shared.leaveNamed", { name: album.title })}
                      onClick={() => setLeaving({ kind: "album", albumId: album.album_id, name: album.title })}
                    >
                      {t("shared.leave")}
                    </Button>
                  </li>
                ))}
              </ul>
            </section>
          )}
        </>
      )}
      {leaving !== null && <LeaveDialog {...leaving} onClose={() => setLeaving(null)} />}
    </main>
  );
}
