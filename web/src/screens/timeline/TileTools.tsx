import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useMoveToTrash, useOp } from "../../api/queries";
import type { Item } from "../../api/shapes";
import { t } from "../../i18n";
import { selection } from "../../organise/selection";
import { ErrorText } from "../../shell/ErrorText";
import { Button, DownloadIcon, EllipsisIcon, HeartIcon, NextIcon, TrashIcon } from "../../ui";
import { hasCopy } from "../viewer/Download";
import { OriginalLink } from "../viewer/Stage";

/** A tool's circle, the room kept between it and the tile's edges, and the gap between the two. */
export const TOOL = 26;
const INSET = 8;
const GAP = 6;
/** Where the `···` stands from the tile's right edge (`right-1.5`), and its menu with it. */
const EDGE = 6;
/** The room the tools need: both, or the menu alone. */
const BOTH = INSET + TOOL + GAP + TOOL + INSET;
const ONE = INSET + TOOL + INSET;

/** Where the tools are drawn (`shown`): where a pointer can hover and from the rail's width. */
export const toolsDrawn = () => typeof window.matchMedia !== "function" || window.matchMedia("(min-width: 600px) and (hover: hover)").matches;

/** Which tools fit a tile this wide: none on a sliver of a photo. */
export const toolsFor = (width: number): "both" | "menu" | null => (width >= BOTH ? "both" : width >= ONE ? "menu" : null);

// Drawn where a pointer can hover and from the rail's width: a phone has the long press and its selection bar.
const tool =
  "absolute hidden size-[26px] items-center justify-center rounded-full text-on-badge transition-[opacity,background-color] hover:bg-badge/70 rail:[@media(hover:hover)]:flex";
const unshown = "opacity-0 group-hover:opacity-100 group-has-[:focus-visible]:opacity-100";
// A favourite's heart stays when the pointer leaves, without its disc: as the tile draws it at rest.
const loves =
  "[filter:drop-shadow(0_0_3px_rgb(0_0_0/0.65))] group-hover:bg-badge/50 group-hover:[filter:none] group-has-[:focus-visible]:bg-badge/50 group-has-[:focus-visible]:[filter:none]";
const entry =
  "flex min-h-8 w-full items-center gap-[9px] rounded-[6px] px-[9px] py-[7px] text-left text-sm text-ink no-underline hover:bg-hover focus:bg-hover focus:outline-none";

/**
 * The heart and the `···` of a writer's tile, over its top left and top right corners, `top` px down, and the menu `···`
 * opens: Open, Favourite, Download, Move to trash. Each action is one operation for this one photo. The tile draws these only while
 * they can be used (`Tile`); `onHold` asks it to keep them while the menu is open, an action is under way, or its error
 * is shown. They are not Tab stops (the grid has one, the tile): Shift+F10 or the menu key on the tile opens the menu.
 */
export function TileTools({
  item,
  name,
  slug,
  opener,
  top,
  fits,
  onHold,
}: {
  item: Item;
  /** The photo's name, as its check says it. */
  name: string;
  slug: string;
  /** The tile's link: the menu's place, where the focus goes back, and what Open clicks. */
  opener: RefObject<HTMLAnchorElement | null>;
  top: number;
  /** The buttons that fit the tile; with none, the menu still opens from the keys. */
  fits: "both" | "menu" | null;
  onHold: (holding: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const favourite = useOp(slug);
  const trash = useMoveToTrash(slug);
  const more = useRef<HTMLButtonElement>(null);
  // While the menu is on its way the photo's favourite is what was asked for.
  const asked = favourite.isPending ? (favourite.variables.args["value"] as boolean) : undefined;
  const loved = asked ?? item.favorite === true;
  const error = favourite.error ?? trash.error;
  const holding = open || favourite.isPending || trash.isPending || error !== null;
  useEffect(() => onHold(holding), [holding, onHold]);

  // The keys that open a context menu open this one, from the tile.
  useEffect(() => {
    const link = opener.current;
    if (link === null) return;
    // A key opened the menu: the browser's own menu that may follow is not shown.
    let keyed = false;
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
      event.preventDefault();
      keyed = true;
      setOpen(true);
    };
    const onContextMenu = (event: MouseEvent) => {
      if (!keyed) return;
      keyed = false;
      event.preventDefault();
    };
    link.addEventListener("keydown", onKey);
    link.addEventListener("contextmenu", onContextMenu);
    return () => {
      link.removeEventListener("keydown", onKey);
      link.removeEventListener("contextmenu", onContextMenu);
    };
  }, [opener]);

  const closeMenu = useCallback(
    (back: boolean) => {
      setOpen(false);
      if (back) opener.current?.focus({ preventScroll: true });
    },
    [opener],
  );
  const toggleFavourite = () => {
    if (favourite.isPending) return;
    favourite.mutate({ op: "favorite.set", args: { assets: [item.id], value: !loved } });
  };
  const moveToTrash = () => {
    if (trash.isPending) return;
    // Whatever becomes of it, it is no longer among what the selection bar acts on.
    selection.unselect([item.id]);
    trash.mutate(item.id);
  };

  const shown = holding ? "" : unshown;
  return (
    <>
      {fits === "both" ? (
        <button
          type="button"
          tabIndex={-1}
          aria-pressed={loved}
          aria-label={t("timeline.favouriteOf", { name })}
          title={t("timeline.favourite")}
          onClick={toggleFavourite}
          className={`${tool} left-1.5 z-11 ${loved ? loves : `bg-badge/50 ${shown}`}`}
          style={{ top }}
        >
          <HeartIcon size={14} filled={loved} />
        </button>
      ) : null}
      {fits === null ? null : (
        <button
          ref={more}
          type="button"
          tabIndex={-1}
          aria-haspopup="menu"
          aria-expanded={open}
          aria-label={t("timeline.moreOf", { name })}
          title={t("timeline.more")}
          onClick={() => setOpen((was) => !was)}
          className={`${tool} right-1.5 bg-badge/50 ${shown}`}
          style={{ top }}
        >
          <EllipsisIcon size={14} />
        </button>
      )}
      {open ? (
        <TileMenu
          item={item}
          name={name}
          opener={opener}
          more={more}
          top={top}
          loved={loved}
          onClose={closeMenu}
          onOpen={() => opener.current?.click()}
          onFavourite={toggleFavourite}
          onTrash={moveToTrash}
        />
      ) : null}
      {error !== null
        ? createPortal(
            <output className="fixed bottom-4 left-1/2 z-40 flex max-w-[calc(100vw-2rem)] -translate-x-1/2 items-center gap-4 rounded-xl border border-line bg-surface px-4 py-2 shadow-panel">
              <ErrorText error={error} />
              <Button
                onClick={() => {
                  favourite.reset();
                  trash.reset();
                }}
              >
                {t("organise.dismiss")}
              </Button>
            </output>,
            document.body,
          )
        : null}
    </>
  );
}

/**
 * The menu of a tile, in the page's own layer (a tile clips what overflows it): under the `···`, or above it where the
 * window ends first. Arrows, Home and End move between its items; Escape and Tab close it and give the focus back to the
 * tile; a press outside it, a scroll or a new window size close it where the focus is.
 */
function TileMenu({
  item,
  name,
  opener,
  more,
  top,
  loved,
  onClose,
  onOpen,
  onFavourite,
  onTrash,
}: {
  item: Item;
  name: string;
  opener: RefObject<HTMLAnchorElement | null>;
  more: RefObject<HTMLButtonElement | null>;
  top: number;
  loved: boolean;
  /** `back`: give the focus back to the tile. Stable, as the listeners of the menu are not made again. */
  onClose: (back: boolean) => void;
  onOpen: () => void;
  onFavourite: () => void;
  onTrash: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const menu = box.current;
    const tile = opener.current?.getBoundingClientRect();
    if (menu === null || tile === undefined) return;
    // Under the `···` (whose place on the tile is known even where it is not drawn), or above it.
    const below = tile.top + top + TOOL + GAP;
    const above = tile.top + top - GAP - menu.offsetHeight;
    menu.style.right = `${document.documentElement.clientWidth - tile.right + EDGE}px`;
    menu.style.top = `${below + menu.offsetHeight > window.innerHeight - INSET && above >= INSET ? above : below}px`;
    menu.querySelector<HTMLElement>('[role="menuitem"]')?.focus({ preventScroll: true });
  }, [opener, top]);

  useEffect(() => {
    const away = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && (box.current?.contains(target) || more.current?.contains(target))) return;
      onClose(false);
    };
    const gone = () => onClose(false);
    document.addEventListener("pointerdown", away, true);
    window.addEventListener("scroll", gone, { capture: true, passive: true });
    window.addEventListener("resize", gone);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      window.removeEventListener("scroll", gone, { capture: true });
      window.removeEventListener("resize", gone);
    };
  }, [more, onClose]);

  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape" || event.key === "Tab") {
      // The menu closes, not the selection or a window around it.
      event.preventDefault();
      event.stopPropagation();
      onClose(true);
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const items = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next =
      event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next]?.focus();
  };
  const act = (action: () => void, back: boolean) => () => {
    onClose(back);
    action();
  };
  const row = (icon: ReactNode, label: string) => (
    <>
      <span className="text-muted">{icon}</span>
      {label}
    </>
  );

  return createPortal(
    <div
      ref={box}
      role="menu"
      tabIndex={-1}
      aria-label={t("timeline.moreOf", { name })}
      onKeyDown={keys}
      className="fixed z-40 flex min-w-[190px] flex-col rounded-xl border border-line bg-surface p-[5px] shadow-panel"
    >
      <button type="button" role="menuitem" onClick={act(onOpen, false)} className={entry}>
        {row(<NextIcon size={15} />, t("timeline.open"))}
      </button>
      <button type="button" role="menuitem" onClick={act(onFavourite, true)} className={entry}>
        {row(<HeartIcon size={15} />, loved ? t("organise.unfavourite") : t("organise.favourite"))}
      </button>
      <OriginalLink item={item} role="menuitem" onClick={() => onClose(true)} className={entry}>
        {row(<DownloadIcon size={15} />, t("viewer.downloadOriginal"))}
      </OriginalLink>
      {hasCopy(item) ? (
        <a
          role="menuitem"
          href={`/api/v1/assets/${encodeURIComponent(item.id)}/jpeg`}
          download=""
          title={t("viewer.jpegCopyTitle")}
          onClick={() => onClose(true)}
          className={entry}
        >
          {row(<DownloadIcon size={15} />, t("timeline.downloadJpeg"))}
        </a>
      ) : null}
      <hr className="mx-1.5 my-1 border-line" />
      <button type="button" role="menuitem" onClick={act(onTrash, true)} className={entry}>
        {row(<TrashIcon size={15} />, t("viewer.moveToTrash"))}
      </button>
    </div>,
    document.body,
  );
}
