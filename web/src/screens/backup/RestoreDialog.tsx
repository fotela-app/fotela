// The two ways back from a backup: what is missing here is put back, or one backup is copied to a new folder.
import { type FormEvent, type ReactNode, type RefObject, useEffect, useId, useRef, useState } from "react";
import { type BackupStorage, useCopyBackup, useFreeRoom, useLibraries, useLook } from "../../api/queries";
import type { OneBackup } from "../../api/shapes";
import { formatBytes, formatInstant, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { Button, Dialog, Field, inputClass, Segmented } from "../../ui";
import { NeedsLogin, OwnPassword, useFixed, useLack, wrongPassword } from "../console/parts";
import { StorageStep } from "./StorageStep";

type Way = "back" | "copy";
/** Where the copy keeps its photos. */
type Where = "disk" | "storage";
type Problem = { field: "dir" | "own"; text: string };

/** The server asks for this much more than the files take (design D7). */
const SPARE = 1.05;

const nameOf = (one: OneBackup): string => {
  const time = formatInstant(one.time);
  const { figures } = one;
  if (figures === undefined) return one.complete ? t("restore.choicePlain", { time }) : t("restore.choicePlainIncomplete", { time });
  const size = formatBytes(figures.bytes);
  return one.complete ? t("restore.choice", { time, size }) : t("restore.choiceIncomplete", { time, size });
};

/** A value that has rested for a moment: a path is not asked about at each key. */
function useRested(value: string): string {
  const [rested, setRested] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setRested(value), 400);
    return () => window.clearTimeout(timer);
  }, [value]);
  return rested;
}

function Choice({ checked, onChoose, title, hint, disabled = false }: { checked: boolean; onChoose: () => void; title: string; hint: string; disabled?: boolean }) {
  const id = useId();
  return (
    <label className="flex min-w-0 cursor-pointer gap-3 rounded-xl border border-line p-3 has-checked:border-accent has-checked:bg-tint has-disabled:cursor-default has-disabled:opacity-60">
      <input
        type="radio"
        name="restore-way"
        aria-labelledby={`${id}-title`}
        aria-describedby={`${id}-hint`}
        className="mt-0.5 size-5 flex-none"
        checked={checked}
        disabled={disabled}
        onChange={onChoose}
      />
      <span className="flex min-w-0 flex-col gap-0.5">
        <span id={`${id}-title`} className="font-semibold">
          {title}
        </span>
        <span id={`${id}-hint`} className={`text-sm ${checked ? "text-tint-ink" : "text-muted"}`}>
          {hint}
        </span>
      </span>
    </label>
  );
}

function Actions({ pending, label, onClose }: { pending: boolean; label: string; onClose: () => void }) {
  return (
    <div className="flex flex-wrap justify-end gap-3">
      <Button onClick={onClose}>{t("common.cancel")}</Button>
      <Button type="submit" variant="go" disabled={pending}>
        {label}
      </Button>
    </div>
  );
}

function LookForm({ fetches, onClose }: { fetches: number | undefined; onClose: () => void }) {
  const look = useLook();
  const [full, setFull] = useState(false);
  const hint = useId();
  const cost = useId();
  const costs = full && fetches !== undefined;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    look.mutate(full, { onSuccess: onClose });
  };
  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      <label className="flex min-h-11 items-start gap-3">
        <input type="checkbox" aria-label={t("restore.full")} aria-describedby={costs ? `${hint} ${cost}` : hint} className="mt-0.5 size-5 flex-none" checked={full} onChange={(event) => setFull(event.target.checked)} />
        <span className="flex min-w-0 flex-col gap-0.5">
          <span>{t("restore.full")}</span>
          <span id={hint} className="text-sm text-muted">
            {t("restore.fullHint")}
          </span>
          {costs ? (
            <span id={cost} className="text-sm">
              {t("restore.fetches", { size: formatBytes(fetches) })}
            </span>
          ) : null}
        </span>
      </label>
      <ErrorText error={look.error} />
      <Actions pending={look.isPending} label={t("restore.look")} onClose={onClose} />
    </form>
  );
}

const EMPTY_STORAGE: BackupStorage = { endpoint: "", region: "auto", bucket: "", folder: "", key_id: "", secret: "" };

/**
 * `second`: the step that names the storage. Both steps' fields are kept here, so that going between them loses
 * nothing. `tryingRef` is set while the storage is tried.
 */
function CopyForm({
  backups,
  intoStorage,
  second,
  onStep,
  tryingRef,
  onClose,
}: {
  backups: OneBackup[];
  intoStorage: boolean;
  second: boolean;
  onStep: (second: boolean) => void;
  tryingRef: RefObject<boolean>;
  onClose: () => void;
}) {
  const copy = useCopyBackup();
  const lack = useLack();
  const libraries = useLibraries().data ?? [];
  const [id, setId] = useState(() => (backups.find((one) => one.complete) ?? backups[0])?.backup_id ?? "");
  const [dir, setDir] = useState("");
  const [externalDir, setExternalDir] = useState("");
  const [own, setOwn] = useState("");
  const [where, setWhere] = useState<Where>("disk");
  const [storage, setStorage] = useState(EMPTY_STORAGE);
  const keep = useId();
  const [problem, setProblem] = useState<Problem | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const free = useFreeRoom(useRested(dir.trim()));
  const chosen = backups.find((one) => one.backup_id === id);
  const external = chosen?.external;
  const far = intoStorage && where === "storage";
  const originals = chosen?.originals_bytes;
  // What lands on this disk: not the external libraries' files, nor the originals when they go to a storage. Unknown without their size.
  const needed =
    chosen?.figures === undefined || (far && originals === undefined) ? undefined : chosen.figures.bytes - (external?.bytes ?? 0) - (far ? (originals ?? 0) : 0);
  const hint =
    needed === undefined
      ? undefined
      : free === undefined
        ? t("restore.needs", { size: formatBytes(needed) })
        : t("restore.needsFree", { size: formatBytes(needed), free: formatBytes(free) });
  const check = (): Problem | null => {
    if (dir.trim() === "") return { field: "dir", text: t("restore.dirEmpty") };
    if (needed !== undefined && free !== undefined && free < needed * SPARE) return { field: "dir", text: t("restore.noRoom") };
    const lacking = far ? null : lack(own);
    if (lacking !== null) return { field: "own", text: lacking };
    return null;
  };
  const folders = () => {
    const theirs = external === undefined ? "" : externalDir.trim();
    return { backup_id: id, dir: dir.trim(), ...(theirs === "" ? {} : { external_dir: theirs }) };
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found = check();
    setProblem(found);
    if (found !== null) return;
    if (far) {
      onStep(true);
      return;
    }
    copy.mutate(
      { ...folders(), password: own },
      {
        onSuccess: () => {
          setOwn("");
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
  const errorOf = (field: Problem["field"]) => (problem?.field === field ? problem.text : null);
  if (second) {
    return (
      <StorageStep
        request={folders()}
        size={originals}
        storage={storage}
        onStorage={setStorage}
        own={own}
        onOwn={setOwn}
        tryingRef={tryingRef}
        onBack={() => onStep(false)}
        onMade={onClose}
      />
    );
  }
  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      <Field label={t("restore.backup")}>
        {(props) => (
          <select {...props} className={inputClass} value={id} onChange={(event) => setId(event.target.value)}>
            {backups.map((one) => (
              <option key={one.backup_id} value={one.backup_id}>
                {nameOf(one)}
              </option>
            ))}
          </select>
        )}
      </Field>
      <Field label={t("restore.dir")} error={errorOf("dir")} {...(hint === undefined ? {} : { hint })}>
        {(props) => <FolderInput {...props} value={dir} onChange={setDir} prompt={t("restore.dirPrompt")} />}
      </Field>
      {external !== undefined ? (
        <Field
          label={t("restore.externalDir")}
          hint={t("restore.externalHint", {
            libraries: external.libraries.map((slug) => libraries.find((one) => one.slug === slug)?.name ?? slug).join(", "),
            size: formatBytes(external.bytes),
          })}
        >
          {(props) => <FolderInput {...props} value={externalDir} onChange={setExternalDir} prompt={t("restore.externalPrompt")} />}
        </Field>
      ) : null}
      {intoStorage ? (
        <div className="flex min-w-0 flex-col items-start gap-1.5">
          <span className="font-semibold">
            {t("restore.keepPhotos")}
          </span>
          <Segmented
            label={t("restore.keepPhotos")}
            describedBy={keep}
            value={where}
            options={[
              { value: "disk", label: t("restore.inFolder") },
              { value: "storage", label: t("restore.inStorage") },
            ]}
            onChange={setWhere}
          />
          <p id={keep} className="text-sm text-muted">
            {!far ? t("restore.inFolderHint") : originals === undefined ? t("restore.inStorageHintPlain") : t("restore.inStorageHint", { size: formatBytes(originals) })}
          </p>
        </div>
      ) : null}
      {far ? null : <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={errorOf("own")} />}
      <ErrorText error={copy.error} />
      <Actions pending={copy.isPending} label={far ? t("restore.next") : t("restore.make")} onClose={onClose} />
    </form>
  );
}

/**
 * `settable`: whether a password can be asked of whoever is here; a copy needs one. `intoStorage`: the server can
 * copy into a storage. `fetches`: the bytes that reading every file takes from the storage of the originals.
 */
export function RestoreDialog({
  backups,
  settable,
  intoStorage,
  fetches,
  onClose,
}: {
  backups: OneBackup[];
  settable: boolean;
  intoStorage: boolean;
  fetches: number | undefined;
  onClose: () => void;
}): ReactNode {
  const [way, setWay] = useState<Way>("back");
  const [second, setSecond] = useState(false);
  const tryingRef = useRef(false);
  // A copy goes into a folder of the server.
  const fixed = useFixed("folders");
  // From the second step, Escape goes back to the first; while the storage is tried it closes, as any dialog.
  const escape = () => (second && !tryingRef.current ? setSecond(false) : onClose());
  return (
    <Dialog title={second ? t("restore.storageTitle") : t("restore.title")} onClose={escape}>
      <div className="mt-4 flex flex-col gap-4">
        {second ? null : (
          <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
            <legend className="sr-only">{t("restore.what")}</legend>
            <Choice checked={way === "back"} onChoose={() => setWay("back")} title={t("restore.back")} hint={t("restore.backHint")} />
            <Choice checked={way === "copy"} onChoose={() => setWay("copy")} title={t("restore.copy")} hint={fixed ? t("jobs.fixed") : t("restore.copyHint")} disabled={fixed || !settable || backups.length === 0} />
          </fieldset>
        )}
        {settable ? null : <NeedsLogin />}
        {way === "back" ? (
          <LookForm fetches={fetches} onClose={onClose} />
        ) : (
          <CopyForm backups={backups} intoStorage={intoStorage} second={second} onStep={setSecond} tryingRef={tryingRef} onClose={onClose} />
        )}
      </div>
    </Dialog>
  );
}
