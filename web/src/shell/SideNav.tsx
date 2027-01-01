import { Link, useRouterState } from "@tanstack/react-router";
import { useId } from "react";
import { useFacesOn, useSession, useShared, useSimilarState } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { AlbumIcon, DuplicatesIcon, FamilyIcon, HeartIcon, MoreIcon, NoDateIcon, PeopleIcon, TagIcon, PhotosIcon, SharedIcon, TrashIcon } from "../ui";
import { AlbumRows, AlbumsMenu } from "./AlbumRows";
import { Fold } from "./Fold";
import { useAdministrator } from "./SettingsFrame";
import { useCurrentLibrary } from "./useCurrentLibrary";

/** A row: 28 px, 44 for a finger; its icon in the accent, in a column as wide as an album's cover. */
export const navLink =
  "group flex min-h-11 min-w-0 flex-none items-center gap-2 rounded-[7px] px-2 no-underline focus-visible:-outline-offset-2 rail:pointer-fine:min-h-7 [&>svg]:w-5 [&>svg]:text-accent";
export const navActive = { className: "bg-pressed font-semibold" };
export const navInactive = { className: "hover:bg-hover" };

/** What a row shows besides its icon: the name, on one line, and a count when it has one that is not 0. */
function Label({ name, count }: { name: string; count?: number }) {
  return (
    <>
      <span className="min-w-0 flex-1 truncate">{name}</span>
      {count === undefined || count === 0 ? null : (
        // On the current row's ground muted text is too faint: the row's own ink.
        <span data-format className="text-xs font-normal text-muted group-aria-[current=page]:text-ink">
          {formatNumber(count)}
        </span>
      )}
    </>
  );
}

/** The rows of the sidebar, the library's photos and favourites, then three sections that fold (Collections, Albums, Sharing). The library is chosen in the toolbar above the photos. */
export function SideNav() {
  const session = useSession().data;
  const current = useCurrentLibrary();
  const sharedAnswer = useShared().data;
  const shared = (sharedAnswer?.albums.length ?? 0) + (sharedAnswer?.libraries.length ?? 0) > 0;
  // Said as the link's description, so that its name stays "Shared with me".
  const freshId = useId();
  const fresh = sharedAnswer !== undefined && (sharedAnswer.albums.some((a) => a.new) || sharedAnswer.libraries.some((l) => l.new));
  const administrator = useAdministrator();
  // The address of one person is not under the family's own either.
  const onFamily = useRouterState({ select: (state) => state.location.pathname.startsWith("/family") });
  // The address of one tag is not under the tags' own, which the link's own match does not cover.
  const onTag = useRouterState({ select: (state) => state.location.pathname.startsWith("/tag/") });
  // Shown only where the library finds faces and the account may see them (a 404 says it may not).
  const people = useFacesOn(current?.slug);
  // The number of groups that wait for a decision; a reader is not asked for them.
  const similar = useSimilarState(current?.slug ?? "", { enabled: current !== undefined && current.level !== "reader" }).data;
  const copies = similar && similar.state !== "off" ? similar.found?.copies : undefined;
  // The review of faces is under People, at an address of its own.
  const onReview = useRouterState({ select: (state) => state.location.pathname.startsWith("/faces/") });
  return (
    <nav aria-label={t("shell.views")} className="flex flex-col">
      {current ? (
        <>
          <div className="flex flex-col">
            <h2 className="sr-only">{t("shell.photosSection")}</h2>
            <Link
              to="/photos/$slug"
              params={{ slug: current.slug }}
              aria-label={t("shell.library")}
              title={t("shell.library")}
              className={navLink}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <PhotosIcon size={18} />
              <Label name={t("shell.library")} count={current.dated} />
            </Link>
            <Link
              to="/favorites/$slug"
              params={{ slug: current.slug }}
              aria-label={t("shell.favourites")}
              title={t("shell.favourites")}
              className={navLink}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <HeartIcon size={18} />
              <Label name={t("shell.favourites")} />
            </Link>
          </div>
          <Fold id="collections" label={t("shell.collections")}>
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
                <PeopleIcon size={18} />
                <Label name={t("faces.people")} />
              </Link>
            ) : null}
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
              <TagIcon size={18} />
              <Label name={t("shell.tags")} />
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
              <NoDateIcon size={18} />
              <Label name={t("shell.noDate")} count={current.undated} />
            </Link>
            {current.level !== "reader" ? (
              <Link
                to="/duplicates/$slug"
                params={{ slug: current.slug }}
                aria-label={t("similar.title")}
                title={t("similar.title")}
                className={navLink}
                activeProps={navActive}
                inactiveProps={navInactive}
              >
                <DuplicatesIcon size={18} />
                <Label name={t("similar.title")} count={copies} />
              </Link>
            ) : null}
            <Link
              to="/trash/$slug"
              params={{ slug: current.slug }}
              aria-label={t("shell.trash")}
              title={t("shell.trash")}
              className={navLink}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <TrashIcon size={18} />
              <Label name={t("shell.trash")} count={current.trashed} />
            </Link>
          </Fold>
          <Fold id="albums" label={t("shell.albums")} menu={<AlbumsMenu slug={current.slug} writer={current.level !== "reader"} />}>
            <Link
              to="/albums/$slug"
              params={{ slug: current.slug }}
              aria-label={t("shell.allAlbums")}
              title={t("shell.allAlbums")}
              className={navLink}
              // Its own page only: on an album's, that album's row is the current one.
              activeOptions={{ exact: true, includeSearch: false }}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <AlbumIcon size={18} />
              <Label name={t("shell.allAlbums")} />
            </Link>
            <AlbumRows slug={current.slug} />
          </Fold>
        </>
      ) : null}
      {shared || session?.account !== undefined || administrator ? (
        <Fold id="sharing" label={t("shell.sharing")} fresh={fresh}>
          <Link
            to="/family"
            aria-label={t("shell.familyAndFriends")}
            title={t("shell.familyAndFriends")}
            className={onFamily ? `${navLink} ${navActive.className}` : navLink}
            aria-current={onFamily ? "page" : undefined}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <FamilyIcon size={18} />
            <Label name={t("shell.familyAndFriends")} />
          </Link>
          {shared ? (
            <Link
              to="/shared"
              aria-describedby={fresh ? freshId : undefined}
              aria-label={t("shell.shared")}
              title={t("shell.shared")}
              className={navLink}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <SharedIcon size={18} />
              <Label name={t("shell.shared")} />
              {fresh ? (
                <>
                  <span aria-hidden="true" className="size-2 flex-none rounded-full bg-accent" />
                  <span id={freshId} aria-hidden="true" className="sr-only">
                    {t("shell.sharedNew")}
                  </span>
                </>
              ) : null}
            </Link>
          ) : null}
        </Fold>
      ) : null}
      {session && !session.account ? (
        // With an account the row at the foot of the sidebar leads to the settings; without one this does.
        <Link
          to="/more"
          aria-label={t("shell.more")}
          title={t("shell.more")}
          className={`${navLink} mt-3`}
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <MoreIcon size={18} />
          <Label name={t("shell.more")} />
        </Link>
      ) : null}
    </nav>
  );
}
