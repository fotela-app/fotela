import { type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import type { Item } from "../../api/shapes";
import { t } from "../../i18n";
import { DownloadIcon } from "../../ui";
import { typeLabel } from "../timeline/groups";
import { OriginalLink } from "./Stage";

/** Whether the server can make a JPEG copy: it decodes what its thumbnail needs, so `thumb` says a decoder is present. */
export function hasCopy(item: Item): boolean {
  return item.thumb && (item.mime === "image/heic" || item.mime === "image/x-adobe-dng");
}

/**
 * The one download action of the viewer. It saves the original; for a photo the server can also give as a JPEG
 * copy, it opens a menu whose first item is still the original. `up` opens it above the button, at the bottom of a phone.
 */
export function Download({ item, className, labelClass, up = false }: { item: Item; className: string; labelClass: string; up?: boolean }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useId();

  useEffect(() => {
    if (!open) return;
    box.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    const away = (event: PointerEvent) => {
      if (!(event.target instanceof Node) || !box.current?.contains(event.target)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  if (!hasCopy(item)) {
    return (
      <OriginalLink item={item} title={t("viewer.downloadOriginal")} className={className}>
        <DownloadIcon size={26} />
        <span className={labelClass}>{t("viewer.download")}</span>
      </OriginalLink>
    );
  }

  const shut = () => {
    setOpen(false);
    button.current?.focus();
  };
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      // The menu closes, not the viewer around it.
      event.preventDefault();
      event.stopPropagation();
      shut();
      return;
    }
    if (event.key === "Tab") {
      setOpen(false);
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next =
      event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next]?.focus();
  };
  const entry = "flex min-h-11 items-center px-4 text-ink no-underline hover:bg-hover focus:bg-hover focus:outline-none";

  return (
    <div ref={box} className="relative flex-none">
      <button
        ref={button}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menu : undefined}
        title={t("viewer.download")}
        onClick={() => setOpen((was) => !was)}
        className={`${className} aria-expanded:bg-icon-hover`}
      >
        <DownloadIcon size={26} />
        <span className={labelClass}>{t("viewer.download")}</span>
      </button>
      {open ? (
        <div
          id={menu}
          role="menu"
          tabIndex={-1}
          aria-label={t("viewer.download")}
          onKeyDown={keys}
          className={`absolute right-0 z-10 ${up ? "bottom-full mb-1" : "top-full mt-1"} flex min-w-52 flex-col overflow-hidden rounded-lg border border-edge bg-surface py-1 shadow-panel`}
        >
          <OriginalLink item={item} className={entry} role="menuitem" onClick={() => setOpen(false)}>
            {t("viewer.originalOf", { type: typeLabel(item) ?? "" })}
          </OriginalLink>
          <a
            role="menuitem"
            href={`/api/v1/assets/${encodeURIComponent(item.id)}/jpeg`}
            download=""
            title={t("viewer.jpegCopyTitle")}
            onClick={() => setOpen(false)}
            className={entry}
          >
            {t("viewer.jpegCopy")}
          </a>
        </div>
      ) : null}
    </div>
  );
}
