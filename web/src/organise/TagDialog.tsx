import { useState } from "react";
import { useTags } from "../api/queries";
import { t } from "../i18n";
import { Button, Dialog, Field, inputClass } from "../ui";

/** A tag name, Add or Remove (Remove only for a tag the library has). */
export function TagDialog({
  slug,
  onClose,
  onAdd,
  onRemove,
}: {
  slug: string;
  onClose(): void;
  onAdd(tag: string): void;
  onRemove(tag: string): void;
}) {
  const tags = useTags(slug).data ?? [];
  const [name, setName] = useState("");
  const [invalid, setInvalid] = useState<string | null>(null);
  const tag = name.trim();
  const known = tags.some((entry) => entry.name === tag);

  function check(): string | null {
    const bytes = new TextEncoder().encode(tag).length;
    if (bytes < 1) {
      setInvalid(t("organise.tagRequired"));
      return null;
    }
    if (bytes > 256) {
      setInvalid(t("organise.tagTooLong"));
      return null;
    }
    setInvalid(null);
    return tag;
  }

  return (
    <Dialog title={t("organise.tag")} onClose={onClose}>
      <form
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          const checked = check();
          if (checked !== null) onAdd(checked);
        }}
        className="mt-4 flex flex-col gap-3.5"
      >
        <Field label={t("organise.tagName")} error={invalid}>
          {(props) => (
            <>
              <input
                {...props}
                className={inputClass}
                list={`${props.id}-tags`}
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
              <datalist id={`${props.id}-tags`} translate="no">
                {tags.map((entry) => (
                  <option key={entry.name} value={entry.name}>
                    {entry.name}
                  </option>
                ))}
              </datalist>
            </>
          )}
        </Field>
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          {known ? (
            <Button
              variant="bad"
              onClick={() => {
                const checked = check();
                if (checked !== null) onRemove(checked);
              }}
            >
              {t("organise.remove")}
            </Button>
          ) : null}
          <Button type="submit" variant="go">
            {t("organise.add")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
