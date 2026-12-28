// The second step of a copy whose photos go to a storage: the storage is named, tried by the server, and a refusal
// is said where it can be put right.
import { type FormEvent, type RefObject, useEffect, useRef, useState } from "react";
import { ApiError } from "../../api/client";
import { type BackupCopy, type BackupStorage, useCopyBackup } from "../../api/queries";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Field, inputClass } from "../../ui";
import { OwnPassword, useLack, wrongPassword } from "../console/parts";

type Name = keyof BackupStorage;
type Problems = Partial<Record<Name | "own", string>>;

/** The fields in the order they stand in: the first with a problem gets the cursor. */
const ORDER = ["endpoint", "region", "bucket", "folder", "key_id", "secret", "own"] as const;

const emptyText = (name: Name): string =>
  name === "endpoint"
    ? t("restore.addressEmpty")
    : name === "region"
      ? t("restore.regionEmpty")
      : name === "bucket"
        ? t("restore.bucketEmpty")
        : name === "folder"
          ? t("restore.folderEmpty")
          : name === "key_id"
            ? t("restore.keyIdEmpty")
            : t("restore.secretKeyEmpty");

/** The field a refusal of the storage belongs to and what is said there; null for any other error. */
function atField(error: Error): { field: Name; text: string } | null {
  if (!(error instanceof ApiError)) return null;
  switch (error.code) {
    case "storage_silent":
      return { field: "endpoint", text: t("restore.storageSilent") };
    case "storage_address":
      return { field: "endpoint", text: error.message };
    case "storage_region":
      return { field: "region", text: error.message };
    case "storage_bucket":
      return { field: "bucket", text: error.message };
    case "storage_used":
      return { field: "folder", text: t("restore.storageUsed") };
    case "storage_folder":
      return { field: "folder", text: error.message };
    case "storage_key":
      return { field: "key_id", text: t("restore.storageKey") };
    default:
      return null;
  }
}

/**
 * `request`: what the first step asked for. `size`: the bytes that are sent, when known. The values are kept by the
 * first step, so that going back loses none. `tryingRef` is set while the server tries the storage.
 */
export function StorageStep({
  request,
  size,
  storage,
  onStorage,
  own,
  onOwn,
  tryingRef,
  onBack,
  onMade,
}: {
  request: Omit<BackupCopy, "password" | "storage">;
  size: number | undefined;
  storage: BackupStorage;
  onStorage: (storage: BackupStorage) => void;
  own: string;
  onOwn: (own: string) => void;
  tryingRef: RefObject<boolean>;
  onBack: () => void;
  onMade: () => void;
}) {
  const copy = useCopyBackup();
  const lack = useLack();
  const [busy, setBusy] = useState(false);
  const [problems, setProblems] = useState<Problems>({});
  /** A refusal that belongs to no field. */
  const [refusal, setRefusal] = useState<Error | null>(null);
  const [focus, setFocus] = useState<{ on: Name | "own" } | null>(null);
  const inputs = useRef<Partial<Record<Name, HTMLInputElement | null>>>({});
  const ownField = useRef<HTMLInputElement>(null);
  // After the render: a field cannot take the cursor while the fields are disabled.
  useEffect(() => {
    if (focus === null) return;
    (focus.on === "own" ? ownField.current : inputs.current[focus.on])?.focus();
  }, [focus]);

  const refused = (error: Error) => {
    const found = atField(error);
    if (found !== null) {
      setProblems({ [found.field]: found.text });
      setFocus({ on: found.field });
      return;
    }
    setRefusal(error);
    if (wrongPassword(error)) {
      onOwn("");
      setFocus({ on: "own" });
    }
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const found: Problems = {};
    for (const name of ORDER) {
      if (name !== "own" && storage[name].trim() === "") found[name] = emptyText(name);
    }
    const lacking = lack(own);
    if (lacking !== null) found.own = lacking;
    setProblems(found);
    setRefusal(null);
    const first = ORDER.find((name) => found[name] !== undefined);
    if (first !== undefined) {
      setFocus({ on: first });
      return;
    }
    const { endpoint, region, bucket, folder, key_id, secret } = storage;
    setBusy(true);
    tryingRef.current = true;
    copy.mutate(
      {
        ...request,
        password: own,
        storage: { endpoint: endpoint.trim(), region: region.trim(), bucket: bucket.trim(), folder: folder.trim(), key_id: key_id.trim(), secret },
      },
      {
        onSuccess: () => {
          onOwn("");
          onMade();
        },
        onError: refused,
        // The mutation cache holds what was sent, the secret key too: it is forgotten at once.
        onSettled: () => {
          tryingRef.current = false;
          setBusy(false);
          copy.reset();
        },
      },
    );
  };
  const field = (name: Name, label: string, type: "text" | "password" = "text") => (
    <Field label={label} error={problems[name] ?? null}>
      {(props) => (
        <input
          {...props}
          ref={(node) => {
            inputs.current[name] = node;
          }}
          type={type}
          translate="no"
          className={inputClass}
          value={storage[name]}
          onChange={(event) => onStorage({ ...storage, [name]: event.target.value })}
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
        />
      )}
    </Field>
  );
  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      <p className="text-muted">{size === undefined ? t("restore.storageLeadPlain") : t("restore.storageLead", { size: formatBytes(size) })}</p>
      <fieldset disabled={busy} className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
        <div className="grid min-w-0 gap-4 rail:grid-cols-[2fr_1fr]">
          {field("endpoint", t("restore.address"))}
          {field("region", t("restore.region"))}
        </div>
        <div className="flex min-w-0 flex-col gap-1.5">
          <div className="grid min-w-0 grid-cols-2 gap-4">
            {field("bucket", t("restore.bucket"))}
            {field("folder", t("restore.folder"))}
          </div>
          {problems.folder === undefined ? <p className="text-sm text-muted">{t("restore.folderHint")}</p> : null}
        </div>
        <div className="flex min-w-0 flex-col gap-1.5">
          <div className="grid min-w-0 gap-4 rail:grid-cols-2">
            {field("key_id", t("restore.keyId"))}
            {field("secret", t("restore.secretKey"), "password")}
          </div>
          <p className="text-sm text-muted">{t("restore.keyHint")}</p>
        </div>
        <OwnPassword value={own} onChange={onOwn} inputRef={ownField} error={problems.own ?? null} />
      </fieldset>
      {refusal instanceof ApiError && refusal.code === "storage_replaces" ? (
        <p role="alert" className="text-danger">
          {t("restore.storageReplaces")}
        </p>
      ) : (
        <ErrorText error={refusal} />
      )}
      <div className="flex flex-wrap items-center justify-end gap-3">
        {busy ? <output className="w-full text-sm text-muted rail:mr-auto rail:w-auto">{t("restore.tryingNow")}</output> : null}
        <Button disabled={busy} onClick={onBack}>
          {t("restore.backStep")}
        </Button>
        <Button type="submit" variant="go" disabled={busy}>
          {t("restore.make")}
        </Button>
      </div>
    </form>
  );
}
