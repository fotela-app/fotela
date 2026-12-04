// Settings → Watched folders: what GET /api/watch answers, and adding, changing and removing a folder.
import { type FormEvent, useRef, useState } from "react";
import { useChangeWatch, useLibraries, useWatch } from "../../api/queries";
import type { Library, Skipped, WatchedFolder, WatchState } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Button, Dialog, Field, inputClass } from "../../ui";
import { ConsolePage, Moment, NeedsLogin, OwnPassword, PathAndReason, Said, useLoginOff, wrongPassword } from "./parts";

/**
 * A change the server has made and the list does not show yet: the watcher reads watch.json again after
 * the answer, once the pass under way has ended. The list is read again until it shows it, for a while.
 */
type Pending = { dir: string; present: boolean; deletes?: boolean };

const PENDING_READ_MS = 500;
const PENDING_FOR_MS = 30_000;

function shows(state: WatchState, pending: Pending): boolean {
  const folder = state.folders.find((one) => one.dir === pending.dir);
  if (!pending.present) return folder === undefined;
  return folder !== undefined && (pending.deletes === undefined || folder.delete_after_import === pending.deletes);
}

function AddDialog({ libraries, onClose, onSaved }: { libraries: Library[]; onClose: () => void; onSaved: (pending: Pending) => void }) {
  const change = useChangeWatch();
  const [dir, setDir] = useState("");
  const [library, setLibrary] = useState(libraries[0]?.slug ?? "");
  const [deletes, setDeletes] = useState(false);
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<{ field: "dir" | "own"; text: string } | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = dir.trim() === "" ? { field: "dir" as const, text: t("watched.dirEmpty") } : own === "" ? { field: "own" as const, text: t("jobs.yourPasswordEmpty") } : null;
    setProblem(found);
    if (found !== null) return;
    change.mutate(
      { action: "add", dir: dir.trim(), library, delete_after_import: deletes, password: own },
      {
        onSuccess: (answer) => {
          setOwn("");
          onSaved({ dir: answer?.dir ?? dir.trim(), present: true });
          onClose();
        },
        onError: (error) => {
          if (!wrongPassword(error)) return;
          setOwn("");
          ownField.current?.focus();
        },
      },
    );
  };
  return (
    <Dialog title={t("watched.dialogTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <Field label={t("watched.dir")} hint={t("watched.dirHint")} error={problem?.field === "dir" ? problem.text : null}>
          {(props) => (
            <input
              {...props}
              translate="no"
              className={inputClass}
              value={dir}
              onChange={(event) => setDir(event.target.value)}
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Field>
        <Field label={t("watched.library")}>
          {(props) => (
            <select {...props} value={library} onChange={(event) => setLibrary(event.target.value)} className={inputClass}>
              {libraries.map((one) => (
                <option key={one.slug} value={one.slug} translate="no">
                  {one.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <div className="flex flex-col gap-1">
          <label className="flex min-h-11 items-center gap-3">
            <input type="checkbox" checked={deletes} onChange={(event) => setDeletes(event.target.checked)} className="size-5 flex-none" />
            <span>{t("watched.deleteLabel")}</span>
          </label>
          <p className="text-sm text-muted">{t("watched.deleteHint")}</p>
        </div>
        <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem?.field === "own" ? problem.text : null} />
        <ErrorText error={change.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={change.isPending}>
            {t("watched.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function DeleteDialog({ folder, onClose, onSaved }: { folder: WatchedFolder; onClose: () => void; onSaved: (pending: Pending) => void }) {
  const change = useChangeWatch();
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = own === "" ? t("jobs.yourPasswordEmpty") : null;
    setProblem(found);
    if (found !== null) return;
    change.mutate(
      { action: "change", dir: folder.dir, delete_after_import: true, password: own },
      {
        onSuccess: () => {
          setOwn("");
          onSaved({ dir: folder.dir, present: true, deletes: true });
          onClose();
        },
        onError: (error) => {
          if (!wrongPassword(error)) return;
          setOwn("");
          ownField.current?.focus();
        },
      },
    );
  };
  return (
    <Dialog title={t("watched.deleteTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <p className="break-all">
          <Said>{folder.dir}</Said>
        </p>
        <p>{t("watched.deleteText")}</p>
        <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem} />
        <ErrorText error={change.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={change.isPending}>
            {t("watched.deleteOn")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function RemoveDialog({ folder, onClose, onSaved }: { folder: WatchedFolder; onClose: () => void; onSaved: (pending: Pending) => void }) {
  const change = useChangeWatch();
  const remove = () =>
    change.mutate(
      { action: "remove", dir: folder.dir },
      {
        onSuccess: () => {
          onSaved({ dir: folder.dir, present: false });
          onClose();
        },
      },
    );
  return (
    <Dialog title={t("watched.removeTitle")} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        <p className="break-all">
          <Said>{folder.dir}</Said>
        </p>
        <p>{t("watched.removeText")}</p>
        <ErrorText error={change.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="bad" disabled={change.isPending} onClick={remove}>
            {t("watched.remove")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

function Files({ summary, files }: { summary: string; files: Skipped[] }) {
  if (files.length === 0) return null;
  return (
    <details className="min-w-0">
      <summary className="flex min-h-11 cursor-pointer items-center">{summary}</summary>
      <ul className="flex flex-col">
        {files.map((file) => (
          <li key={file.path} className="flex min-w-0 flex-col gap-0.5 border-b border-line py-2">
            <PathAndReason path={file.path} reason={file.reason} />
          </li>
        ))}
      </ul>
    </details>
  );
}

function Folder({
  folder,
  libraries,
  loginOff,
  onDelete,
  onRemove,
  onSaved,
}: {
  folder: WatchedFolder;
  libraries: Library[];
  loginOff: boolean;
  onDelete: () => void;
  onRemove: () => void;
  onSaved: (pending: Pending) => void;
}) {
  const keep = useChangeWatch();
  const library = libraries.find((one) => one.slug === folder.library)?.name ?? folder.library;
  const counts = [
    t("watched.imported", { count: folder.imported }),
    t("watched.duplicates", { count: folder.duplicates }),
    ...(folder.waiting > 0 ? [t("watched.waiting", { count: folder.waiting })] : []),
  ];
  return (
    <li className="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface p-4">
      <p className="break-all font-semibold">
        <Said>{folder.dir}</Said>
      </p>
      {library !== "" ? <p className="break-words">{t("watched.into", { library })}</p> : null}
      <p>{folder.delete_after_import ? t("watched.deletes") : t("watched.keeps")}</p>
      {!folder.reachable ? <p className="text-danger">{t("watched.unreachable")}</p> : null}
      {folder.problem !== null ? (
        <p className="break-words text-danger">
          <Said>{folder.problem}</Said>
        </p>
      ) : null}
      <p className="text-muted">{counts.join(" · ")}</p>
      {folder.notifications !== null ? <p className="text-muted">{folder.notifications ? t("watched.noticedAtOnce") : t("watched.noticedLater")}</p> : null}
      {folder.last_scan !== null ? (
        <p className="text-muted">
          {t("watched.lastLook")} <Moment iso={folder.last_scan} />
        </p>
      ) : null}
      <Files summary={t("watched.skipped", { count: folder.skipped.length })} files={folder.skipped} />
      <Files summary={t("watched.failed", { count: folder.failed.length })} files={folder.failed} />
      <ErrorText error={keep.error} />
      <div className="flex flex-wrap gap-3">
        {folder.delete_after_import ? (
          <Button
            disabled={keep.isPending}
            onClick={() =>
              keep.mutate(
                { action: "change", dir: folder.dir, delete_after_import: false },
                { onSuccess: () => onSaved({ dir: folder.dir, present: true, deletes: false }) },
              )
            }
          >
            {t("watched.deleteOff")}
          </Button>
        ) : loginOff ? null : (
          <Button onClick={onDelete}>{t("watched.deleteOn")}</Button>
        )}
        <Button variant="bad" onClick={onRemove}>
          {t("watched.remove")}
        </Button>
      </div>
    </li>
  );
}

type Open = { kind: "add" } | { kind: "delete" | "remove"; folder: WatchedFolder } | null;

export function Watched() {
  const administrator = useAdministrator();
  const loginOff = useLoginOff();
  const [pending, setPending] = useState<Pending | null>(null);
  const wait = (one: Pending) => {
    setPending(one);
    // For so long at most: a list that never shows the change is no longer read for it, and the line goes.
    setTimeout(() => setPending((current) => (current === one ? null : current)), PENDING_FOR_MS);
  };
  const awaited = (state: WatchState | undefined): state is WatchState => pending !== null && state !== undefined && !shows(state, pending);
  const watch = useWatch({ enabled: administrator, again: (state) => (awaited(state) ? PENDING_READ_MS : false) });
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  const [open, setOpen] = useState<Open>(null);
  return (
    <ConsolePage title={t("watched.title")} lead={t("watched.lead")} query={watch}>
      {(state) => (
        <>
          <div className="flex flex-col gap-2">
            {loginOff ? (
              <NeedsLogin />
            ) : (
              <div>
                <Button variant="go" onClick={() => setOpen({ kind: "add" })}>
                  {t("watched.add")}
                </Button>
              </div>
            )}
            <output className="text-muted">{awaited(state) ? t("watched.pending") : ""}</output>
          </div>
          {state.problem !== undefined ? (
            <p className="break-words text-danger">
              <Said>{state.problem}</Said>
            </p>
          ) : null}
          {state.folders.length === 0 ? (
            <p>{t("watched.none")}</p>
          ) : (
            <ul className="flex flex-col gap-3">
              {state.folders.map((folder) => (
                <Folder
                  key={folder.dir}
                  folder={folder}
                  libraries={libraries}
                  loginOff={loginOff}
                  onDelete={() => setOpen({ kind: "delete", folder })}
                  onRemove={() => setOpen({ kind: "remove", folder })}
                  onSaved={wait}
                />
              ))}
            </ul>
          )}
          {open?.kind === "add" ? <AddDialog libraries={libraries} onClose={() => setOpen(null)} onSaved={wait} /> : null}
          {open?.kind === "delete" ? <DeleteDialog folder={open.folder} onClose={() => setOpen(null)} onSaved={wait} /> : null}
          {open?.kind === "remove" ? <RemoveDialog folder={open.folder} onClose={() => setOpen(null)} onSaved={wait} /> : null}
        </>
      )}
    </ConsolePage>
  );
}
