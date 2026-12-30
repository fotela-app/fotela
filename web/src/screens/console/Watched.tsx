// Administration → Imports, the watched folders: what GET /api/watch answers, and adding, changing and removing a folder.
import { type FormEvent, useRef, useState } from "react";
import { useChangeWatch, useLibraries, useWatch } from "../../api/queries";
import type { Library, Skipped, WatchedFolder, WatchState } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AddIcon, AlertIcon, Button, Dialog, Disclosure, Field, FolderIcon, Group, inputClass, Pill, Row, Rows } from "../../ui";
import { FixedNote, Moment, NeedsLogin, OwnPassword, PathAndReason, Said, useEncrypted, useFixed, useLack, useLoginOff, wrongPassword } from "./parts";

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
  const lack = useLack();
  const encrypted = useEncrypted();
  const [dir, setDir] = useState("");
  const [library, setLibrary] = useState(libraries[0]?.slug ?? "");
  const [deletes, setDeletes] = useState(false);
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<{ field: "dir" | "own"; text: string } | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    // Only deletion asks for the password.
    const lacking = deletes ? lack(own) : null;
    const found = dir.trim() === "" ? { field: "dir" as const, text: t("watched.dirEmpty") } : lacking !== null ? { field: "own" as const, text: lacking } : null;
    setProblem(found);
    if (found !== null) return;
    change.mutate(
      { action: "add", dir: dir.trim(), library, delete_after_import: deletes, ...(deletes ? { password: own } : {}) },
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
        <Field label={t("watched.dir")} hint={encrypted ? `${t("watched.dirHint")} ${t("watched.notEncrypted")}` : t("watched.dirHint")} error={problem?.field === "dir" ? problem.text : null}>
          {(props) => (
            <FolderInput {...props} value={dir} onChange={setDir} prompt={t("watched.dirPrompt")} />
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
        {deletes ? <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem?.field === "own" ? problem.text : null} /> : null}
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

function EditDialog({
  folder,
  library,
  onStop,
  onClose,
  onSaved,
}: {
  folder: WatchedFolder;
  library: string;
  onStop: () => void;
  onClose: () => void;
  onSaved: (pending: Pending) => void;
}) {
  const change = useChangeWatch();
  const lack = useLack();
  const loginOff = useLoginOff();
  const [deletes, setDeletes] = useState(folder.delete_after_import);
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  // Turning deletion on asks for the password; turning it off asks for nothing.
  const turningOn = deletes && !folder.delete_after_import;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (deletes === folder.delete_after_import) return onClose();
    const found = turningOn ? lack(own) : null;
    setProblem(found);
    if (found !== null) return;
    change.mutate(
      { action: "change", dir: folder.dir, delete_after_import: deletes, ...(turningOn ? { password: own } : {}) },
      {
        onSuccess: () => {
          setOwn("");
          onSaved({ dir: folder.dir, present: true, deletes });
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
    <Dialog title={t("watched.editTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        {/* The server cannot change these two: they are only said. */}
        <dl className="flex flex-col gap-3">
          <div>
            <dt className="text-sm text-muted">{t("watched.dir")}</dt>
            <dd className="break-all">
              <Said>{folder.dir}</Said>
            </dd>
          </div>
          {library === "" ? null : (
            <div>
              <dt className="text-sm text-muted">{t("watched.library")}</dt>
              <dd translate="no" className="break-words">
                {library}
              </dd>
            </div>
          )}
        </dl>
        <div className="flex flex-col gap-1">
          <label className="flex min-h-11 items-center gap-3">
            <input
              type="checkbox"
              checked={deletes}
              // Not while login is off: there is no password to ask.
              disabled={loginOff && !folder.delete_after_import}
              onChange={(event) => setDeletes(event.target.checked)}
              className="size-5 flex-none"
            />
            <span>{t("watched.deleteLabel")}</span>
          </label>
          <p className="text-sm text-muted">{t("watched.deleteHint")}</p>
        </div>
        {turningOn ? (
          <>
            <p>{t("watched.deleteText")}</p>
            <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={problem} />
          </>
        ) : null}
        <ErrorText error={change.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button variant="bad" className="w-full rail:mr-auto rail:w-auto" onClick={onStop}>
            {t("watched.removeAsk")}
          </Button>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={change.isPending}>
            {t("common.save")}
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
    <Disclosure summary={summary}>
      <ul className="flex flex-col">
        {files.map((file) => (
          <li key={file.path} className="flex min-w-0 flex-col gap-0.5 border-b border-line py-2 text-sm last:border-b-0">
            <PathAndReason path={file.path} reason={file.reason} />
          </li>
        ))}
      </ul>
    </Disclosure>
  );
}

/** A folder that wants a look: it could not be listed, or it has a problem of its own. */
const troubled = (folder: WatchedFolder) => !folder.reachable || folder.problem !== null;

/** The library's name, or what the server calls it when the list of libraries does not have it. */
const libraryName = (folder: WatchedFolder, libraries: Library[]) => libraries.find((one) => one.slug === folder.library)?.name ?? folder.library;

function Folder({ folder, libraries, fixed, onEdit }: { folder: WatchedFolder; libraries: Library[]; fixed: boolean; onEdit: () => void }) {
  const library = libraryName(folder, libraries);
  const facts = [
    library !== "" ? t("watched.into", { library }) : null,
    t("watched.imported", { count: folder.imported }),
    t("watched.duplicates", { count: folder.duplicates }),
    folder.waiting > 0 ? t("watched.waiting", { count: folder.waiting }) : null,
    folder.delete_after_import ? t("watched.deletes") : t("watched.keeps"),
  ].filter((fact) => fact !== null);
  return (
    <li className="flex min-w-0 flex-col">
      <Row
        head
        icon={troubled(folder) ? <AlertIcon /> : <FolderIcon />}
        {...(troubled(folder) ? { tone: "attention" as const } : {})}
        label={
          <span className="break-all">
            <Said>{folder.dir}</Said>
          </span>
        }
        hint={
          <span className="flex flex-col">
            {!folder.reachable ? <span>{t("watched.unreachable")}</span> : null}
            {folder.problem !== null ? (
              <span className="break-words">
                <Said>{folder.problem}</Said>
              </span>
            ) : null}
            <span className="break-words" data-format>
              {facts.join(" · ")}
            </span>
            <span>
              {folder.last_scan !== null ? (
                <span>
                  {t("watched.lastLook")} <Moment iso={folder.last_scan} />
                </span>
              ) : null}
              {folder.last_scan !== null && folder.notifications !== null ? " · " : null}
              {folder.notifications !== null ? <span>{folder.notifications ? t("watched.noticedAtOnce") : t("watched.noticedLater")}</span> : null}
            </span>
          </span>
        }
      >
        {folder.failed.length > 0 ? <Pill tone="bad">{t("watched.failed", { count: folder.failed.length })}</Pill> : null}
        {fixed ? null : <Button onClick={onEdit}>{t("watched.edit")}</Button>}
      </Row>
      {folder.skipped.length === 0 && folder.failed.length === 0 ? null : (
        <div className="flex min-w-0 flex-col px-3.5 pb-1">
          <Files summary={t("watched.skipped", { count: folder.skipped.length })} files={folder.skipped} />
          <Files summary={t("watched.failed", { count: folder.failed.length })} files={folder.failed} />
        </div>
      )}
    </li>
  );
}

type Open = { kind: "add" } | { kind: "edit" | "remove"; folder: WatchedFolder } | null;

/** The group of the Imports page: it reads the folders again by itself while a saved change has yet to show. */
export function WatchedFolders() {
  const administrator = useAdministrator();
  const loginOff = useLoginOff();
  const fixed = useFixed("folders");
  const encrypted = useEncrypted();
  const [pending, setPending] = useState<Pending | null>(null);
  const wait = (one: Pending) => {
    setPending(one);
    // For so long at most: a list that never shows the change is no longer read for it, and the line goes.
    setTimeout(() => setPending((current) => (current === one ? null : current)), PENDING_FOR_MS);
  };
  const awaited = (state: WatchState | undefined): state is WatchState => pending !== null && state !== undefined && !shows(state, pending);
  const state = useWatch({ enabled: administrator, again: (state) => (awaited(state) ? PENDING_READ_MS : false) }).data;
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  const [open, setOpen] = useState<Open>(null);
  // The page draws this once it has a reading.
  if (state === undefined) return null;
  return (
    <Group
      title={t("watched.title")}
      action={
        fixed || loginOff ? undefined : (
          <Button onClick={() => setOpen({ kind: "add" })}>
            <AddIcon />
            {t("watched.add")}
          </Button>
        )
      }
      foot={encrypted ? `${t("watched.lead")} ${t("watched.notEncrypted")}` : t("watched.lead")}
    >
      {state.problem !== undefined ? (
        <p className="break-words rounded-lg bg-warn px-3 py-2 text-warn-ink">
          <Said>{state.problem}</Said>
        </p>
      ) : null}
      {fixed ? <FixedNote /> : loginOff ? <NeedsLogin /> : null}
      <output className="text-muted empty:sr-only">{awaited(state) ? t("watched.pending") : ""}</output>
      {state.folders.length === 0 ? (
        <Rows>
          <Row icon={<FolderIcon />} label={t("watched.none")} />
        </Rows>
      ) : (
        <Rows list>
          {state.folders.map((folder) => (
            <Folder key={folder.dir} folder={folder} libraries={libraries} fixed={fixed} onEdit={() => setOpen({ kind: "edit", folder })} />
          ))}
        </Rows>
      )}
      {open?.kind === "add" ? <AddDialog libraries={libraries} onClose={() => setOpen(null)} onSaved={wait} /> : null}
      {open?.kind === "edit" ? (
        <EditDialog
          folder={open.folder}
          library={libraryName(open.folder, libraries)}
          onStop={() => setOpen({ kind: "remove", folder: open.folder })}
          onClose={() => setOpen(null)}
          onSaved={wait}
        />
      ) : null}
      {open?.kind === "remove" ? <RemoveDialog folder={open.folder} onClose={() => setOpen(null)} onSaved={wait} /> : null}
    </Group>
  );
}
