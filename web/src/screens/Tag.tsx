import { Link } from "@tanstack/react-router";
import { useCallback } from "react";
import { useTags } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { BackIcon } from "../ui";
import { Grid } from "./collection/Grid";

/**
 * The search of a tag's address: `name`, the tag; "" (the not-found page) without one. The router reads a value that
 * looks like JSON as JSON, and its own links quote such a tag, so a hand-typed `?name=2024` gives the number back.
 */
export function tagSearch(search: Record<string, unknown>): { name: string } {
  const name = search["name"];
  return { name: typeof name === "string" ? name : name === undefined ? "" : JSON.stringify(name) };
}

/** The photos with one tag, in a grid that can be selected in. */
export function Tag({ slug, name, writer }: { slug: string; name: string; writer: boolean }) {
  const count = useTags(slug).data?.find((tag) => tag.name === name)?.count;
  const link = useCallback((id: string) => ({ to: "/tag/$slug/$assetId", params: { slug, assetId: id }, search: { name } }), [slug, name]);
  return (
    <Grid
      slug={slug}
      filter={{ tag: name }}
      scope={{ key: `tag:${slug}:${name}`, slug, writer, all: { tag: name }, tag: name }}
      title={
        <div className="flex flex-col items-start gap-1 px-4 pt-4 pb-1">
          <Link to="/tags/$slug" params={{ slug }} className="inline-flex min-h-11 items-center gap-1 text-muted hover:underline">
            <BackIcon size={18} />
            {t("collections.backToTags")}
          </Link>
          <h1 className="m-0 flex min-w-0 flex-wrap items-baseline gap-x-3 text-2xl font-semibold">
            <span translate="no" className="min-w-0 break-words">
              {name}
            </span>
            {count === undefined ? null : (
              <span data-format className="text-base font-normal text-muted">
                {formatNumber(count)}
              </span>
            )}
          </h1>
        </div>
      }
      empty={t("collections.emptyTag")}
      link={link}
    />
  );
}
