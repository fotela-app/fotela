import { Link } from "@tanstack/react-router";
import { useId } from "react";
import { useFacesOn, useLibraries, useSession, useShared, useSimilarState } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { AlbumIcon, ClockIcon, DuplicatesIcon, FamilyIcon, HeartIcon, NoDateIcon, PageBar, PeopleIcon, Rows, TagIcon, TrashIcon } from "../ui";
import { AdminBadge } from "./AdminNav";
import { LibraryList } from "./LibraryPicker";
import { RowLink } from "./RowLink";
import { AccountPicture, AccountRow } from "./Sidebar";
import { navActive, navInactive } from "./SideNav";
import { NoticesLink, useAdministrator } from "./SettingsFrame";
import { StandingLine, toneOf, useStanding } from "./standing";
import { useCurrentLibrary } from "./useCurrentLibrary";
import { useWide } from "./useWide";

/** A row of the list, its icon in the accent. */
const row = "flex min-h-11 min-w-0 items-center gap-2 rounded-[7px] px-2 no-underline [&>svg]:mx-0.25 [&>svg]:size-4.5 [&>svg]:text-accent";

/** What the bottom tabs have no room for. */
export function More() {
  const account = useSession().data?.account;
  const libraries = useLibraries().data ?? [];
  const current = useCurrentLibrary();
  const sharedAnswer = useShared().data;
  const shared = (sharedAnswer?.albums.length ?? 0) + (sharedAnswer?.libraries.length ?? 0) > 0;
  // Said as the link's description, so that its name stays "Shared with me".
  const freshId = useId();
  const fresh = sharedAnswer !== undefined && (sharedAnswer.albums.some((a) => a.new) || sharedAnswer.libraries.some((l) => l.new));
  const people = useFacesOn(current?.slug);
  // The same number as in the side bar, asked for the same way.
  const similar = useSimilarState(current?.slug ?? "", { enabled: current !== undefined && current.level !== "reader" }).data;
  const copies = similar && similar.state !== "off" ? similar.found?.copies : undefined;
  const administrator = useAdministrator();
  const standing = useStanding();
  const wide = useWide();
  return (
    <main>
      <PageBar heading={{ title: t("shell.more") }} />
      <div className="mx-auto flex max-w-xl flex-col gap-4 px-3.5 pt-2 pb-6">
        {account || administrator ? (
          <Rows>
            {account ? (
              <RowLink
                link={{ to: "/settings/$section", params: { section: "account" }, search: { library: current?.slug } }}
                icon={<AccountPicture name={account.name} large />}
                label={<span translate="no">{account.name}</span>}
                hint={t("shell.yourAccount")}
              />
            ) : null}
            {administrator ? (
              <RowLink
                link={{ to: "/admin", search: { library: current?.slug } }}
                icon={<AdminBadge tone={toneOf(standing)} large />}
                label={t("admin.title")}
                hint={<StandingLine standing={standing} />}
              />
            ) : null}
          </Rows>
        ) : null}
        {/* Without an account, what the foot of the sidebar says of that, which a phone has not. */}
        {account || wide ? null : <AccountRow />}
        <div className="flex flex-col">
          {current && people ? (
            <Link
              to="/people/$slug"
              params={{ slug: current.slug }}
              className={row}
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
              className={row}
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
              className={row}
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
              className={row}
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
          {current && current.level !== "reader" ? (
            <Link
              to="/duplicates/$slug"
              params={{ slug: current.slug }}
              className={row}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <DuplicatesIcon />
              <span className="min-w-0 flex-1 break-words">{t("similar.title")}</span>
              {copies ? (
                <span data-format className="text-muted">
                  {formatNumber(copies)}
                </span>
              ) : null}
            </Link>
          ) : null}
          {current ? (
            <Link
              to="/trash/$slug"
              params={{ slug: current.slug }}
              className={row}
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
          {/* On a server without accounts nothing else leads there. */}
          {account || administrator ? null : (
            <Link to="/settings/$section" params={{ section: "time-zones" }} search={{ library: current?.slug }} className={row} activeProps={navActive} inactiveProps={navInactive}>
              <ClockIcon />
              <span className="min-w-0 flex-1 break-words">{t("zones.title")}</span>
            </Link>
          )}
          {account || administrator ? (
            <Link
              to="/family"
              className={row}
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
              aria-describedby={fresh ? freshId : undefined}
              className={row}
              activeProps={navActive}
              inactiveProps={navInactive}
            >
              <AlbumIcon />
              <span className="min-w-0 flex-1 break-words">{t("shell.shared")}</span>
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
        </div>
        {libraries.length >= 2 ? (
          <section>
            <h2 className="px-2 pb-2 text-sm font-semibold text-muted">{t("shell.libraries")}</h2>
            <LibraryList libraries={libraries} current={current} />
          </section>
        ) : null}
        {account || administrator ? null : <NoticesLink />}
      </div>
    </main>
  );
}
