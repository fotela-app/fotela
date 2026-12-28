import { useAlbums, useGroups, useOp, usePeople } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog, Rows } from "../ui";
import { CollectPanel } from "./CollectPanel";

/** Switch an album's sharing on or off, and name or remove the people and groups it is shown to. */
export function ShareDialog({ slug, albumId, onClose }: { slug: string; albumId: string; onClose(): void }) {
  const albums = useAlbums(slug);
  const everyone = usePeople();
  const allGroups = useGroups();
  const op = useOp(slug);
  const album = albums.data?.find((one) => one.album_id === albumId);
  const named = album?.people ?? [];
  const others = (everyone.data ?? []).filter((one) => !named.some((there) => there.account_id === one.account_id));
  const shownGroups = album?.groups ?? [];
  const otherGroups = (allGroups.data ?? []).filter((one) => !shownGroups.some((there) => there.group_id === one.group_id));

  async function send(name: string, args: Record<string, unknown>) {
    try {
      await op.mutateAsync({ op: name, args: { album_id: albumId, ...args } });
    } catch {
      // the error shows under the dialog
    }
  }

  return (
    <Dialog title={t("collections.shareAlbum")} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-3.5">
        <label className="flex min-h-11 items-center gap-3">
          <input
            type="checkbox"
            checked={album?.shared === true}
            disabled={op.isPending}
            onChange={(event) => void send("album.share", { shared: event.target.checked })}
            className="size-5"
          />
          <span>{t("collections.shareSwitch")}</span>
        </label>
        {named.length > 0 ? (
          <Rows list>
            {named.map((one) => (
              <li key={one.account_id} className="flex min-h-11 items-center justify-between gap-2 px-3.5 py-1.5">
                <span translate="no" className="min-w-0 break-words">
                  {one.name}
                </span>
                <Button disabled={op.isPending} aria-label={t("collections.removeNamed", { name: one.name })} onClick={() => void send("album.revoke", { account_id: one.account_id })}>
                  {t("collections.remove")}
                </Button>
              </li>
            ))}
          </Rows>
        ) : null}
        {shownGroups.length > 0 ? (
          <div className="flex flex-col gap-1.5">
            <h3 className="m-0 text-base font-semibold">{t("collections.groupsShown")}</h3>
            <Rows list>
              {shownGroups.map((one) => (
                <li key={one.group_id} className="flex min-h-11 items-center justify-between gap-2 px-3.5 py-1.5">
                  <span translate="no" className="min-w-0 break-words">
                    {one.name}
                  </span>
                  <Button disabled={op.isPending} aria-label={t("collections.removeNamed", { name: one.name })} onClick={() => void send("album.revoke_group", { group_id: one.group_id })}>
                    {t("collections.remove")}
                  </Button>
                </li>
              ))}
            </Rows>
          </div>
        ) : null}
        {others.length > 0 ? (
          <div className="flex flex-col gap-1.5">
            <h3 className="m-0 text-base font-semibold">{t("collections.addPerson")}</h3>
            <Rows list>
              {others.map((one) => (
                <li key={one.account_id} className="flex min-h-11 items-center justify-between gap-2 px-3.5 py-1.5">
                  <span translate="no" className="min-w-0 break-words">
                    {one.name}
                  </span>
                  <Button
                    disabled={op.isPending}
                    aria-label={t("collections.addNamed", { name: one.name })}
                    onClick={() => void send("album.grant", { account_id: one.account_id, level: "reader" })}
                  >
                    {t("collections.add")}
                  </Button>
                </li>
              ))}
            </Rows>
          </div>
        ) : null}
        {otherGroups.length > 0 ? (
          <div className="flex flex-col gap-1.5">
            <h3 className="m-0 text-base font-semibold">{t("collections.addGroup")}</h3>
            <Rows list>
              {otherGroups.map((one) => (
                <li key={one.group_id} className="flex min-h-11 items-center justify-between gap-2 px-3.5 py-1.5">
                  <span translate="no" className="min-w-0 break-words">
                    {one.name}
                  </span>
                  <Button
                    disabled={op.isPending}
                    aria-label={t("collections.addNamed", { name: one.name })}
                    onClick={() => void send("album.grant_group", { group_id: one.group_id, level: "reader" })}
                  >
                    {t("collections.add")}
                  </Button>
                </li>
              ))}
            </Rows>
          </div>
        ) : null}
        <p className="m-0 text-muted">{t("collections.shareMeans")}</p>
        <ErrorText error={op.error} />
        <div className="border-t border-line pt-4">
          <CollectPanel albumId={albumId} />
        </div>
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.close")}</Button>
        </div>
      </div>
    </Dialog>
  );
}
