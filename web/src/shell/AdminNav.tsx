// Administration's own sidebar, the list of its pages, and the row that leads to it.
import { Link, type LinkProps } from "@tanstack/react-router";
import { Fragment } from "react";
import { t } from "../i18n";
import { BackIcon, Dot, DownloadIcon, DriveIcon, DuplicatesIcon, FaceBoxIcon, GlobeIcon, PhotosIcon, PinIcon, ProcessorIcon, SearchIcon, ServerIcon, ShieldIcon } from "../ui";
import { useAdministrator } from "./SettingsFrame";
import { type AdminSection, backupState, StandingLine, toneOf, useStanding, worstOf } from "./standing";
import { useCurrentLibrary } from "./useCurrentLibrary";

/** The pages of administration under their headings, in the order they are offered, each with its icon. */
export const ADMIN_PAGES = [
  { heading: undefined, pages: [{ section: undefined, name: "admin.overview", Icon: ServerIcon }] },
  {
    heading: "shell.photos",
    pages: [
      { section: "libraries", name: "shell.libraries", Icon: PhotosIcon },
      { section: "imports", name: "admin.imports", Icon: DownloadIcon },
      { section: "search", name: "shell.search", Icon: SearchIcon },
      { section: "faces", name: "faces.consoleTitle", Icon: FaceBoxIcon },
      { section: "duplicates", name: "similar.title", Icon: DuplicatesIcon },
      { section: "places", name: "places.title", Icon: PinIcon },
    ],
  },
  {
    heading: "admin.care",
    pages: [
      { section: "backup", name: "shell.backup", Icon: DriveIcon },
      { section: "maintenance", name: "admin.checks", Icon: ShieldIcon },
    ],
  },
  {
    heading: "shell.server",
    pages: [
      { section: "address", name: "admin.address", Icon: GlobeIcon },
      { section: "system", name: "admin.system", Icon: ProcessorIcon },
    ],
  },
] as const;

// A row as the photos' sidebar draws it (`SideNav`): 28 px, 44 for a finger.
const link =
  "group flex min-h-11 min-w-0 items-center gap-2 rounded-[7px] px-2 no-underline hover:bg-hover focus-visible:-outline-offset-2 aria-[current=page]:bg-pressed aria-[current=page]:font-semibold rail:pointer-fine:min-h-7";
const tile = "flex w-5 flex-none justify-center text-accent";

/** What a page's dot says: what is wrong there, and of Backup also that all is well. */
function markOf({ troubles, reads }: ReturnType<typeof useStanding>, section: AdminSection) {
  const mine = troubles.filter((one) => one.section === section);
  const tone = worstOf(mine);
  // Of several, the first of the worst is named.
  const worst = mine.find((one) => one.tone === tone);
  if (worst !== undefined) return { tone: worst.tone, said: worst.title };
  if (section === "backup" && reads.backup !== undefined && backupState(reads.backup).kind === "done") {
    return { tone: "ok" as const, said: t("admin.backedUp") };
  }
  return undefined;
}

/** The sidebar of administration: the way back to the photos, then its pages. */
export function AdminNav() {
  const library = useCurrentLibrary();
  const standing = useStanding();
  const back = (
    <>
      <span className={tile}>
        <BackIcon size={16} />
      </span>
      <span className="min-w-0 break-words">{t("shell.photos")}</span>
    </>
  );
  const page = (section: AdminSection | undefined): LinkProps =>
    section === undefined
      ? // The pages below Overview's address are not its own, unlike those below a section's.
        { to: "/admin", activeOptions: { exact: true, includeSearch: false } }
      : { to: "/admin/$section", params: { section }, activeOptions: { includeSearch: false } };
  return (
    <nav aria-label={t("admin.title")} className="flex flex-col gap-4">
      {library ? (
        <Link to="/photos/$slug" params={{ slug: library.slug }} className={link}>
          {back}
        </Link>
      ) : (
        <Link to="/" activeOptions={{ exact: true }} className={link}>
          {back}
        </Link>
      )}
      <div className="flex flex-col">
        {ADMIN_PAGES.map(({ heading, pages }) => (
          <Fragment key={heading ?? ""}>
            {heading === undefined ? null : <h2 className="px-2 pt-4 pb-1 text-xs font-semibold text-muted">{t(heading)}</h2>}
            <ul className="flex flex-col">
              {pages.map(({ section, name, Icon }) => {
                const mark = section === undefined ? undefined : markOf(standing, section);
                return (
                  <li key={name}>
                    <Link
                      {...page(section)}
                      search={{ library: library?.slug }}
                      className={link}
                      {...(mark ? { "aria-description": mark.said } : {})}
                    >
                      <span className={tile}>
                        <Icon size={18} />
                      </span>
                      <span className="min-w-0 flex-1 break-words">{t(name)}</span>
                      {mark ? <Dot tone={mark.tone} /> : null}
                    </Link>
                  </li>
                );
              })}
            </ul>
          </Fragment>
        ))}
      </div>
    </nav>
  );
}

/** The server's picture, its dot at the lower right corner. `large` is that of a row of More. */
export function AdminBadge({ tone, large = false }: { tone: "ok" | "attention" | "bad" | undefined; large?: boolean }) {
  return (
    <span className={`relative inline-flex flex-none items-center justify-center rounded-lg bg-field text-accent ${large ? "size-10" : "size-7"}`}>
      <ServerIcon size={large ? 20 : 17} />
      {tone === undefined ? null : (
        <span className={`absolute -right-0.5 -bottom-0.5 flex rounded-full ring-2 ${large ? "ring-group" : "ring-sidebar"}`}>
          <Dot tone={tone} />
        </span>
      )}
    </span>
  );
}

/** At the foot of the sidebar, for administrators only: the way to administration, and how the server stands. */
export function AdminRow() {
  const administrator = useAdministrator();
  const standing = useStanding();
  const library = useCurrentLibrary();
  if (!administrator) return null;
  return (
    <Link
      to="/admin"
      search={{ library: library?.slug }}
      activeOptions={{ includeSearch: false }}
      className="group flex min-h-11 min-w-0 items-center gap-2.25 rounded-[9px] px-2 py-1 no-underline hover:bg-hover aria-[current=page]:bg-pressed aria-[current=page]:font-semibold"
    >
      <AdminBadge tone={toneOf(standing)} />
      <span className="min-w-0 leading-tight">
        <span className="block break-words">{t("admin.title")}</span>
        <span className="block text-xs font-normal break-words text-muted group-aria-[current=page]:text-ink">
          <StandingLine standing={standing} />
        </span>
      </span>
    </Link>
  );
}
