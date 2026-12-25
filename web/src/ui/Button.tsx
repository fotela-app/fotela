import type * as React from "react";

const base =
  "inline-flex min-h-11 items-center justify-center gap-2 rounded border px-4 text-base disabled:opacity-45 disabled:cursor-default cursor-pointer";

const variants = {
  plain: "border-edge bg-surface text-ink enabled:hover:bg-hover",
  go: "border-accent bg-accent text-on-accent font-semibold enabled:hover:brightness-110",
  bare: "border-transparent bg-transparent text-accent font-semibold enabled:hover:bg-hover",
  bad: "border-danger bg-surface text-danger enabled:hover:bg-hover",
};

/** A push button. It is not a submit button unless it says so. */
export function Button({
  variant = "plain",
  className,
  type = "button",
  ...rest
}: { variant?: "plain" | "go" | "bare" | "bad" } & React.ComponentProps<"button">) {
  return <button type={type} className={[base, variants[variant], className].filter(Boolean).join(" ")} {...rest} />;
}

/** A link that looks as a push button does: it leaves this page. */
export function ButtonLink({ className, children, ...rest }: React.ComponentProps<"a">) {
  return (
    <a className={[base, "border-edge bg-surface text-center text-ink hover:bg-hover", className].filter(Boolean).join(" ")} {...rest}>
      {children}
    </a>
  );
}

/** A round button that shows an icon. Its name is `label`, shown as a tooltip too. */
export function IconButton({
  label,
  className,
  children,
  type = "button",
  ...rest
}: { label: string } & React.ComponentProps<"button">) {
  return (
    <button
      {...rest}
      type={type}
      aria-label={label}
      title={label}
      className={[
        "inline-flex size-11 flex-none items-center justify-center rounded-full border-0 bg-transparent text-inherit cursor-pointer enabled:hover:bg-icon-hover disabled:opacity-25 disabled:cursor-default aria-pressed:bg-icon-hover",
        className,
      ]
        .filter(Boolean)
        .join(" ")}
    >
      {children}
    </button>
  );
}
