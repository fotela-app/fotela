import { Link } from "@tanstack/react-router";
import { t } from "../i18n";
import { AlbumIcon, MoreIcon, PhotosIcon } from "../ui";
import { navActive, navInactive } from "./SideNav";
import { useCurrentLibrary } from "./useCurrentLibrary";

const tab = "flex min-h-14 min-w-0 flex-1 flex-col items-center justify-center gap-0.5 px-2 text-xs";

/** The tabs at the bottom of a phone. */
export function PhoneTabs() {
  const library = useCurrentLibrary();
  const photos = (
    <>
      <PhotosIcon />
      <span className="max-w-full break-words">{t("shell.photos")}</span>
    </>
  );
  return (
    <nav
      aria-label={t("shell.views")}
      className="fixed inset-x-0 bottom-0 z-20 flex border-t border-line bg-surface pb-[env(safe-area-inset-bottom)] rail:hidden"
    >
      {library ? (
        <Link to="/photos/$slug" params={{ slug: library.slug }} className={tab} activeProps={navActive} inactiveProps={navInactive}>
          {photos}
        </Link>
      ) : (
        <Link to="/" className={tab} inactiveProps={navInactive}>
          {photos}
        </Link>
      )}
      {library ? (
        <Link to="/albums/$slug" params={{ slug: library.slug }} className={tab} activeProps={navActive} inactiveProps={navInactive}>
          <AlbumIcon />
          <span className="max-w-full break-words">{t("shell.albums")}</span>
        </Link>
      ) : null}
      <Link to="/more" className={tab} activeProps={navActive} inactiveProps={navInactive}>
        <MoreIcon />
        <span className="max-w-full break-words">{t("shell.more")}</span>
      </Link>
    </nav>
  );
}
