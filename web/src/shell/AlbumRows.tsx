import { Link } from "@tanstack/react-router";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useAlbums } from "../api/queries";
import type { Album } from "../api/shapes";
import { t } from "../i18n";
import { AlbumIcon, CheckIcon, EllipsisIcon, menuItem, menuPanel, showSidebar } from "../ui";
import { setAlbumOrder, useAlbumOrder, type AlbumOrder } from "./sections";
import { navActive, navInactive, navLink } from "./SideNav";

declare module "@tanstack/history" {
  interface HistoryState {
    /** Set when the albums' page is asked to open its dialog for a new album. */
    newAlbum?: boolean;
  }
}

/** The albums in the chosen order: the last changed first (those no record changed last), or by name. */
function sorted(albums: Album[], order: AlbumOrder): Album[] {
  const at = (album: Album) => (album.changed === undefined ? 0 : Date.parse(album.changed.at));
  return [...albums].sort(order === "name" ? (a, b) => a.title.localeCompare(b.title) : (a, b) => at(b) - at(a));
}

/** A row for each album, with its cover. While the list loads or fails there are none: the albums' page says it. */
export function AlbumRows({ slug }: { slug: string }) {
  const albums = useAlbums(slug).data;
  const order = useAlbumOrder();
  return sorted(albums ?? [], order).map((album) => (
    <Link
      key={album.album_id}
      to="/albums/$slug/$albumId"
      params={{ slug, albumId: album.album_id }}
      translate="no"
      aria-label={album.title}
      title={album.title}
      className={navLink}
      activeProps={navActive}
      inactiveProps={navInactive}
    >
      {album.cover?.thumb ? (
        <img
          src={`/t/${encodeURIComponent(album.cover.id)}/256?v=${encodeURIComponent(album.cover.version)}`}
          alt=""
          loading="lazy"
          className="size-5 flex-none rounded-[4px] bg-tile object-cover"
        />
      ) : (
        <AlbumIcon size={18} />
      )}
      <span className="min-w-0 flex-1 truncate">{album.title}</span>
    </Link>
  ));
}

const MENU = "data-albums-menu";
const ITEMS = '[role="menuitem"], [role="menuitemradio"]';

// Escape in this menu is the menu's. `Sidebar`, open over the page, takes Escape at the window in capture and would
// close with it unless it was taken before: listening there from the start comes first.
window.addEventListener(
  "keydown",
  (event) => {
    if (event.key === "Escape" && event.target instanceof Element && event.target.closest(`[${MENU}]`) !== null) event.preventDefault();
  },
  true,
);

/**
 * The `···` beside the Albums heading: a new album, for a writer, and the order of the rows. The menu is in the page's
 * own layer (the sidebar clips what overflows it). Arrows, Home and End move between its items; Escape and Tab close it
 * and give the focus back to the button; a press outside it, a scroll or a new window size close it where the focus is.
 */
export function AlbumsMenu({ slug, writer }: { slug: string; writer: boolean }) {
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const order = useAlbumOrder();
  const close = useCallback((back: boolean) => {
    setOpen(false);
    if (back) opener.current?.focus({ preventScroll: true });
  }, []);

  useLayoutEffect(() => {
    const menu = box.current;
    const button = opener.current?.getBoundingClientRect();
    if (!open || menu === null || button === undefined) return;
    // Under the button, its right edge at the button's, or above it where the window ends first.
    const below = button.bottom + 4;
    const above = button.top - 4 - menu.offsetHeight;
    menu.style.left = `${Math.max(8, button.right - menu.offsetWidth)}px`;
    menu.style.top = `${below + menu.offsetHeight > window.innerHeight - 8 && above >= 8 ? above : below}px`;
    menu.querySelector<HTMLElement>(ITEMS)?.focus({ preventScroll: true });
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && (box.current?.contains(target) || opener.current?.contains(target))) return;
      close(false);
    };
    const gone = () => close(false);
    document.addEventListener("pointerdown", away, true);
    window.addEventListener("scroll", gone, { capture: true, passive: true });
    window.addEventListener("resize", gone);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      window.removeEventListener("scroll", gone, { capture: true });
      window.removeEventListener("resize", gone);
    };
  }, [open, close]);

  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape" || event.key === "Tab") {
      // The menu closes, not the selection or the sidebar around it.
      event.preventDefault();
      event.stopPropagation();
      close(true);
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>(ITEMS)];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next =
      event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next]?.focus();
  };

  const sort = (value: AlbumOrder, label: string) => (
    <button
      type="button"
      role="menuitemradio"
      aria-checked={order === value}
      onClick={() => {
        setAlbumOrder(value);
        close(true);
      }}
      className={menuItem}
    >
      <span className="flex w-4 flex-none">{order === value ? <CheckIcon size={14} /> : null}</span>
      {label}
    </button>
  );

  return (
    <>
      <button
        ref={opener}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("shell.albumsMore")}
        title={t("shell.albumsMore")}
        onClick={() => setOpen((was) => !was)}
        className="flex size-11 flex-none items-center justify-center rounded-full border-0 bg-transparent p-0 text-muted opacity-0 group-focus-within/head:opacity-100 group-hover/head:opacity-100 hover:bg-hover hover:text-ink aria-expanded:opacity-100 pointer-coarse:opacity-100 rail:pointer-fine:size-5.5"
      >
        <EllipsisIcon size={16} />
      </button>
      {open
        ? createPortal(
            <div ref={box} role="menu" tabIndex={-1} aria-label={t("shell.albumsMore")} onKeyDown={keys} {...{ [MENU]: true }} className={`${menuPanel} fixed z-50`}>
              {writer ? (
                <>
                  <Link
                    to="/albums/$slug"
                    params={{ slug }}
                    state={{ newAlbum: true }}
                    role="menuitem"
                    onClick={() => {
                      close(true);
                      // Over the page the sidebar would stay in the way where the albums' page was already shown.
                      showSidebar(false, false);
                    }}
                    className={menuItem}
                  >
                    <span className="w-4 flex-none" />
                    {t("shell.newAlbum")}
                  </Link>
                  <hr className="mx-2 my-1 border-line" />
                </>
              ) : null}
              {sort("changed", t("shell.sortChanged"))}
              {sort("name", t("shell.sortName"))}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
