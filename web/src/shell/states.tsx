import { Link } from "@tanstack/react-router";
import { useSession } from "../api/queries";
import { Button } from "../ui";
import { t } from "../i18n";
import { ErrorText } from "./ErrorText";
import { useAdministrator } from "./SettingsFrame";

const page = "mx-auto flex max-w-xl flex-col items-start gap-4 p-6";

export function LoadingPage() {
  return (
    <main aria-busy="true" className={page}>
      <h1 className="font-normal text-muted">{t("common.loading")}</h1>
    </main>
  );
}

export function UnreachablePage({ onRetry }: { onRetry: () => void }) {
  return (
    <main className={page}>
      <h1>{t("common.unreachable")}</h1>
      <Button onClick={onRetry}>{t("common.tryAgain")}</Button>
    </main>
  );
}

export function NotFound() {
  return (
    <main className={page}>
      <h1>{t("common.notFound")}</h1>
    </main>
  );
}

export function ErrorPage({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <main className={page}>
      <h1>{t("shell.errorTitle")}</h1>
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
      <h1>{t("shell.noLibrary")}</h1>
      {setup || administrator ? (
        <Link
          to="/welcome"
          className="inline-flex min-h-11 items-center justify-center rounded border border-accent bg-accent px-4 font-semibold text-on-accent hover:brightness-110"
        >
          {t("shell.setUpLibrary")}
        </Link>
      ) : (
        <p>{t("shell.noLibraryAsk")}</p>
      )}
    </main>
  );
}
