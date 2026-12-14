import { Link } from "@tanstack/react-router";
import { useFacesOn, useLibraries, useLogOut, useSession, useShared } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { AlbumIcon, Button, FamilyIcon, HeartIcon, NoDateIcon, PeopleIcon, TagIcon, TrashIcon } from "../ui";
import { LibraryList } from "./LibraryPicker";
import { navActive, navInactive } from "./SideNav";
import { NoticesLink, SettingsLinks, useAdministrator } from "./SettingsFrame";
import { useCurrentLibrary } from "./useCurrentLibrary";

/** What the bottom tabs have no room for. */
export function More() {
  const account = useSession().data?.account;
  const libraries = useLibraries().data ?? [];
  const current = useCurrentLibrary();
  const logOut = useLogOut();
  const shared = (useShared().data?.length ?? 0) > 0;
  const people = useFacesOn(current?.slug);
  const administrator = useAdministrator();
  return (
    <main className="mx-auto flex max-w-xl flex-col gap-4 p-4">
      <h1>{t("shell.more")}</h1>
      {account ? (
        <p className="min-w-0 break-words text-muted">{t("shell.loggedInAs", { name: account.name })}</p>
      ) : null}
      {current && people ? (
        <Link
          to="/people/$slug"
          params={{ slug: current.slug }}
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <PeopleIcon />
          <span className="min-w-0 flex-1 break-words">{t("faces.people")}</span>
        </Link>
      ) : null}
      {current ? (
        <Link
          to="/favorites/$slug"
          params={{ slug: current.slug }}
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <HeartIcon />
          <span className="min-w-0 flex-1 break-words">{t("shell.favourites")}</span>
        </Link>
      ) : null}
      {current ? (
        <Link
          to="/tags/$slug"
          params={{ slug: current.slug }}
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <TagIcon />
          <span className="min-w-0 flex-1 break-words">{t("shell.tags")}</span>
        </Link>
      ) : null}
      {current ? (
        <Link
          to="/no-date/$slug"
          params={{ slug: current.slug }}
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <NoDateIcon />
          <span className="min-w-0 flex-1 break-words">{t("shell.noDate")}</span>
          <span data-format className="text-muted">
            {formatNumber(current.undated)}
          </span>
        </Link>
      ) : null}
      {current ? (
        <Link
          to="/trash/$slug"
          params={{ slug: current.slug }}
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <TrashIcon />
          <span className="min-w-0 flex-1 break-words">{t("shell.trash")}</span>
          <span data-format className="text-muted">
            {formatNumber(current.trashed)}
          </span>
        </Link>
      ) : null}
      {account || administrator ? (
        <Link
          to="/family"
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <FamilyIcon />
          <span className="min-w-0 flex-1 break-words">{t("shell.familyAndFriends")}</span>
        </Link>
      ) : null}
      {shared ? (
        <Link
          to="/shared"
          className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5"
          activeProps={navActive}
          inactiveProps={navInactive}
        >
          <AlbumIcon />
          <span className="min-w-0 flex-1 break-words">{t("shell.shared")}</span>
        </Link>
      ) : null}
      {libraries.length >= 2 ? (
        <section>
          <h2 className="px-3.5 pb-1 text-sm font-semibold text-muted">{t("shell.libraries")}</h2>
          <LibraryList libraries={libraries} current={current} />
        </section>
      ) : null}
      <section>
        <h2 className="px-3.5 pb-1 text-sm font-semibold text-muted">{t("shell.settings")}</h2>
        <SettingsLinks />
      </section>
      {account ? (
        <Button variant="bare" className="self-start text-danger" onClick={() => logOut.mutate()}>
          {t("shell.logOut")}
        </Button>
      ) : null}
      <NoticesLink />
    </main>
  );
}
