// The place of a photo in words, as the server names it, for the information card.
import type { Place, PlaceName } from "../../api/shapes";
import { t } from "../../i18n";

/** The name to show: in Chinese the Chinese one where there is, else English, else the local one; in other languages English first. */
function nameIn(name: PlaceName, language: string): string {
  const [first = ""] = language.toLowerCase().split("-");
  if (first === "zh") return name.zh ?? name.en ?? name.name;
  return name.en ?? name.name;
}

/** A place in two short lines, and all its names where the lines leave some out. */
export type PlaceLines = { first: string; second: string; all?: string };

/**
 * The closest name first. Under it at most two more: the landmark a sight is in and the town, or
 * the town and the country, or around a town the region and the country. A name equal to one before
 * it is left out. None where nothing has a name.
 */
export function placeLines(place: Place, language: string): PlaceLines | undefined {
  const parts: { part: keyof Place; name: string }[] = [];
  for (const part of ["near", "landmark", "town", "region", "country"] as const) {
    const said = place[part];
    if (said === undefined) continue;
    const name = nameIn(said, language);
    if (!parts.some((one) => one.name === name)) parts.push({ part, name });
  }
  const [closest, ...rest] = parts;
  if (closest === undefined) return undefined;
  const first = closest.part === "near" ? t("viewer.placeNear", { place: closest.name }) : closest.name;
  // From a landmark or a sight to its town, the country says more than the region between them.
  const over = rest.length > 2 && rest[0]?.part === "town";
  const under = over ? rest.filter(({ part }) => part !== "region") : rest.slice(0, 2);
  const join = (names: readonly string[]) => names.join(t("viewer.placeJoin"));
  return {
    first,
    second: join(under.map(({ name }) => name)),
    ...(under.length < rest.length ? { all: join([first, ...rest.map(({ name }) => name)]) } : {}),
  };
}
