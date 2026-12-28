import { type ReactNode, useId } from "react";

/** The classes of an input, a select or a textarea: small for a mouse only, as iOS zooms in on text under 16 px. */
export const inputClass =
  "w-full min-h-11 min-w-0 rounded-lg border border-edge bg-bg px-3 py-2 text-input rail:pointer-fine:min-h-8 rail:pointer-fine:px-2.5 rail:pointer-fine:py-1 rail:pointer-fine:text-base text-ink aria-invalid:border-danger disabled:opacity-45";

/** A label, its control, a hint and an error, tied together for a screen reader. */
export function Field({
  label,
  error,
  hint,
  children,
}: {
  label: string;
  error?: string | null;
  hint?: string;
  children: (props: { id: string; "aria-describedby"?: string; "aria-invalid"?: true }) => ReactNode;
}) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const describedBy = [hint ? hintId : null, error ? errorId : null].filter(Boolean).join(" ") || undefined;
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <label htmlFor={id} className="font-medium">
        {label}
      </label>
      {children({ id, "aria-describedby": describedBy, "aria-invalid": error ? true : undefined })}
      {hint ? (
        <p id={hintId} className="text-sm text-muted">
          {hint}
        </p>
      ) : null}
      {error ? (
        <p id={errorId} className="text-danger">
          {error}
        </p>
      ) : null}
    </div>
  );
}
