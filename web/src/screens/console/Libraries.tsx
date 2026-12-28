// /admin/libraries: the libraries in two groups, each row leading to its page, and creating one.
import { Link } from "@tanstack/react-router";
import { type FormEvent, useId, useRef, useState } from "react";
import { useBackup, useCreateLibrary, useServerState } from "../../api/queries";
import type { LibraryCounts } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { RowLink } from "../../shell/RowLink";
import { useAdministrator } from "../../shell/SettingsFrame";
import { AddIcon, Button, Dialog, DriveIcon, Field, Group, inputClass, PhotosIcon, RadioRow, Row, Rows } from "../../ui";
import { ConsolePage, FixedNote, NeedsLogin, OwnPassword, useEncrypted, useFixed, useLack, useLoginOff, wrongPassword } from "./parts";

type Problem = { field: "slug" | "folder" | "own"; text: string };

function CreateDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (text: string) => void }) {
  const create = useCreateLibrary();
  const lack = useLack();
  const loginOff = useLoginOff();
  const foldersFixed = useFixed("folders");
  const encrypted = useEncrypted();
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  // Whether the photos stay in a folder of the person's own.
  const [inFolder, setInFolder] = useState(false);
  const [folder, setFolder] = useState("");
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const kind = useId();
  const external = inFolder && !foldersFixed && !loginOff;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const lacking = external ? lack(own) : null;
    const found: Problem | null =
      slug.trim() === ""
        ? { field: "slug", text: t("libraries.slugEmpty") }
        : external && folder.trim() === ""
          ? { field: "folder", text: t("libraries.folderEmpty") }
          : lacking !== null
            ? { field: "own", text: lacking }
            : null;
    setProblem(found);
    if (found !== null) return;
    const body = {
      slug: slug.trim(),
      ...(name.trim() === "" ? {} : { name: name.trim() }),
      ...(external ? { external_root: folder.trim(), password: own } : {}),
    };
    create.mutate(body, {
      onSuccess: (made) => {
        setOwn("");
        const shown = made?.name ?? body.slug;
        onCreated(external ? t("libraries.createdExternal", { name: shown }) : t("libraries.created", { name: shown }));
        onClose();
      },
      onError: (error) => {
        if (!wrongPassword(error)) return;
        setOwn("");
        ownField.current?.focus();
      },
    });
  };
  const errorOf = (field: Problem["field"]) => (problem?.field === field ? problem.text : null);
  return (
    <Dialog title={t("libraries.dialogTitle")} onClose={onClose}>
      <form onSubmit={submit} noValidate className="mt-4 flex flex-col gap-4">
        <Field label={t("libraries.name")} hint={t("libraries.nameHint")}>
          {(props) => <input {...props} translate="no" className={inputClass} value={name} onChange={(event) => setName(event.target.value)} autoComplete="off" />}
        </Field>
        <Field label={t("libraries.slug")} hint={t("libraries.slugHint")} error={errorOf("slug")}>
          {(props) => (
            <input
              {...props}
              translate="no"
              className={inputClass}
              value={slug}
              onChange={(event) => setSlug(event.target.value)}
              autoCapitalize="none"
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Field>
        <div role="radiogroup" aria-label={t("libraries.where")}>
          <Rows>
            <RadioRow name={kind} value="kept" checked={!external} onChange={() => setInFolder(false)} label={t("libraries.keptChoice")} hint={t("libraries.keptHint")} />
            {foldersFixed || loginOff ? null : (
              <RadioRow name={kind} value="folder" checked={external} onChange={() => setInFolder(true)} label={t("libraries.folderChoice")} hint={t("libraries.folderChoiceHint")} />
            )}
          </Rows>
        </div>
        {foldersFixed ? null : loginOff ? (
          <NeedsLogin />
        ) : (
          <>
            {external ? (
              <>
                <Field label={t("libraries.folder")} hint={encrypted ? `${t("libraries.folderHint")} ${t("libraries.externalNotEncrypted")}` : t("libraries.folderHint")} error={errorOf("folder")}>
                  {(props) => <FolderInput {...props} value={folder} onChange={setFolder} prompt={t("libraries.folderPrompt")} />}
                </Field>
                <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={errorOf("own")} hint={t("libraries.passwordHint")} />
              </>
            ) : null}
            <p className="text-sm text-muted">
              {t("libraries.otherService")}{" "}
              <Link to="/admin/$section" params={{ section: "imports" }} search={(search) => search} className="underline">
                {t("libraries.otherServiceLink")}
              </Link>
              {t("libraries.otherServiceEnd")}
            </p>
          </>
        )}
        <ErrorText error={create.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="go" disabled={create.isPending}>
            {t("libraries.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** One group of libraries, each a row that leads to its page. */
function List({ libraries, external }: { libraries: LibraryCounts[]; external: boolean }) {
  return (
    <Rows list>
      {libraries.map((library) => (
        <li key={library.slug} className="min-w-0">
          <RowLink
            link={{ to: "/admin/libraries/$library", params: { library: library.slug }, search: (search) => search }}
            icon={external ? <DriveIcon size={20} /> : <PhotosIcon size={20} />}
            label={
              <span translate="no" className="font-semibold">
                {library.name}
              </span>
            }
            hint={
              <>
                {t("common.photos", { count: library.assets })} · <span data-format>{formatBytes(library.bytes)}</span>
                {library.trashed > 0 ? <> · {t("libraries.inTrash", { count: library.trashed })}</> : null}
              </>
            }
          />
        </li>
      ))}
    </Rows>
  );
}

export function Libraries() {
  const administrator = useAdministrator();
  const server = useServerState({ enabled: administrator });
  // Only the backup's answer says which libraries are external.
  const external = useBackup({ enabled: administrator }).data?.external_libraries;
  const [creating, setCreating] = useState(false);
  const [notice, setNotice] = useState("");
  return (
    <ConsolePage
      title={t("libraries.title")}
      query={server}
      actions={(state) =>
        state.fixed.includes("libraries") ? undefined : (
          <Button variant="go" onClick={() => setCreating(true)}>
            <AddIcon />
            {t("libraries.create")}
          </Button>
        )
      }
    >
      {(state) => {
        const kept = state.libraries.filter((library) => !external?.includes(library.slug));
        const outside = state.libraries.filter((library) => external?.includes(library.slug));
        return (
          <>
            {state.fixed.includes("libraries") ? <FixedNote /> : null}
            <output className="empty:sr-only text-muted">{notice}</output>
            {external === undefined ? (
              <Group label={t("libraries.title")}>
                <List libraries={state.libraries} external={false} />
              </Group>
            ) : (
              <>
                {kept.length > 0 ? (
                  <Group title={t("libraries.kept")} foot={t("libraries.lead")}>
                    <List libraries={kept} external={false} />
                  </Group>
                ) : null}
                <Group title={t("libraries.outside")} foot={t("libraries.outsideLead")}>
                  {outside.length > 0 ? (
                    <List libraries={outside} external />
                  ) : (
                    <Rows>
                      <Row icon={<DriveIcon size={20} />} label={t("libraries.noExternal")} />
                    </Rows>
                  )}
                </Group>
              </>
            )}
            {creating ? <CreateDialog onClose={() => setCreating(false)} onCreated={setNotice} /> : null}
          </>
        );
      }}
    </ConsolePage>
  );
}
