import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useAlbums, useOp } from "../api/queries";
import { opId } from "../api/opId";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { AddIcon, AlbumIcon, Button, Dialog, Field, inputClass, SharedIcon } from "../ui";
import { CollectionHeading, headingAction } from "./collection/Heading";
import { GUTTER } from "./timeline/layout";
import { Toolbar } from "./timeline/Toolbar";

/** The title of an album as typed: trimmed, at least one and at most 200 characters, or the reason it is not. */
export function checkTitle(title: string): { title: string } | { invalid: string } {
  const trimmed = title.trim();
  const length = Array.from(trimmed).length;
  if (length < 1) return { invalid: t("organise.titleRequired") };
  if (length > 200) return { invalid: t("organise.titleTooLong") };
  return { title: trimmed };
}

/** A dialog with a title field (an album's, unless `label` and `check` say otherwise): what `submit` does with the trimmed title. */
export function TitleDialog({
  heading,
  initial,
  action,
  pending,
  error,
  submit,
  onClose,
  label = t("collections.albumTitle"),
  check = checkTitle,
}: {
  heading: string;
  initial: string;
  action: string;
  pending: boolean;
  error: unknown;
  submit(title: string): Promise<unknown>;
  onClose(): void;
  label?: string;
  check?: (title: string) => { title: string } | { invalid: string };
}) {
  const [title, setTitle] = useState(initial);
  const [invalid, setInvalid] = useState<string | null>(null);
  async function send(event: React.FormEvent) {
    event.preventDefault();
    const checked = check(title);
    if ("invalid" in checked) return setInvalid(checked.invalid);
    setInvalid(null);
    try {
      await submit(checked.title);
    } catch {
      // the error shows under the form
    }
  }
  return (
    <Dialog title={heading} onClose={onClose}>
      <form onSubmit={(event) => void send(event)} className="mt-4 flex flex-col gap-3" noValidate>
        <Field label={label} error={invalid}>
          {(props) => <input {...props} className={inputClass} value={title} onChange={(event) => setTitle(event.target.value)} />}
        </Field>
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={pending}>
            {action}
          </Button>
        </div>
        <ErrorText error={error} />
      </form>
    </Dialog>
  );
}

function NewAlbum({ slug, onClose }: { slug: string; onClose(): void }) {
  const op = useOp(slug);
  const navigate = useNavigate();
  // Made once per opening, kept on a retry.
  const [albumId] = useState(() => opId());
  return (
    <TitleDialog
      heading={t("organise.newAlbum")}
      initial=""
      action={t("organise.create")}
      pending={op.isPending}
      error={op.error}
      onClose={onClose}
      submit={async (title) => {
        await op.mutateAsync({ op: "album.create", args: { album_id: albumId, title } });
        await navigate({ to: "/albums/$slug/$albumId", params: { slug, albumId } });
      }}
    />
  );
}

/** The toolbar of the albums is told where the list starts: nothing is placed under it. */
const noTop = () => {};

/**
 * The albums of a library, under the library's toolbar with "Albums" in it as the library has its dates: a grid of
 * square covers at the photos' edges, each with its title, how many photos it holds and whether it is shared.
 */
export function Albums({ slug, writer }: { slug: string; writer: boolean }) {
  const query = useAlbums(slug);
  const albums = query.data;
  const [making, setMaking] = useState(false);
  return (
    <main>
      <Toolbar slug={slug} sized={false} gutter={GUTTER} onTop={noTop}>
        <CollectionHeading
          title={t("collections.albums")}
          actions={
            writer ? (
              <button type="button" onClick={() => setMaking(true)} className={headingAction("go")}>
                <AddIcon size={18} />
                {t("organise.newAlbum")}
              </button>
            ) : undefined
          }
        />
      </Toolbar>
      <div className={`${GUTTER} pt-1 pb-8`}>
        {albums === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-start gap-4 py-4">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <p aria-busy="true" className="m-0 py-16 text-center text-muted">
              {t("common.loading")}
            </p>
          )
        ) : albums.length === 0 ? (
          <div className="flex flex-col items-center gap-1 py-16 text-center">
            <p className="m-0">{t("collections.emptyAlbums")}</p>
            {writer ? <p className="m-0 text-muted">{t("collections.emptyAlbumsHow")}</p> : null}
          </div>
        ) : (
          <ul
            className="m-0 grid list-none gap-x-4 gap-y-6 p-0 rail:gap-x-5 rail:gap-y-8"
            style={{ gridTemplateColumns: "repeat(auto-fill, minmax(min(176px, calc(50% - 0.5rem)), 1fr))" }}
          >
            {albums.map((album) => (
              <li key={album.album_id} className="min-w-0">
                <Link
                  to="/albums/$slug/$albumId"
                  params={{ slug, albumId: album.album_id }}
                  className="group flex min-w-0 flex-col gap-2.5 rounded-lg no-underline focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-accent"
                >
                  <span className="relative block aspect-square w-full overflow-hidden rounded-lg bg-tile">
                    {album.cover?.thumb ? (
                      <img
                        src={`/t/${encodeURIComponent(album.cover.id)}/256?v=${encodeURIComponent(album.cover.version)}`}
                        alt=""
                        className="absolute inset-0 size-full object-cover transition-[filter,transform] duration-300 ease-out group-hover:scale-[1.025] group-hover:brightness-[1.06]"
                      />
                    ) : (
                      <span className="absolute inset-0 flex items-center justify-center text-muted/60">
                        <AlbumIcon size={36} />
                      </span>
                    )}
                  </span>
                  <span className="flex min-w-0 flex-col gap-0.5">
                    <span translate="no" className="line-clamp-2 min-w-0 font-semibold break-words group-hover:underline">
                      {album.title}
                    </span>
                    <span data-format className="flex min-w-0 items-center gap-1.5 text-sm text-muted">
                      <span>{t("collections.items", { count: album.count })}</span>
                      {album.shared ? (
                        <span className="inline-flex items-center gap-1 before:opacity-60 before:content-['·']">
                          <SharedIcon size={14} />
                          {t("collections.sharedMark")}
                        </span>
                      ) : null}
                    </span>
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </div>
      {making ? <NewAlbum slug={slug} onClose={() => setMaking(false)} /> : null}
    </main>
  );
}
