import { Link } from "@tanstack/react-router";
import { useTags } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, PageBar, Row, Rows, TagIcon } from "../ui";

/** The tags of a library, each a link to its photos, with how many there are. */
export function Tags({ slug }: { slug: string }) {
  const query = useTags(slug);
  const tags = query.data;
  return (
    <main>
      <PageBar heading={{ title: t("collections.tags") }} />
      <div className="px-3.5 pt-2 pb-8 rail:px-5">
        {tags === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-center gap-3 py-16 text-center text-muted">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <p aria-busy="true" className="m-0 py-16 text-center text-muted">
              {t("common.loading")}
            </p>
          )
        ) : tags.length === 0 ? (
          <p className="m-0 py-16 text-center text-muted">{t("collections.emptyTags")}</p>
        ) : (
          <div className="mx-auto max-w-[640px]">
            <Rows list>
              {tags.map((tag) => (
                <li key={tag.name}>
                  {/* The rows' box clips what is outside it: the focus ring is drawn inside the row. */}
                  <Link
                    to="/tag/$slug"
                    params={{ slug }}
                    search={{ name: tag.name }}
                    aria-label={t("collections.tagLink", { name: tag.name, count: tag.count })}
                    className="block text-ink no-underline hover:bg-hover focus-visible:-outline-offset-2"
                  >
                    <Row icon={<TagIcon size={18} />} label={<span translate="no">{tag.name}</span>}>
                      <span data-format className="text-muted">
                        {formatNumber(tag.count)}
                      </span>
                    </Row>
                  </Link>
                </li>
              ))}
            </Rows>
          </div>
        )}
      </div>
    </main>
  );
}
