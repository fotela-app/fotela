import { createContext, type ReactNode, type Ref, useContext } from "react";
import { t } from "../i18n";
import { circle } from "./Glass";
import { SidebarIcon } from "./icons";
import { toggleSidebar, useSidebar, useToolbarHere } from "./sidebar";

/** What a page's toolbar says at its left: the page's `h1` and a line more under it. */
export type Heading = {
  /** Text, or an element that keeps itself (the dates in view). Cut where it does not fit; the whole of a text is its tooltip. */
  title: ReactNode;
  /** False for a name a person gave (an album's, a tag's), which the browser is not to translate. */
  translate?: boolean;
  /** The title is not the page's `h1`: the page has one of its own. */
  plain?: boolean;
  subtitle?: ReactNode;
  /** A `circle` link to the list it is in. */
  back?: ReactNode;
  /** Before the title: a person's face. */
  lead?: ReactNode;
  /** The page's own groups of tools, each a `capsule`. */
  actions?: ReactNode;
  /** For a page that gives its heading the focus. */
  headingRef?: Ref<HTMLHeadingElement>;
};

/** The way back of every page under it that names none: on a phone, the settings' to More. */
export const PageBack = createContext<ReactNode>(undefined);

const TITLE = "m-0 truncate text-md leading-tight font-bold tracking-[-0.01em] max-rail:text-lg";

/** The button of a hidden sidebar; a phone has tabs instead. */
export function ShowSidebar({ room }: { room: boolean }) {
  return (
    <button
      type="button"
      data-show-sidebar
      aria-label={t("shell.showSidebar")}
      title={t("shell.showSidebar")}
      aria-expanded={false}
      onClick={() => toggleSidebar(true, room)}
      className={`${circle} max-rail:hidden`}
    >
      <SidebarIcon size={18} />
    </button>
  );
}

/**
 * The toolbar of a page: 52 px that stay at the top while the document scrolls under them. It has no ground of its own
 * but a fade of the page's into the photos; the controls on it are on glass. While the sidebar is hidden it holds the
 * button that shows it. `over` takes the title's place for a while (how many are selected), the `h1` staying for a
 * screen reader. `children` are the groups at the right, which measure themselves by the bar (`@min-[...]:`), as wide as
 * the page is beside the sidebar.
 */
export function PageBar({
  heading,
  over,
  children,
  ref,
}: {
  heading: Heading;
  over?: { title: ReactNode; subtitle?: ReactNode; back?: ReactNode } | undefined;
  children?: ReactNode;
  ref?: Ref<HTMLDivElement>;
}) {
  const { shown, room } = useSidebar();
  useToolbarHere();
  const inherited = useContext(PageBack);
  const back = heading.back ?? inherited;
  const text = typeof heading.title === "string" ? heading.title : undefined;
  const translate = heading.translate === false ? "no" : undefined;
  const subtitle = over === undefined ? heading.subtitle : over.subtitle;
  return (
    <div
      ref={ref}
      data-toolbar
      className="@container sticky top-0 z-20 flex h-13 items-center gap-2 px-2.5 before:pointer-events-none before:absolute before:inset-x-0 before:top-0 before:-bottom-1.75 before:-z-1 before:bg-[linear-gradient(var(--bg)_50%,color-mix(in_srgb,var(--bg)_90%,transparent)_76%,transparent)] rail:pr-3 rail:pl-4"
    >
      {shown ? null : <ShowSidebar room={room} />}
      {over === undefined ? back : over.back}
      {over === undefined ? heading.lead : null}
      <div className="mr-auto min-w-0 pl-1">
        {/* On a phone how many are selected takes two lines rather than being cut: the actions leave it little room. */}
        {over === undefined ? null : <p className="m-0 text-md leading-tight font-bold tracking-[-0.01em] max-rail:break-words rail:truncate">{over.title}</p>}
        {heading.plain === true ? (
          over === undefined ? (
            <div className={TITLE}>{heading.title}</div>
          ) : null
        ) : (
          <h1
            ref={heading.headingRef}
            tabIndex={heading.headingRef === undefined ? undefined : -1}
            translate={translate}
            title={text}
            className={over === undefined ? `${TITLE} outline-none` : "sr-only"}
          >
            {heading.title}
          </h1>
        )}
        {subtitle === undefined || subtitle === null ? null : (
          <div data-format title={typeof subtitle === "string" ? subtitle : undefined} className="truncate text-xs leading-tight text-muted">
            {subtitle}
          </div>
        )}
      </div>
      {children}
      {over === undefined ? heading.actions : null}
    </div>
  );
}
