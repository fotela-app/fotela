import { useLibraries } from "../api/queries";
import { useSelectionScope } from "../organise/selection";
import { Dated } from "./timeline/Dated";
import { Undated } from "./timeline/Undated";

/** The timeline of a library: the dated one by month and day, or the photos without a date. */
export function Timeline({ slug, undated }: { slug: string; undated: boolean }) {
  const libraries = useLibraries();
  const level = libraries.data?.find((library) => library.slug === slug)?.level;
  const writer = level !== undefined && level !== "reader";
  useSelectionScope(
    undated ? { key: `no-date:${slug}`, slug, writer, all: { undated: true } } : { key: `photos:${slug}`, slug, writer },
  );
  // Another library is another place: the dated timeline starts afresh.
  return undated ? <Undated slug={slug} /> : <Dated key={slug} slug={slug} />;
}
