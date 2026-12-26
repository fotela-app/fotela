// Settings → Watched folders: what GET /api/watch answers, and adding, changing and removing a folder.
import { Link } from "@tanstack/react-router";
import { type FormEvent, useRef, useState } from "react";
import { useChangeWatch, useLibraries, useWatch } from "../../api/queries";
import type { Library, Skipped, WatchedFolder, WatchState } from "../../api/shapes";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AddIcon, AlertIcon, Button, Dialog, Disclosure, EyeIcon, Field, FolderIcon, inputClass, Pill, Row, Rows, Segmented, StatusCard } from "../../ui";
import { ConsolePage, FixedNote, Moment, NeedsLogin, OwnPassword, PathAndReason, Said, useEncrypted, useFixed, useLack, useLoginOff, wrongPassword } from "./parts";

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
    const lacking = lack(own);
    const found = dir.trim() === "" ? { field: "dir" as const, text: t("watched.dirEmpty") } : lacking !== null ? { field: "own" as const, text: lacking } : null;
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
  const lack = useLack();
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = lack(own);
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

function Folder({
  folder,
  libraries,
  loginOff,
  fixed,
  onDelete,
  onRemove,
  onSaved,
}: {
  folder: WatchedFolder;
  libraries: Library[];
  loginOff: boolean;
  fixed: boolean;
  onDelete: () => void;
  onRemove: () => void;
  onSaved: (pending: Pending) => void;
}) {
  const keep = useChangeWatch();
  const library = libraries.find((one) => one.slug === folder.library)?.name ?? folder.library;
  return (
    <li className="flex min-w-0 flex-col gap-1">
      <Rows>
        <Row
          head
          icon={
            <span className={`flex size-10 items-center justify-center rounded-lg ${troubled(folder) ? "bg-warn text-warn-ink" : "bg-tint text-tint-ink"}`}>
              <FolderIcon size={22} />
            </span>
          }
          label={
            <span className="break-all">
              <Said>{folder.dir}</Said>
            </span>
          }
          hint={
            <span className="flex flex-col">
              <span>
                {library !== "" ? <span className="break-words">{t("watched.into", { library })}</span> : null}
                {library !== "" && folder.last_scan !== null ? " · " : null}
                {folder.last_scan !== null ? (
                  <span>
                    {t("watched.lastLook")} <Moment iso={folder.last_scan} />
                  </span>
                ) : null}
              </span>
              {folder.notifications !== null ? <span>{folder.notifications ? t("watched.noticedAtOnce") : t("watched.noticedLater")}</span> : null}
            </span>
          }
        >
          {fixed ? null : (
            <Button className="min-h-11 px-3 text-sm rail:min-h-9" onClick={onRemove}>
              {t("watched.remove")}
            </Button>
          )}
        </Row>
        {!folder.reachable ? (
          <Row tone="attention" icon={<AlertIcon />}>
            <p>{t("watched.unreachable")}</p>
          </Row>
        ) : null}
        {folder.problem !== null ? (
          <Row tone="attention" icon={<AlertIcon />}>
            <p className="break-words">
              <Said>{folder.problem}</Said>
            </p>
          </Row>
        ) : null}
        <Row>
          <ul aria-label={t("watched.counts")} className="flex flex-wrap gap-1.5" data-format>
            <li>
              <Pill tone={folder.imported > 0 ? "ok" : "neutral"}>{t("watched.imported", { count: folder.imported })}</Pill>
            </li>
            <li>
              <Pill>{t("watched.duplicates", { count: folder.duplicates })}</Pill>
            </li>
            {folder.waiting > 0 ? (
              <li>
                <Pill tone="busy">{t("watched.waiting", { count: folder.waiting })}</Pill>
              </li>
            ) : null}
            {folder.failed.length > 0 ? (
              <li>
                <Pill tone="bad">{t("watched.failed", { count: folder.failed.length })}</Pill>
              </li>
            ) : null}
          </ul>
        </Row>
        <Row label={t("watched.afterImport")} hint={folder.delete_after_import ? t("watched.deleteHint") : undefined}>
          <Segmented
            label={t("watched.afterImportOf", { dir: folder.dir })}
            value={folder.delete_after_import ? "delete" : "keep"}
            disabled={fixed || keep.isPending}
            options={[
              { value: "keep", label: t("watched.keepShort") },
              // Turning deletion on asks for the password: not while login is off.
              { value: "delete", label: t("watched.deleteShort"), disabled: loginOff && !folder.delete_after_import },
            ]}
            onChange={(value) => {
              if (value === "delete") onDelete();
              else
                keep.mutate(
                  { action: "change", dir: folder.dir, delete_after_import: false },
                  { onSuccess: () => onSaved({ dir: folder.dir, present: true, deletes: false }) },
                );
            }}
          />
        </Row>
        {keep.error ? (
          <Row>
            <ErrorText error={keep.error} />
          </Row>
        ) : null}
      </Rows>
      <Files summary={t("watched.skipped", { count: folder.skipped.length })} files={folder.skipped} />
      <Files summary={t("watched.failed", { count: folder.failed.length })} files={folder.failed} />
    </li>
  );
}

type Open = { kind: "add" } | { kind: "delete" | "remove"; folder: WatchedFolder } | null;

export function Watched() {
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
  const watch = useWatch({ enabled: administrator, again: (state) => (awaited(state) ? PENDING_READ_MS : false) });
  const libraries = useLibraries({ enabled: administrator }).data ?? [];
  const [open, setOpen] = useState<Open>(null);
  return (
    <ConsolePage title={t("watched.title")} query={watch}>
      {(state) => {
        const needing = state.folders.filter(troubled).length;
        const count = state.folders.length;
        return (
          <>
            <StatusCard
              tone={state.problem !== undefined || needing > 0 ? "attention" : count === 0 ? "neutral" : "ok"}
              icon={<EyeIcon size={24} />}
              title={count === 0 ? t("watched.none") : needing > 0 ? t("watched.needLook", { count: needing }) : t("watched.watching", { count })}
              detail={t("watched.lead")}
              action={
                fixed || loginOff ? undefined : (
                  <Button variant={count === 0 ? "go" : "plain"} onClick={() => setOpen({ kind: "add" })}>
                    <AddIcon />
                    {t("watched.add")}
                  </Button>
                )
              }
            >
              {state.problem !== undefined ? (
                <p className="break-words rounded-lg bg-warn px-3 py-2 text-warn-ink">
                  <Said>{state.problem}</Said>
                </p>
              ) : null}
              {fixed ? <FixedNote /> : loginOff ? <NeedsLogin /> : null}
              <output className="text-muted empty:sr-only">{awaited(state) ? t("watched.pending") : ""}</output>
            </StatusCard>
            {encrypted ? <p className="text-sm text-muted">{t("watched.notEncrypted")}</p> : null}
            {fixed ? null : (
              <p className="text-sm text-muted">
                {t("watched.otherService")}{" "}
                <Link to="/settings/$section" params={{ section: "from-another-service" }} search={(search) => search} className="underline">
                  {t("watched.otherServiceLink")}
                </Link>
                {t("watched.otherServiceEnd")}
              </p>
            )}
            {count === 0 ? null : (
              <ul className="flex flex-col gap-5">
                {state.folders.map((folder) => (
                  <Folder
                    key={folder.dir}
                    folder={folder}
                    libraries={libraries}
                    loginOff={loginOff}
                    fixed={fixed}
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
        );
      }}
    </ConsolePage>
  );
}
