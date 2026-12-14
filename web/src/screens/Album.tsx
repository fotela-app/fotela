import { Link, useNavigate } from "@tanstack/react-router";
import { useCallback, useState } from "react";
import { ApiError } from "../api/client";
import { useAlbums, useCollection, useOp, useWaiting } from "../api/queries";
import { formatInstant, language, t } from "../i18n";
import { Waiting } from "../organise/Waiting";
import { ShareDialog } from "../organise/ShareDialog";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { BackIcon, Button, Dialog } from "../ui";
import { TitleDialog } from "./Albums";
import { Grid } from "./collection/Grid";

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

/** One album: its title and count, rename and delete for a writer, and its photos in a grid that can be selected in. */
export function Album({ slug, albumId, writer }: { slug: string; albumId: string; writer: boolean }) {
  const albums = useAlbums(slug);
  // The album as it was when its deletion was asked for: the list read again after it no longer has it, and its
  // photos are not read again (the library would answer 404), until the list of albums is shown.
  const [leaving, setLeaving] = useState<AlbumInfo | null>(null);
  // The grid reads the same collection: the library answers 404 for an album it does not have.
  const photos = useCollection(slug, { album: albumId }, { enabled: leaving === null });
  const waiting = useWaiting(albumId, { enabled: writer });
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
  const heading = (
    <div className="flex flex-col items-start gap-1 px-4 pt-4 pb-1">
      <Link to="/albums/$slug" params={{ slug }} className="inline-flex min-h-11 items-center gap-1 text-muted hover:underline">
        <BackIcon size={18} />
        {t("collections.backToAlbums")}
      </Link>
      <h1 translate="no" className="m-0 min-w-0 break-words text-2xl font-semibold">
        {album.title}
      </h1>
      <p data-format className="m-0 text-muted">
        {t("collections.items", { count: album.count })}
        {writer && (waiting.data?.assets.length ?? 0) > 0 ? `${t("family.dot")}${t("collect.waitingCount", { count: waiting.data?.assets.length ?? 0 })}` : null}
      </p>
      {album.shared === true && (album.people ?? []).length > 0 ? (
        <p className="m-0 text-muted">
          {t("collections.sharedWith", { names: new Intl.ListFormat(language, { type: "conjunction" }).format((album.people ?? []).map((one) => one.name)) })}
        </p>
      ) : (album.people ?? []).length > 0 ? (
        <p className="m-0 text-muted">{t("collections.sharingOff")}</p>
      ) : null}
      {album.changed ? (
        <p data-format className="m-0 text-muted">
          {t("collections.changedBy", { by: album.changed.by, when: formatInstant(album.changed.at) })}
        </p>
      ) : null}
      {album.count > 0 || writer ? (
        <div className="flex flex-wrap gap-2 pt-1">
          {album.count > 0 ? (
            // The same look as a Button, which is a button and so cannot be a link.
            <a
              href={`/api/v1/albums/${encodeURIComponent(albumId)}/archive`}
              download
              className="inline-flex min-h-11 cursor-pointer items-center justify-center gap-2 rounded border border-edge bg-surface px-4 text-base text-ink hover:bg-hover"
            >
              {t("collections.downloadAlbum")}
            </a>
          ) : null}
          {writer ? (
            <>
              <Button onClick={() => setDialog("share")}>{t("collections.share")}</Button>
              <Button onClick={() => setDialog("rename")}>{t("collections.rename")}</Button>
              <Button onClick={() => setDialog("delete")}>{t("collections.delete")}</Button>
            </>
          ) : null}
        </div>
      ) : null}
      {writer ? <Waiting slug={slug} albumId={albumId} /> : null}
    </div>
  );
  return (
    <>
      {leaving === null ? (
        <Grid
          slug={slug}
          filter={{ album: albumId }}
          scope={{ key: `album:${slug}:${albumId}`, slug, writer, all: { album: albumId }, album: { id: albumId, title: album.title } }}
          title={heading}
          empty={t("collections.emptyAlbum")}
          link={link}
        />
      ) : (
        <main>{heading}</main>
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
