import { Link, useRouterState } from "@tanstack/react-router";
import { useFacesOn, useLibraries, useSession, useShared } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { AlbumIcon, HeartIcon, MoreIcon, NoDateIcon, PeopleIcon, TagIcon, PhotosIcon, TrashIcon } from "../ui";
import { LibraryList, LibraryPicker } from "./LibraryPicker";
import { useCurrentLibrary } from "./useCurrentLibrary";

export const navLink = "flex min-h-11 min-w-0 items-center justify-center gap-3.5 rounded px-3.5 wide:justify-start";
export const navActive = { className: "bg-tint text-tint-ink font-semibold" };
export const navInactive = { className: "hover:bg-hover" };

/** The sidebar: a rail of icons from 600 to 1100 px, the full list from 1100. */
export function SideNav() {
  const libraries = useLibraries().data ?? [];
  const session = useSession().data;
  const current = useCurrentLibrary();
  const shared = (useShared().data?.length ?? 0) > 0;
  // The address of one tag is not under the tags' own, which the link's own match does not cover.
  const onTag = useRouterState({ select: (state) => state.location.pathname.startsWith("/tag/") });
  // Shown only where the library finds faces and the account may see them (a 404 says it may not).
  const people = useFacesOn(current?.slug);
  // The review of faces is under People, at an address of its own.
  const onReview = useRouterState({ select: (state) => state.location.pathname.startsWith("/faces/") });
  return (
    <nav aria-label={t("shell.views")} className="flex flex-col gap-1 p-2 wide:p-3">
      {current ? (
        <>
          <Link
            to="/photos/$slug"
            params={{ slug: current.slug }}
            aria-label={t("shell.photos")}
            title={t("shell.photos")}
            className={navLink}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <PhotosIcon />
            <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.photos")}</span>
            <span data-format className="hidden text-muted wide:block">
              {formatNumber(current.dated)}
            </span>
          </Link>
          <Link
            to="/albums/$slug"
            params={{ slug: current.slug }}
            aria-label={t("shell.albums")}
            title={t("shell.albums")}
            className={navLink}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <AlbumIcon />
            <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.albums")}</span>
          </Link>
          {people ? (
            <Link
              to="/people/$slug"
              params={{ slug: current.slug }}
              aria-label={t("faces.people")}
              title={t("faces.people")}
              className={onReview ? `${navLink} ${navActive.className}` : navLink}
              aria-current={onReview ? "page" : undefined}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <PeopleIcon />
              <span className="hidden min-w-0 flex-1 break-words wide:block">{t("faces.people")}</span>
            </Link>
          ) : null}
          <Link
            to="/favorites/$slug"
            params={{ slug: current.slug }}
            aria-label={t("shell.favourites")}
            title={t("shell.favourites")}
            className={navLink}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <HeartIcon />
            <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.favourites")}</span>
          </Link>
          <Link
            to="/tags/$slug"
            params={{ slug: current.slug }}
            aria-label={t("shell.tags")}
            title={t("shell.tags")}
            className={onTag ? `${navLink} ${navActive.className}` : navLink}
            aria-current={onTag ? "page" : undefined}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <TagIcon />
            <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.tags")}</span>
          </Link>
          <Link
            to="/no-date/$slug"
            params={{ slug: current.slug }}
            aria-label={t("shell.noDate")}
            title={t("shell.noDate")}
            className={navLink}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <NoDateIcon />
            <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.noDate")}</span>
            <span data-format className="hidden text-muted wide:block">
              {formatNumber(current.undated)}
            </span>
          </Link>
          <Link
            to="/trash/$slug"
            params={{ slug: current.slug }}
            aria-label={t("shell.trash")}
            title={t("shell.trash")}
            className={navLink}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <TrashIcon />
            <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.trash")}</span>
            <span data-format className="hidden text-muted wide:block">
              {formatNumber(current.trashed)}
            </span>
          </Link>
        </>
      ) : null}
      {shared ? (
        <Link
          to="/shared"
          aria-label={t("shell.shared")}
          title={t("shell.shared")}
          className={navLink}
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <AlbumIcon />
          <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.shared")}</span>
        </Link>
      ) : null}
      {libraries.length >= 2 ? (
        <>
          <div className="mt-2 wide:hidden">
            <LibraryPicker libraries={libraries} current={current} />
          </div>
          <div className="mt-3 hidden wide:block">
            <h2 className="px-3.5 pb-1 text-sm font-semibold text-muted">{t("shell.libraries")}</h2>
            <LibraryList libraries={libraries} current={current} />
          </div>
        </>
      ) : null}
      {session && !session.account ? (
        // With an account the round button of the top bar leads to the settings; without one this does.
        <Link
          to="/more"
          aria-label={t("shell.more")}
          title={t("shell.more")}
          className={`${navLink} mt-3`}
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <MoreIcon />
          <span className="hidden min-w-0 flex-1 break-words wide:block">{t("shell.more")}</span>
        </Link>
      ) : null}
    </nav>
  );
}
