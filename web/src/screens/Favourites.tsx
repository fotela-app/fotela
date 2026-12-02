import { useCallback } from "react";
import { t } from "../i18n";
import { Grid } from "./collection/Grid";

/** The photos marked as favourites, dated first and then the undated, in a grid that can be selected in. */
export function Favourites({ slug, writer }: { slug: string; writer: boolean }) {
  const link = useCallback((id: string) => ({ to: "/favorites/$slug/$assetId", params: { slug, assetId: id } }), [slug]);
  return (
    <Grid
      slug={slug}
      filter={{ favorite: true }}
      scope={{ key: `favorites:${slug}`, slug, writer, all: { favorite: true }, favorites: true }}
      title={<h1 className="m-0 px-4 pt-4 pb-1 text-2xl font-semibold">{t("collections.favourites")}</h1>}
      empty={t("collections.emptyFavourites")}
      link={link}
    />
  );
}
