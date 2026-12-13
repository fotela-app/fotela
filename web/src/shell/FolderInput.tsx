import { useEffect, useRef } from "react";
import { useFolderDialog, useFolderDialogHere } from "../api/queries";
import { t } from "../i18n";
import { Button, inputClass } from "../ui";
import { ErrorText } from "./ErrorText";

/**
 * A folder on the computer the server runs on, for an administrator: its path typed, or, when this page is open on
 * that computer and its system has a folder dialog (`folder_dialog` of `GET /api/admin/server`), chosen with that
 * dialog, which opens on this screen and starts at the folder typed. Choosing only fills the field. The browser keeps
 * the keyboard while the dialog is open, so the page says to click it; leaving the form closes the dialog.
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
  /** What the dialog says above its list: which folder is wanted. */
  prompt: string;
  name?: string;
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: true;
}) {
  const here = useFolderDialogHere();
  const choose = useFolderDialog();
  const asking = useRef<AbortController | null>(null);
  useEffect(() => () => asking.current?.abort(), []);
  const start = value.trim();
  const open = () => {
    const controller = new AbortController();
    asking.current = controller;
    choose.mutate(start === "" ? { prompt, signal: controller.signal } : { prompt, start, signal: controller.signal }, {
      onSuccess: (answer) => {
        if (answer?.dir != null) onChange(answer.dir);
      },
    });
  };
  return (
    <>
      <div className="flex min-w-0 gap-2">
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
        {here ? (
          <Button className="flex-none" onClick={open} disabled={choose.isPending}>
            {t("common.chooseFolder")}
          </Button>
        ) : null}
      </div>
      {choose.isPending ? <output className="text-sm text-muted">{t("common.folderDialogOpen")}</output> : null}
      <ErrorText error={choose.error} />
    </>
  );
}
