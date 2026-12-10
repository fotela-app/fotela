import { useState } from "react";
import { useOp, type OneOp } from "../../api/queries";
import type { Asset } from "../../api/shapes";
import { formatOffset, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Field, inputClass } from "../../ui";
import { fromInput, toInput } from "./captured";

/** Which field of the form takes the focus when it opens. */
export type EditFocus = "title" | "captured";

/** The form for the title, the description and the capture time of one asset. */
export function EditDetails({ asset, slug, focus, onDone }: { asset: Asset; slug: string; focus: EditFocus; onDone(): void }) {
  const op = useOp(slug);
  const [title, setTitle] = useState(asset.title ?? "");
  const [description, setDescription] = useState(asset.description ?? "");
  const [captured, setCaptured] = useState(toInput(asset.captured));

  async function save(event: React.FormEvent) {
    event.preventDefault();
    const send = (name: string, text: string, before: string | undefined): OneOp | null => {
      const value = text.trim();
      if (text === (before ?? "")) return null;
      if (value === "") return before === undefined ? null : { op: "field.clear", args: { asset: asset.id, name } };
      // Only spaces added or taken away around it: unchanged.
      if (value === (before ?? "").trim()) return null;
      return { op: "field.set", args: { asset: asset.id, name, value } };
    };
    const steps: (OneOp | null)[] = [send("title", title, asset.title), send("description", description, asset.description)];
    const local = fromInput(captured);
    if (local !== null && local !== toInput(asset.captured)) {
      const value = asset.captured_offset_min === undefined ? { local } : { local, offset_min: asset.captured_offset_min };
      steps.push({ op: "field.set", args: { asset: asset.id, name: "captured", value } });
    }
    try {
      for (const step of steps) if (step !== null) await op.mutateAsync(step);
    } catch {
      return; // what was saved stays saved; the error shows under the form
    }
    onDone();
  }

  return (
    <form onSubmit={(event) => void save(event)} className="flex flex-col gap-4 py-1" noValidate>
      <Field label={t("viewer.titleField")}>
        {(props) => <input {...props} autoFocus={focus === "title"} className={inputClass} value={title} onChange={(event) => setTitle(event.target.value)} />}
      </Field>
      <Field label={t("viewer.descriptionField")}>
        {(props) => (
          <textarea {...props} rows={3} className={inputClass} value={description} onChange={(event) => setDescription(event.target.value)} />
        )}
      </Field>
      <Field
        label={t("viewer.capturedField")}
        hint={asset.captured_offset_min === undefined ? t("viewer.noOffset") : formatOffset(asset.captured_offset_min)}
      >
        {(props) => (
          <input {...props} autoFocus={focus === "captured"} type="datetime-local" step="1" className={inputClass} value={captured} onChange={(event) => setCaptured(event.target.value)} />
        )}
      </Field>
      <div className="flex flex-wrap justify-end gap-2">
        <Button onClick={onDone}>{t("common.cancel")}</Button>
        <Button type="submit" variant="go" disabled={op.isPending}>
          {t("common.save")}
        </Button>
      </div>
      <ErrorText error={op.error} />
    </form>
  );
}
