import { Link } from "@tanstack/react-router";
import { t } from "../i18n";
import { AlbumIcon, MoreIcon, PhotosIcon } from "../ui";
import { useCurrentLibrary } from "./useCurrentLibrary";

const tab = "flex min-h-14 min-w-0 flex-1 flex-col items-center justify-center gap-0.75 px-2 text-xs";
// The current tab is drawn in the accent, the others muted: no filled box.
const active = { className: "text-accent" };
const inactive = { className: "text-muted" };

/** The tabs at the bottom of a phone. */
export function PhoneTabs() {
  const library = useCurrentLibrary();
  const photos = (
    <>
      <PhotosIcon size={21} />
      <span className="max-w-full break-words">{t("shell.library")}</span>
    </>
  );
  return (
    <nav
      aria-label={t("shell.views")}
      className="fixed inset-x-0 bottom-0 z-20 flex border-t-[0.5px] border-line bg-bg/94 backdrop-blur-lg pb-[env(safe-area-inset-bottom)] rail:hidden"
    >
      {library ? (
        <Link to="/photos/$slug" params={{ slug: library.slug }} className={tab} activeProps={active} inactiveProps={inactive}>
          {photos}
        </Link>
      ) : (
        <Link to="/" className={tab} inactiveProps={inactive}>
          {photos}
        </Link>
      )}
      {library ? (
        <Link to="/albums/$slug" params={{ slug: library.slug }} className={tab} activeProps={active} inactiveProps={inactive}>
          <AlbumIcon size={21} />
          <span className="max-w-full break-words">{t("shell.albums")}</span>
        </Link>
      ) : null}
      <Link to="/more" className={tab} activeProps={active} inactiveProps={inactive}>
        <MoreIcon size={21} />
        <span className="max-w-full break-words">{t("shell.more")}</span>
      </Link>
    </nav>
  );
}
