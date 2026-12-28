import type * as React from "react";

// 28 px high for a mouse, 44 for a finger and on a phone. The border is for a theme of forced colours, which draws no ground.
const base =
  "inline-flex min-h-11 items-center justify-center gap-1.5 rounded-full border border-transparent px-4 text-base font-medium disabled:opacity-45 disabled:cursor-default cursor-pointer rail:pointer-fine:min-h-7 rail:pointer-fine:px-3.25";

// Under the pointer a shade is laid over a see-through ground: a filter would not change it. `bad` takes its own colour's,
// which leaves its text readable.
const variants = {
  plain: "bg-pressed text-ink enabled:hover:bg-[linear-gradient(var(--hover),var(--hover))]",
  go: "bg-accent text-on-accent font-semibold enabled:hover:brightness-110",
  bare: "bg-transparent text-accent enabled:hover:bg-hover",
  bad: "bg-field text-danger enabled:hover:bg-danger/10",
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

/** The main button's look, for a link of the page. */
export const goLink = `${base} bg-accent text-center font-semibold text-on-accent no-underline hover:brightness-110`;

/** A link that looks as a push button does: it leaves this page. */
export function ButtonLink({ variant = "plain", className, children, ...rest }: { variant?: "plain" | "go" } & React.ComponentProps<"a">) {
  return (
    <a className={[variant === "go" ? goLink : `${base} bg-pressed text-center text-ink hover:bg-[linear-gradient(var(--hover),var(--hover))]`, className].filter(Boolean).join(" ")} {...rest}>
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
        "inline-flex size-11 rail:pointer-fine:size-8 flex-none items-center justify-center rounded-full border-0 bg-transparent text-inherit cursor-pointer enabled:hover:bg-icon-hover disabled:opacity-25 disabled:cursor-default aria-pressed:bg-icon-hover",
        className,
      ]
        .filter(Boolean)
        .join(" ")}
    >
      {children}
    </button>
  );
}
