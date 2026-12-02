import { Dated } from "./timeline/Dated";
import { Undated } from "./timeline/Undated";

/** The timeline of a library: the dated one by month and day, or the photos without a date. */
export function Timeline({ slug, undated }: { slug: string; undated: boolean }) {
  // Another library is another place: the dated timeline starts afresh.
  return undated ? <Undated slug={slug} /> : <Dated key={slug} slug={slug} />;
}
