import type { ReactNode } from "react";

const tones = {
  plain: "text-muted",
  warn: "rounded px-3.5 py-3 bg-warn text-warn-ink",
  error: "text-danger",
};

/**
 * A message in a paragraph. It renders even when empty, so that a screen reader
 * hears a later change of its text.
 */
export function Notice({
  tone = "plain",
  children,
  role,
}: {
  tone?: "plain" | "warn" | "error";
  role?: "status" | "note" | "alert";
  children?: ReactNode;
}) {
  return (
    <p role={role} className={tones[tone]}>
      {children}
    </p>
  );
}
