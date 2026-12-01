import { Button } from "../ui";
import { t } from "../i18n";
import { ErrorText } from "./ErrorText";

const CREATE_LIBRARY = "fotela library create <name>";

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

export function NoLibrary() {
  return (
    <main className={page}>
      <h1>{t("shell.noLibrary")}</h1>
      <p>{t("shell.noLibraryHow")}</p>
      <code translate="no" className="max-w-full break-words rounded bg-field px-3 py-2">
        {CREATE_LIBRARY}
      </code>
    </main>
  );
}
