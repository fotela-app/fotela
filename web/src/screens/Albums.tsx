import { Link, useNavigate, useRouterState } from "@tanstack/react-router";
import { type ReactNode, useEffect, useState } from "react";
import { useAlbums, useOp } from "../api/queries";
import type { Item } from "../api/shapes";
import { opId } from "../api/opId";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { AddIcon, AlbumIcon, Button, capsule, Dialog, Field, inputClass, tool } from "../ui";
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

/** A grid of covers: two columns on a phone, else as many of 178 px or more as fit. */
export const COVERS =
  "m-0 grid list-none grid-cols-2 gap-x-3 gap-y-4.5 p-0 rail:grid-cols-[repeat(auto-fill,minmax(178px,1fr))] rail:gap-x-4.5 rail:gap-y-5.5";

/** The link of a cover. */
export const COVER_LINK = "group flex min-w-0 flex-col gap-1.75 rounded-[10px] no-underline focus-visible:outline-offset-4";

/** What a cover's link holds: a square picture, the title under it, and a line of `children` with a dot between each two. */
export function Cover({ cover, title, children }: { cover: Item | undefined; title: string; children: ReactNode }) {
  return (
    <>
      <span className="relative block aspect-square w-full overflow-hidden rounded-[10px] bg-tile">
        {cover?.thumb ? (
          <img src={`/t/${encodeURIComponent(cover.id)}/256?v=${encodeURIComponent(cover.version)}`} alt="" className="absolute inset-0 size-full object-cover" />
        ) : (
          <span className="absolute inset-0 flex items-center justify-center text-muted">
            <AlbumIcon size={36} />
          </span>
        )}
      </span>
      <span className="flex min-w-0 flex-col">
        <span translate="no" className="line-clamp-2 min-w-0 font-semibold break-words group-hover:underline">
          {title}
        </span>
        <span data-format className="flex min-w-0 flex-wrap text-xs text-muted [&>*+*]:before:px-1 [&>*+*]:before:content-['·']">
          {children}
        </span>
      </span>
    </>
  );
}

/**
 * The albums of a library, under the library's toolbar with "Albums" in it as the library has its dates: a grid of
 * square covers, each with its title, how many photos it holds and whether it is shared.
 */
export function Albums({ slug, writer }: { slug: string; writer: boolean }) {
  const query = useAlbums(slug);
  const albums = query.data;
  const [making, setMaking] = useState(false);
  const navigate = useNavigate();
  const asked = useRouterState({ select: (state) => state.location.state.newAlbum === true });
  // Opened as the page is drawn, each time the asking appears.
  const [wasAsked, setWasAsked] = useState(false);
  if (asked !== wasAsked) {
    setWasAsked(asked);
    if (asked && writer) setMaking(true);
  }
  // Asked for once: the entry's state no longer says it, so that Back or a reload does not open the dialog again.
  useEffect(() => {
    if (asked) void navigate({ to: "/albums/$slug", params: { slug }, replace: true, state: (was) => ({ ...was, newAlbum: false }) });
  }, [asked, slug, navigate]);
  return (
    <main>
      <Toolbar
        slug={slug}
        sized={false}
        onTop={noTop}
        heading={{
          title: t("collections.albums"),
          actions: writer ? (
            <div className={capsule}>
              <button type="button" onClick={() => setMaking(true)} aria-label={t("organise.newAlbum")} title={t("organise.newAlbum")} className={tool}>
                <AddIcon size={18} />
              </button>
            </div>
          ) : undefined,
        }}
      />
      <div className="px-3.5 pt-2 pb-8 rail:px-5">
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
        ) : albums.length === 0 ? (
          <div className="flex flex-col items-center gap-1 py-16 text-center text-muted">
            <p className="m-0">{t("collections.emptyAlbums")}</p>
            {writer ? <p className="m-0">{t("collections.emptyAlbumsHow")}</p> : null}
          </div>
        ) : (
          <ul className={COVERS}>
            {albums.map((album) => (
              <li key={album.album_id} className="min-w-0">
                <Link to="/albums/$slug/$albumId" params={{ slug, albumId: album.album_id }} className={COVER_LINK}>
                  <Cover cover={album.cover} title={album.title}>
                    <span>{t("collections.items", { count: album.count })}</span>
                    {album.shared ? <span>{t("collections.sharedMark")}</span> : null}
                  </Cover>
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
