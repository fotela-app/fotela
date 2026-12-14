import { t } from "../i18n";

/** The guests' page. */
export function GuestApp() {
  return (
    <main className="mx-auto flex max-w-xl flex-col gap-4 p-4">
      <h1 className="text-2xl font-semibold">{t("guest.title")}</h1>
    </main>
  );
}
