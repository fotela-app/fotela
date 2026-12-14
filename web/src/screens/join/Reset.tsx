import { t } from "../../i18n";

export function Reset() {
  return (
    <main className="flex min-w-0 flex-col gap-6 p-4">
      <h1 className="text-2xl font-semibold">{t("join.resetTitle")}</h1>
    </main>
  );
}
