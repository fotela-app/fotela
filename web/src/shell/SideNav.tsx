import { Link, useRouterState } from "@tanstack/react-router";
import { useId, type ReactNode } from "react";
import { useFacesOn, useSession, useShared } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { AlbumIcon, FamilyIcon, HeartIcon, MoreIcon, NoDateIcon, PeopleIcon, TagIcon, PhotosIcon, SharedIcon, TrashIcon } from "../ui";
import { useAdministrator } from "./SettingsFrame";
import { useCurrentLibrary } from "./useCurrentLibrary";

/** A row: 38 px, 44 where the pointer is a finger; its icon muted, in the accent on the current row. */
export const navLink =
  "group flex min-h-9.5 min-w-0 items-center justify-center gap-3 rounded-lg px-3 pointer-coarse:min-h-11 wide:justify-start [&>svg]:text-muted aria-[current=page]:[&>svg]:text-accent";
export const navActive = { className: "bg-tint text-tint-ink font-semibold" };
export const navInactive = { className: "hover:bg-hover" };

/** What a row shows besides its icon, from 1100 px: the name, and a count when it has one that is not 0 (as the mockup's rows). */
function Label({ name, count }: { name: string; count?: number }) {
  return (
    <>
      <span className="hidden min-w-0 flex-1 break-words wide:block">{name}</span>
      {count === undefined || count === 0 ? null : (
        <span data-format className="hidden text-xs text-muted group-aria-[current=page]:text-tint-ink wide:block">
          {formatNumber(count)}
        </span>
      )}
    </>
  );
}

/** A group of rows under a small label; in the rail neither the label nor the space above it is drawn. */
function Section({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col wide:not-first:mt-5">
      <h2 className="mb-1 hidden px-3 text-xs font-semibold text-muted wide:block">{label}</h2>
      {children}
    </div>
  );
}

/** The sidebar: a rail of icons from 600 to 1100 px, the full list from 1100, in three sections (Photos, Collections, Sharing). The library is chosen in the toolbar above the photos. */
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
  // The review of faces is under People, at an address of its own.
  const onReview = useRouterState({ select: (state) => state.location.pathname.startsWith("/faces/") });
  return (
    <nav aria-label={t("shell.views")} className="flex flex-col">
      {current ? (
        <>
          <Section label={t("shell.photosSection")}>
            <Link
              to="/photos/$slug"
              params={{ slug: current.slug }}
              aria-label={t("shell.library")}
              title={t("shell.library")}
              className={navLink}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <PhotosIcon />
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
              <HeartIcon />
              <Label name={t("shell.favourites")} />
            </Link>
          </Section>
          <Section label={t("shell.collections")}>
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
              <Label name={t("shell.albums")} />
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
              <TagIcon />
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
              <NoDateIcon />
              <Label name={t("shell.noDate")} count={current.undated} />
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
              <Label name={t("shell.trash")} count={current.trashed} />
            </Link>
          </Section>
        </>
      ) : null}
      {shared || session?.account !== undefined || administrator ? (
        <Section label={t("shell.sharing")}>
          <Link
            to="/family"
            aria-label={t("shell.familyAndFriends")}
            title={t("shell.familyAndFriends")}
            className={onFamily ? `${navLink} ${navActive.className}` : navLink}
            aria-current={onFamily ? "page" : undefined}
            activeProps={navActive}
            inactiveProps={navInactive}
          >
            <FamilyIcon />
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
              <SharedIcon />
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
        </Section>
      ) : null}
      {session && !session.account ? (
        // With an account the round button of the top bar leads to the settings; without one this does.
        <Link
          to="/more"
          aria-label={t("shell.more")}
          title={t("shell.more")}
          className={`${navLink} mt-3 wide:mt-5`}
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <MoreIcon />
          <Label name={t("shell.more")} />
        </Link>
      ) : null}
    </nav>
  );
}
