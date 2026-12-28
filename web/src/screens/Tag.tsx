import { Link } from "@tanstack/react-router";
import { useCallback } from "react";
import { useTags } from "../api/queries";
import { t } from "../i18n";
import { BackIcon, circle } from "../ui";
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
      heading={{
        title: name,
        translate: false,
        subtitle: count === undefined ? undefined : t("timeline.photos", { count }),
        back: (
          <Link to="/tags/$slug" params={{ slug }} aria-label={t("collections.backToTags")} title={t("collections.backToTags")} className={circle}>
            <BackIcon size={18} />
          </Link>
        ),
      }}
      empty={t("collections.emptyTag")}
      link={link}
    />
  );
}
