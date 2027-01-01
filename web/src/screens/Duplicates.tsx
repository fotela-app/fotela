import type { LessCertain, SimilarKind } from "../api/queries";
import type { Library } from "../api/shapes";

/** The groups of copies or of similar shots in a library, to decide about. */
export function Duplicates(_props: { library: Library; kind: SimilarKind; only: LessCertain | undefined }) {
  return null;
}
