import { t } from "../../i18n";

export function FamilyPerson({ accountId: _accountId }: { accountId: string }) {
  return (
    <main className="flex min-w-0 flex-col gap-6 p-4">
      <h1 className="text-2xl font-semibold">{t("person.title")}</h1>
    </main>
  );
}
