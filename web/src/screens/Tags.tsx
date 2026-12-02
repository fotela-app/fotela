import { Link } from "@tanstack/react-router";
import { useTags } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";

/** The tags of a library, each a link to its photos, with how many there are. */
export function Tags({ slug }: { slug: string }) {
  const query = useTags(slug);
  const tags = query.data;
  return (
    <main className="mx-auto flex max-w-xl flex-col gap-2 p-4">
      <h1 className="m-0 text-2xl font-semibold">{t("collections.tags")}</h1>
      {tags === undefined ? (
        query.isError ? (
          <div className="flex flex-col items-start gap-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        ) : (
          <p aria-busy="true">{t("common.loading")}</p>
        )
      ) : tags.length === 0 ? (
        <p className="text-muted">{t("collections.emptyTags")}</p>
      ) : (
        <ul className="m-0 flex list-none flex-col p-0">
          {tags.map((tag) => (
            <li key={tag.name}>
              <Link
                to="/tag/$slug"
                params={{ slug }}
                search={{ name: tag.name }}
                aria-label={t("collections.tagLink", { name: tag.name, count: tag.count })}
                className="flex min-h-11 min-w-0 items-center gap-3.5 rounded px-3.5 hover:bg-hover"
              >
                <span translate="no" className="min-w-0 flex-1 break-words">
                  {tag.name}
                </span>
                <span data-format className="text-muted">
                  {formatNumber(tag.count)}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </main>
  );
}
