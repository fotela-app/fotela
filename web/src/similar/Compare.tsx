import type { ReactNode } from "react";
import type { SimilarGroup } from "../api/shapes";
import type { Pick } from "./choice";

/** Two photos of a group beside each other, over the whole window. `at`: the photo it was opened from. */
export function Compare(_props: { slug: string; group: SimilarGroup; pick: Pick; at: string; onKeep: (assetId: string) => void; onClose: () => void }): ReactNode {
  return null;
}
