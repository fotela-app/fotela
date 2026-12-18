import { useCallback } from "react";
import { t } from "../i18n";
import { Grid } from "./collection/Grid";
import { CollectionHeading } from "./collection/Heading";

/** The photos marked as favourites, dated first and then the undated, in a grid that can be selected in. */
export function Favourites({ slug, writer }: { slug: string; writer: boolean }) {
  const link = useCallback((id: string) => ({ to: "/favorites/$slug/$assetId", params: { slug, assetId: id } }), [slug]);
  return (
    <Grid
      slug={slug}
      filter={{ favorite: true }}
      scope={{ key: `favorites:${slug}`, slug, writer, all: { favorite: true }, favorites: true }}
      heading={<CollectionHeading title={t("collections.favourites")} />}
      empty={t("collections.emptyFavourites")}
      link={link}
    />
  );
}
