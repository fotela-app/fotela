// The links between a page and the pages under it: a row that leads to one, and the way back from it.
// They are here and not in `ui`, which knows no router.
import { Link, type LinkProps } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { BackIcon, circle, NextIcon, rowLook } from "../ui";

/**
 * A row that leads to another page: an icon, what is there (with a line more beneath), its value at
 * the end and the sign that it goes on. `tone` colours the icon alone; `description` says what a dot
 * or a colour in the row says.
 */
export function RowLink({
  link,
  icon,
  label,
  hint,
  tone,
  children,
  description,
}: {
  link: LinkProps;
  icon?: ReactNode;
  label: ReactNode;
  hint?: ReactNode;
  tone?: "ok" | "attention" | "bad";
  children?: ReactNode;
  description?: string;
}) {
  const colour = tone === "ok" ? "text-good" : tone === "attention" ? "text-attention" : tone === "bad" ? "text-danger" : "text-muted";
  return (
    <Link {...link} className={rowLook} {...(description === undefined ? {} : { "aria-description": description })}>
      {icon === undefined ? null : <span className={`flex flex-none ${colour}`}>{icon}</span>}
      <span className="flex min-w-0 flex-[1_1_8rem] flex-col gap-0.5">
        <span className="min-w-0 break-words">{label}</span>
        {hint === undefined || hint === null ? null : <span className="text-xs text-muted">{hint}</span>}
      </span>
      {children === undefined || children === null ? null : (
        <span className="flex min-w-0 flex-wrap items-center justify-end gap-2 break-words text-right text-muted">{children}</span>
      )}
      <span className="flex flex-none text-edge">
        <NextIcon size={14} />
      </span>
    </Link>
  );
}

/** The round back link of a page's toolbar, to the page it is under. */
export function BackLink({ link, label }: { link: LinkProps; label: string }) {
  return (
    <Link {...link} aria-label={label} title={label} className={circle}>
      <BackIcon size={18} />
    </Link>
  );
}
