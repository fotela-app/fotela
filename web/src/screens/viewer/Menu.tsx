import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";

/** The look of an item of a `Menu`. */
export const menuEntry =
  "flex min-h-11 w-full cursor-pointer items-center gap-3 border-0 bg-transparent px-4 text-left text-base text-ink no-underline hover:bg-hover focus:bg-hover focus:outline-none";

const ITEM = '[role="menuitem"], [role="menuitemcheckbox"]';

/**
 * A button named `label` that opens a menu below it. The first item takes the focus; the arrows, Home and End move it;
 * Escape closes the menu (not the viewer around it) and gives the focus back to the button; Tab and a press outside
 * close it. `children` is given the function that closes it, which gives the focus back to the button.
 */
export function Menu({ label, icon, className, children }: { label: string; icon: ReactNode; className: string; children: (close: () => void) => ReactNode }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useId();
  const opener = useId();

  useEffect(() => {
    if (!open) return;
    box.current?.querySelector<HTMLElement>(ITEM)?.focus();
    const away = (event: PointerEvent) => {
      if (!(event.target instanceof Node) || !box.current?.contains(event.target)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  // Chosen: the menu closes, and the focus is on its button again.
  const done = () => {
    setOpen(false);
    document.getElementById(opener)?.focus();
  };

  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      button.current?.focus();
      return;
    }
    if (event.key === "Tab") {
      setOpen(false);
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    // Nor do the arrows step to another photo.
    event.stopPropagation();
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>(ITEM)];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next =
      event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next]?.focus();
  };

  return (
    <div ref={box} className="relative flex flex-none">
      <button
        ref={button}
        id={opener}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menu : undefined}
        aria-label={label}
        title={label}
        onClick={() => setOpen((was) => !was)}
        className={className}
      >
        {icon}
      </button>
      {open ? (
        <div
          id={menu}
          role="menu"
          tabIndex={-1}
          aria-label={label}
          onKeyDown={keys}
          className="absolute top-full right-0 z-20 mt-1 flex min-w-52 flex-col overflow-hidden rounded-lg border border-line bg-surface py-1 shadow-panel"
        >
          {children(done)}
        </div>
      ) : null}
    </div>
  );
}
