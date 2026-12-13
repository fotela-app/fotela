import { useFolderDialog, useFolderDialogHere } from "../api/queries";
import { t } from "../i18n";
import { Button, inputClass } from "../ui";
import { ErrorText } from "./ErrorText";

/**
 * A folder on the computer the server runs on, for an administrator: its path typed, or, when this page is open on
 * that computer and its system has a folder dialog (`folder_dialog` of `GET /api/admin/server`), chosen with that
 * dialog, which opens on this screen and starts at the folder typed. Choosing only fills the field.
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
  const start = value.trim();
  const open = () =>
    choose.mutate(start === "" ? { prompt } : { prompt, start }, {
      onSuccess: (answer) => {
        if (answer?.dir != null) onChange(answer.dir);
      },
    });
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
      <ErrorText error={choose.error} />
    </>
  );
}
