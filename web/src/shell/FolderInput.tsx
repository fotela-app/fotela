import { useEffect, useRef, useState } from "react";
import { useFolderDialog, useFolderDialogHere, useFolders } from "../api/queries";
import { t } from "../i18n";
import { BackIcon, Button, Dialog, FolderIcon, inputClass, NextIcon } from "../ui";
import { ErrorText } from "./ErrorText";

/**
 * A folder on the computer the server runs on, for an administrator: its path typed, or chosen in a folder browser of
 * what the server sees (`GET /api/admin/folders`), on any system and from any computer; in a container, the
 * container's folders. Choosing only fills the field.
 */
export function FolderInput({
  value,
  onChange,
  prompt,
  name,
  ...field
}: {
  value: string;
  onChange: (dir: string) => void;
  /** What the folder browser says above its list: which folder is wanted. */
  prompt: string;
  name?: string;
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: true;
}) {
  const [browsing, setBrowsing] = useState(false);
  const start = value.trim();
  return (
    <>
      <div className="flex min-w-0 flex-col gap-2 rail:flex-row">
        <input
          {...field}
          name={name}
          translate="no"
          className={inputClass}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
        />
        <Button className="flex-none" onClick={() => setBrowsing(true)}>
          {t("common.chooseFolder")}
        </Button>
      </div>
      {browsing ? (
        <FolderBrowser
          prompt={prompt}
          start={start === "" ? undefined : start}
          onClose={() => setBrowsing(false)}
          onChosen={(dir) => {
            onChange(dir);
            setBrowsing(false);
          }}
        />
      ) : null}
    </>
  );
}

/**
 * The server's folders, one at a time: the folder shown, the way up, its subfolders, and the roots when there are
 * several (Windows' drives). It starts at `start`, or at the nearest folder above it that is there. When this page is
 * open on the computer the server runs on and that is a Mac (`folder_dialog`), macOS's own dialog is offered too.
 */
function FolderBrowser({
  prompt,
  start,
  onClose,
  onChosen,
}: {
  prompt: string;
  start: string | undefined;
  onClose: () => void;
  onChosen: (dir: string) => void;
}) {
  const [at, setAt] = useState(start);
  const folders = useFolders(at);
  const listing = folders.data;
  // Until the folder clicked has answered (a disk that slept takes seconds), the one before is still listed. The path
  // says where it goes, and nothing can be chosen: it would be the folder before.
  const going = folders.isPlaceholderData;
  return (
    <Dialog title={t("common.foldersTitle")} onClose={onClose}>
      <p className="mt-2 text-muted">{prompt}</p>
      {listing === undefined ? (
        folders.isError ? null : (
          <p className="mt-4 text-muted">{t("common.loading")}</p>
        )
      ) : (
        <div className="mt-4 flex flex-col gap-3.5">
          {listing.roots.length > 1 ? (
            <fieldset className="flex min-w-0 flex-wrap gap-2">
              <legend className="sr-only">{t("common.foldersRoots")}</legend>
              {listing.roots.map((root) => (
                <Button key={root} className="max-w-full min-w-0 break-all" translate="no" aria-pressed={listing.path.startsWith(root)} onClick={() => setAt(root)}>
                  {root}
                </Button>
              ))}
            </fieldset>
          ) : null}
          <div className="flex items-baseline gap-3 rounded-[11px] bg-field px-3.5 py-2">
            <p translate="no" lang="en" className="min-w-0 flex-1 font-semibold break-all">
              {going ? at : listing.path}
            </p>
            {going ? <output className="flex-none text-sm text-muted">{t("common.loading")}</output> : null}
          </div>
          {listing.parent !== null ? (
            <Button variant="bare" className="self-start" disabled={going} onClick={() => setAt(listing.parent ?? undefined)}>
              <BackIcon />
              {t("common.foldersUp")}
            </Button>
          ) : null}
          {listing.problem !== null ? (
            <p className="text-danger">
              {t("common.foldersUnreadable")}{" "}
              <span lang="en" translate="no">
                {listing.problem}
              </span>
            </p>
          ) : listing.folders.length === 0 ? (
            <p className="text-muted">{t("common.foldersNone")}</p>
          ) : (
            <ul className="max-h-[min(20rem,40dvh)] overflow-auto rounded-[11px] bg-field">
              {listing.folders.map((folder) => (
                <li key={folder.path} className="border-b border-line last:border-b-0">
                  <button
                    type="button"
                    disabled={going}
                    onClick={() => setAt(folder.path)}
                    className="flex min-h-11 w-full cursor-pointer items-center gap-3 px-3.5 py-2 text-start enabled:hover:bg-hover focus-visible:-outline-offset-2 rail:pointer-fine:min-h-9"
                  >
                    <FolderIcon />
                    <span translate="no" className="min-w-0 flex-1 break-all">
                      {folder.name}
                    </span>
                    <NextIcon />
                  </button>
                </li>
              ))}
            </ul>
          )}
          {listing.truncated ? <p className="text-sm text-muted">{t("common.foldersTooMany")}</p> : null}
        </div>
      )}
      <ErrorText error={folders.error} />
      <MacDialog prompt={prompt} start={listing?.path ?? start} onChosen={onChosen} />
      <div className="mt-4 flex flex-wrap justify-end gap-3">
        <Button onClick={onClose}>{t("common.cancel")}</Button>
        <Button variant="go" disabled={listing === undefined || going} onClick={() => listing && onChosen(listing.path)}>
          {t("common.foldersChoose")}
        </Button>
      </div>
    </Dialog>
  );
}

/**
 * macOS's own folder dialog, opened by the server (`POST /api/admin/folder-dialog`), offered only to a page open on
 * the Mac the server runs on. The browser keeps the keyboard while it is open, so the page says to click it; closing
 * the folder browser closes it.
 */
function MacDialog({ prompt, start, onChosen }: { prompt: string; start: string | undefined; onChosen: (dir: string) => void }) {
  const here = useFolderDialogHere();
  const choose = useFolderDialog();
  const asking = useRef<AbortController | null>(null);
  useEffect(() => () => asking.current?.abort(), []);
  if (!here) return null;
  const open = () => {
    const controller = new AbortController();
    asking.current = controller;
    choose.mutate(start === undefined ? { prompt, signal: controller.signal } : { prompt, start, signal: controller.signal }, {
      onSuccess: (answer) => {
        if (answer?.dir != null) onChosen(answer.dir);
      },
    });
  };
  return (
    <div className="mt-3 flex flex-col gap-1">
      <Button variant="bare" className="self-start" onClick={open} disabled={choose.isPending}>
        {t("common.foldersMacDialog")}
      </Button>
      {choose.isPending ? <output className="text-sm text-muted">{t("common.folderDialogOpen")}</output> : null}
      <ErrorText error={choose.error} />
    </div>
  );
}
