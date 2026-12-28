import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { memberPicture } from "../../api/queries";

/** The first letters of the first two words of a name, in capitals. */
function initials(name: string): string {
  return name
    .split(/\s+/)
    .filter((word) => word !== "")
    .slice(0, 2)
    .map((word) => Array.from(word)[0]!.toUpperCase())
    .join("");
}

const boxes = { 28: "size-7", 40: "size-10", 56: "size-14", 72: "size-18" } as const;
const letters = { 28: "text-xs", 40: "text-sm", 56: "text-lg", 72: "text-2xl" } as const;

/** A member's picture, or the first letters of their name when there is none or it does not load. */
export function Avatar({ name, memberId, picture, size = 40 }: { name: string; memberId?: string; picture?: boolean; size?: 28 | 40 | 56 | 72 }) {
  // The address changes whenever the family is read again, so a picture just chosen replaces the one shown.
  const version = useQueryClient().getQueryState(["family"])?.dataUpdatedAt;
  const src = memberId === undefined ? undefined : memberPicture(memberId, Math.max(96, size * 2), version);
  const [failed, setFailed] = useState<string | null>(null);
  if (src !== undefined && picture === true && failed !== src) {
    return <img src={src} alt="" width={size} height={size} onError={() => setFailed(src)} className={`${boxes[size]} shrink-0 rounded-full object-cover`} />;
  }
  return (
    <span aria-hidden="true" translate="no" className={`flex ${boxes[size]} ${letters[size]} shrink-0 items-center justify-center rounded-full bg-tint font-semibold text-tint-ink`}>
      {initials(name)}
    </span>
  );
}
