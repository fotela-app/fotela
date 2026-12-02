import { useState } from "react";
import { useAlbums, useOp } from "../api/queries";
import { opId } from "../api/opId";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { AddIcon, Button, Dialog, Field, inputClass } from "../ui";

/** Pick an album or make a new one. */
export function AlbumDialog({
  slug,
  onClose,
  onChosen,
}: {
  slug: string;
  onClose(): void;
  onChosen(album: { album_id: string; title: string }): void;
}) {
  const albums = useAlbums(slug);
  const op = useOp(slug);
  // Made once per opening, kept on a retry.
  const [albumId] = useState(() => opId());
  const [title, setTitle] = useState("");
  const [invalid, setInvalid] = useState<string | null>(null);

  async function create(event: React.FormEvent) {
    event.preventDefault();
    const trimmed = title.trim();
    const length = Array.from(trimmed).length;
    if (length < 1) return setInvalid(t("organise.titleRequired"));
    if (length > 200) return setInvalid(t("organise.titleTooLong"));
    setInvalid(null);
    try {
      await op.mutateAsync({ op: "album.create", args: { album_id: albumId, title: trimmed } });
    } catch {
      return; // the error shows under the form
    }
    onChosen({ album_id: albumId, title: trimmed });
  }

  return (
    <Dialog title={t("organise.addToAlbum")} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        {albums.data && albums.data.length > 0 ? (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {albums.data.map((album) => (
              <li key={album.album_id}>
                <Button
                  className="w-full justify-between"
                  onClick={() => onChosen({ album_id: album.album_id, title: album.title })}
                >
                  <span translate="no" className="min-w-0 break-words text-left">
                    {album.title}
                  </span>
                  <span className="text-muted">{t("common.photos", { count: album.count })}</span>
                </Button>
              </li>
            ))}
          </ul>
        ) : albums.data ? (
          <p className="text-muted">{t("organise.albumsEmpty")}</p>
        ) : albums.isError ? (
          <ErrorText error={albums.error} />
        ) : (
          <p className="text-muted">{t("organise.albumsLoading")}</p>
        )}
        <form onSubmit={(event) => void create(event)} className="flex flex-col gap-3" noValidate>
          <Field label={t("organise.newAlbum")} error={invalid}>
            {(props) => (
              <input {...props} className={inputClass} value={title} onChange={(event) => setTitle(event.target.value)} />
            )}
          </Field>
          <div className="flex flex-wrap justify-end gap-2">
            <Button onClick={onClose}>{t("common.cancel")}</Button>
            <Button type="submit" variant="go" disabled={op.isPending}>
              <AddIcon />
              {t("organise.create")}
            </Button>
          </div>
          <ErrorText error={op.error} />
        </form>
      </div>
    </Dialog>
  );
}
