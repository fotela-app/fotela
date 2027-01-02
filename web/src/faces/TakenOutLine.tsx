import { t } from "../i18n";
import { Button } from "../ui";
import { useOthersLeft, useTakenOut } from "./takenOut";

/** What was just taken out of a person's photos, and the way back. Nothing when nothing was. */
export function TakenOutLine({ slug, className }: { slug: string; className: string }) {
  const { last, putBack, dismiss } = useTakenOut();
  const others = useOthersLeft(slug);
  if (last === null || last.slug !== slug) return null;
  return (
    <output className={className}>
      <span data-format className="min-w-0 break-words">
        {t("faces.takenOut", { count: last.photos.length, name: last.person.name })}
        {others > 0 ? ` ${t("faces.othersLeft", { count: others })}` : null}
      </span>
      <span className="flex gap-2">
        <Button onClick={putBack}>{t("faces.undo")}</Button>
        <Button onClick={dismiss}>{t("organise.dismiss")}</Button>
      </span>
    </output>
  );
}
