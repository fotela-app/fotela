import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useAlbums, useOp } from "../api/queries";
import { opId } from "../api/opId";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { AddIcon, Button, Dialog, Field, inputClass } from "../ui";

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

/** The albums of a library as a grid of covers, each with its title and how many photos it holds. */
export function Albums({ slug, writer }: { slug: string; writer: boolean }) {
  const query = useAlbums(slug);
  const albums = query.data;
  const [making, setMaking] = useState(false);
  return (
    <main className="mx-auto flex max-w-6xl flex-col gap-4 p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="m-0 text-2xl font-semibold">{t("collections.albums")}</h1>
        {writer ? (
          <Button variant="go" onClick={() => setMaking(true)}>
            <AddIcon />
            {t("organise.newAlbum")}
          </Button>
        ) : null}
      </div>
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
        <div className="flex flex-col gap-1">
          <p className="m-0">{t("collections.emptyAlbums")}</p>
          {writer ? <p className="m-0 text-muted">{t("collections.emptyAlbumsHow")}</p> : null}
        </div>
      ) : (
        <ul
          className="m-0 grid list-none gap-x-5 gap-y-7 p-0"
          style={{ gridTemplateColumns: "repeat(auto-fill, minmax(min(250px, 100%), 1fr))" }}
        >
          {albums.map((album) => (
            <li key={album.album_id} className="min-w-0">
              <Link to="/albums/$slug/$albumId" params={{ slug, albumId: album.album_id }} className="flex min-w-0 flex-col gap-2 hover:underline">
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
                {album.shared ? <span className="text-sm text-muted">{t("collections.sharedMark")}</span> : null}
              </Link>
            </li>
          ))}
        </ul>
      )}
      {making ? <NewAlbum slug={slug} onClose={() => setMaking(false)} /> : null}
    </main>
  );
}
