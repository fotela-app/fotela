import { Link, useNavigate } from "@tanstack/react-router";
import { useCallback, useState } from "react";
import { ApiError } from "../api/client";
import { useAlbums, useCollection, useOp, useWaiting } from "../api/queries";
import { formatInstant, language, t } from "../i18n";
import { Waiting } from "../organise/Waiting";
import { ShareDialog } from "../organise/ShareDialog";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { useWide } from "../shell/useWide";
import { BackIcon, Button, capsule, circle, Dialog, DotsIcon, DownloadIcon, type Heading, PencilIcon, SharedIcon, tool, TrashIcon } from "../ui";
import { TitleDialog } from "./Albums";
import { Grid } from "./collection/Grid";
import { CollectionFacts, FACTS } from "./collection/Heading";
import { Toolbar } from "./timeline/Toolbar";
import { usePlace } from "../upload/place";
import { Menu, menuEntry } from "./viewer/Menu";

type AlbumInfo = NonNullable<ReturnType<typeof useAlbums>["data"]>[number];

function RenameAlbum({ slug, albumId, title, onClose }: { slug: string; albumId: string; title: string; onClose(): void }) {
  const op = useOp(slug);
  return (
    <TitleDialog
      heading={t("collections.renameAlbum")}
      initial={title}
      action={t("collections.rename")}
      pending={op.isPending}
      error={op.error}
      onClose={onClose}
      submit={async (title) => {
        await op.mutateAsync({ op: "album.rename", args: { album_id: albumId, title } });
        onClose();
      }}
    />
  );
}

/** `onLeaving(true)` as the album is deleted, `onLeaving(false)` if that fails: until the list is shown the page stays as it was. */
function DeleteAlbum({
  slug,
  albumId,
  title,
  onLeaving,
  onClose,
}: {
  slug: string;
  albumId: string;
  title: string;
  onLeaving(leaving: boolean): void;
  onClose(): void;
}) {
  const op = useOp(slug);
  const navigate = useNavigate();
  async function remove() {
    onLeaving(true);
    try {
      await op.mutateAsync({ op: "album.delete", args: { album_id: albumId } });
    } catch {
      onLeaving(false);
      return; // the error shows under the question
    }
    await navigate({ to: "/albums/$slug", params: { slug } });
  }
  return (
    <Dialog title={t("collections.deleteAlbum")} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        <p className="m-0 break-words">{t("collections.deleteAsk", { title })}</p>
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="bad" disabled={op.isPending} onClick={() => void remove()}>
            {t("collections.delete")}
          </Button>
        </div>
        <ErrorText error={op.error} />
      </div>
    </Dialog>
  );
}

/** The toolbar of an album being deleted is told where the photos start: there are none to place. */
const noTop = () => {};

/**
 * One album: its title in the toolbar with what is known of it (count, guests' photos waiting, who sees it, who changed
 * it last; under the toolbar on a phone), Download, and for a writer Share and a menu of Rename and Delete; and its
 * photos in a grid that can be selected in.
 */
export function Album({ slug, albumId, writer }: { slug: string; albumId: string; writer: boolean }) {
  const albums = useAlbums(slug);
  const place = usePlace();
  const wide = useWide();
  // The album as it was when its deletion was asked for: the list read again after it no longer has it, and its
  // photos and waiting files are not read again (the library would answer 404), until the list of albums is shown.
  const [leaving, setLeaving] = useState<AlbumInfo | null>(null);
  // The grid reads the same collection: the library answers 404 for an album it does not have.
  const photos = useCollection(slug, { album: albumId }, { enabled: leaving === null });
  const waiting = useWaiting(albumId, { enabled: writer && leaving === null });
  const [dialog, setDialog] = useState<"rename" | "delete" | "share" | null>(null);
  const link = useCallback((id: string) => ({ to: "/albums/$slug/$albumId/$assetId", params: { slug, albumId, assetId: id } }), [slug, albumId]);
  if (albums.data === undefined) {
    return albums.isError ? <ErrorPage error={albums.error} onRetry={() => void albums.refetch()} /> : <LoadingPage />;
  }
  const album = leaving ?? albums.data.find((one) => one.album_id === albumId);
  if (album === undefined) {
    // A list read before the album was made (one just made, one made elsewhere) does not say it is not there: the
    // list being read again does.
    if (albums.isFetching) return <LoadingPage />;
    if (albums.isError) return <ErrorPage error={albums.error} onRetry={() => void albums.refetch()} />;
    return <NotFound />;
  }
  if (leaving === null && photos.error instanceof ApiError && photos.error.kind === "answer" && photos.error.status === 404) return <NotFound />;
  const people = album.people ?? [];
  const waitingCount = writer ? (waiting.data?.assets.length ?? 0) : 0;
  const archive = album.count > 0 ? `/api/v1/albums/${encodeURIComponent(albumId)}/archive` : null;
  const facts = [
    t("collections.items", { count: album.count }),
    waitingCount > 0 && t("collect.waitingCount", { count: waitingCount }),
    album.shared === true && people.length > 0
      ? t("collections.sharedWith", { names: new Intl.ListFormat(language, { type: "conjunction" }).format(people.map((one) => one.name)) })
      : people.length > 0 && t("collections.sharingOff"),
    album.changed !== undefined && t("collections.changedBy", { by: album.changed.by, when: formatInstant(album.changed.at) }),
  ];
  const heading: Heading = {
    title: album.title,
    translate: false,
    subtitle: wide ? <CollectionFacts facts={facts} /> : undefined,
    back: (
      <Link to="/albums/$slug" params={{ slug }} aria-label={t("collections.backToAlbums")} title={t("collections.backToAlbums")} className={circle}>
        <BackIcon size={18} />
      </Link>
    ),
    actions:
      writer || archive !== null ? (
        <div className={capsule}>
          {writer ? (
            <button type="button" onClick={() => setDialog("share")} aria-label={t("collections.share")} title={t("collections.share")} className={tool}>
              <SharedIcon size={18} />
            </button>
          ) : null}
          {/* A writer's phone has it in the menu, so that the title keeps its room. */}
          {archive !== null && (wide || !writer) ? (
            <a href={archive} download aria-label={t("collections.downloadAlbum")} title={t("collections.downloadAlbum")} className={tool}>
              <DownloadIcon size={18} />
            </a>
          ) : null}
          {writer ? (
            <Menu label={t("collections.albumMenu")} icon={<DotsIcon size={18} />} className={tool}>
              {(close) => (
                <>
                  {archive !== null && !wide ? (
                    <a href={archive} download role="menuitem" className={menuEntry} onClick={close}>
                      <DownloadIcon size={18} />
                      {t("collections.downloadAlbum")}
                    </a>
                  ) : null}
                  <button
                    type="button"
                    role="menuitem"
                    className={menuEntry}
                    onClick={() => {
                      close();
                      setDialog("rename");
                    }}
                  >
                    <PencilIcon size={18} />
                    {t("collections.rename")}
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    className={menuEntry.replace("text-ink", "text-danger")}
                    onClick={() => {
                      close();
                      setDialog("delete");
                    }}
                  >
                    <TrashIcon size={18} />
                    {t("collections.delete")}
                  </button>
                </>
              )}
            </Menu>
          ) : null}
        </div>
      ) : undefined,
  };
  const under = (
    <div className={FACTS}>
      {wide ? null : <CollectionFacts facts={facts} wrap />}
      {writer ? <Waiting slug={slug} albumId={albumId} read={leaving === null} /> : null}
    </div>
  );
  return (
    <>
      {leaving === null ? (
        <Grid
          slug={slug}
          filter={{ album: albumId }}
          scope={{ key: `album:${slug}:${albumId}`, slug, writer, all: { album: albumId }, album: { id: albumId, title: album.title } }}
          heading={heading}
          title={under}
          empty={t(place === null ? "collections.emptyAlbum" : "collections.emptyAlbumUpload")}
          link={link}
        />
      ) : (
        <main>
          <Toolbar slug={slug} sized={false} onTop={noTop} heading={heading} />
          {under}
        </main>
      )}
      {dialog === "rename" ? <RenameAlbum slug={slug} albumId={albumId} title={album.title} onClose={() => setDialog(null)} /> : null}
      {dialog === "share" ? <ShareDialog slug={slug} albumId={albumId} onClose={() => setDialog(null)} /> : null}
      {dialog === "delete" ? (
        <DeleteAlbum
          slug={slug}
          albumId={albumId}
          title={album.title}
          onLeaving={(on) => setLeaving(on ? album : null)}
          onClose={() => setDialog(null)}
        />
      ) : null}
    </>
  );
}
