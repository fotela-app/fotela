import { Link } from "@tanstack/react-router";
import { useSession } from "../api/queries";
import { Button, goLink } from "../ui";
import { t } from "../i18n";
import { ErrorText } from "./ErrorText";
import { useAdministrator } from "./SettingsFrame";

// In the middle, short of the window's whole height: these stand both alone and inside the frame.
const page = "mx-auto flex min-h-[70dvh] w-full max-w-120 flex-col items-center justify-center gap-4 p-6 text-center";
const title = "text-md font-semibold";

export function LoadingPage() {
  return (
    <main aria-busy="true" className={page}>
      <h1 className={`${title} text-muted`}>{t("common.loading")}</h1>
    </main>
  );
}

export function UnreachablePage({ onRetry }: { onRetry: () => void }) {
  return (
    <main className={page}>
      <h1 className={title}>{t("common.unreachable")}</h1>
      <Button onClick={onRetry}>{t("common.tryAgain")}</Button>
    </main>
  );
}

export function NotFound() {
  return (
    <main className={page}>
      <h1 className={title}>{t("common.notFound")}</h1>
    </main>
  );
}

export function ErrorPage({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <main className={page}>
      <h1 className={title}>{t("shell.errorTitle")}</h1>
      <ErrorText error={error} />
      <Button onClick={onRetry}>{t("common.tryAgain")}</Button>
    </main>
  );
}

/**
 * No library to show. Whoever may set the server up (as Root decides for the wizard) is led to the first-run wizard,
 * which opens at its library step; anyone else is told who can give them one.
 */
export function NoLibrary() {
  const setup = useSession().data?.setup === true;
  const administrator = useAdministrator();
  return (
    <main className={page}>
      <h1 className={title}>{t("shell.noLibrary")}</h1>
      {setup || administrator ? (
        <Link
          to="/welcome"
          className={goLink}
        >
          {t("shell.setUpLibrary")}
        </Link>
      ) : (
        <p className="text-muted">{t("shell.noLibraryAsk")}</p>
      )}
    </main>
  );
}
