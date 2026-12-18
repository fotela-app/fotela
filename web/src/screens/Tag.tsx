import { Link } from "@tanstack/react-router";
import { useCallback } from "react";
import { useTags } from "../api/queries";
import { formatNumber, t } from "../i18n";
import { BackIcon } from "../ui";
import { Grid } from "./collection/Grid";
import { CollectionHeading, headingTool } from "./collection/Heading";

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
      heading={
        <CollectionHeading
          title={name}
          translate={false}
          back={
            <Link to="/tags/$slug" params={{ slug }} aria-label={t("collections.backToTags")} title={t("collections.backToTags")} className={headingTool}>
              <BackIcon size={22} />
            </Link>
          }
          aside={count === undefined ? undefined : <span data-format>{formatNumber(count)}</span>}
        />
      }
      empty={t("collections.emptyTag")}
      link={link}
    />
  );
}
