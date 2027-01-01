import type { ReactNode } from "react";
import type { LessCertain, SimilarKind } from "../api/queries";
import type { SimilarGroup, SimilarPage } from "../api/shapes";

/** The buttons that settle many groups, their dialog, and the line while it runs. `filter` stands at its right. */
export function ManyBar(_props: {
  slug: string;
  kind: SimilarKind;
  only: LessCertain | undefined;
  page: SimilarPage;
  ticked: readonly SimilarGroup[];
  filter: ReactNode;
  onUntick: () => void;
}): ReactNode {
  return null;
}
