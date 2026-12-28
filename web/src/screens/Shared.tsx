import { Link } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { useSession, useShared, useSharedSeen } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { LeaveDialog } from "../sharing/LeaveDialog";
import { Button, PageBar, Pill, Row, Rows } from "../ui";
import { Cover, COVER_LINK, COVERS } from "./Albums";

/** A link that looks as a plain button does, at a row's end. */
const openLink =
  "inline-flex min-h-11 items-center rounded-full bg-pressed px-3.25 font-medium text-ink no-underline hover:bg-[linear-gradient(var(--hover),var(--hover))] rail:pointer-fine:min-h-7";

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
    <main>
      <PageBar heading={{ title: t("shell.shared") }} />
      <div className="flex flex-col gap-5.5 px-3.5 pt-2 pb-8 rail:px-5">
        {albums === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-center gap-3 py-16 text-center text-muted">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <p aria-busy="true" className="m-0 py-16 text-center text-muted">
              {t("common.loading")}
            </p>
          )
        ) : albums.length === 0 && libraries.length === 0 ? (
          <p className="m-0 py-16 text-center text-muted">{t("collections.sharedEmpty")}</p>
        ) : (
          <>
            {libraries.length > 0 && (
              <section className="flex max-w-[640px] flex-col gap-1.5">
                <h2 className="m-0 px-1">{t("shared.libraries")}</h2>
                <Rows list>
                  {libraries.map((library) => (
                    <li key={library.slug}>
                      <Row head label={<span translate="no">{library.name}</span>} hint={library.level === "writer" ? t("shared.canAdd") : t("shared.canView")}>
                        {isNew(library.slug) && <Pill tone="busy">{t("shared.new")}</Pill>}
                        <Link to="/photos/$slug" params={{ slug: library.slug }} className={openLink}>
                          {t("shared.open")}
                        </Link>
                        <Button
                          aria-label={t("shared.leaveNamed", { name: library.name })}
                          onClick={() => setLeaving({ kind: "library", slug: library.slug, name: library.name })}
                        >
                          {t("shared.leave")}
                        </Button>
                      </Row>
                    </li>
                  ))}
                </Rows>
              </section>
            )}
            {albums.length > 0 && (
              <section className="flex flex-col gap-2.5">
                <h2 className="m-0">{t("shared.albums")}</h2>
                <ul className={COVERS}>
                  {albums.map((album) => (
                    <li key={album.album_id} className="flex min-w-0 flex-col items-start gap-2">
                      <Link to="/shared/$albumId" params={{ albumId: album.album_id }} className={`${COVER_LINK} self-stretch`}>
                        <Cover cover={album.cover} title={album.title}>
                          <span>{t("collections.items", { count: album.count })}</span>
                          {isNew(album.album_id) && <span className="font-semibold text-tint-ink">{t("shared.new")}</span>}
                        </Cover>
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
      </div>
      {leaving !== null && <LeaveDialog {...leaving} onClose={() => setLeaving(null)} />}
    </main>
  );
}
