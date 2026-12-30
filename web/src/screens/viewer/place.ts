// The place of a photo in words, as the server names it, for the information card.
import type { Place, PlaceName } from "../../api/shapes";

/** The name to show: in Chinese the Chinese one where there is, else English, else the local one; in other languages English first. */
function nameIn(name: PlaceName, language: string): string {
  const [first = ""] = language.toLowerCase().split("-");
  if (first === "zh") return name.zh ?? name.en ?? name.name;
  return name.en ?? name.name;
}

/** The town, region and country that are there, from the town out; a name equal to one before it is left out. */
export function placeParts(place: Place, language: string): string[] {
  const parts: string[] = [];
  for (const part of [place.town, place.region, place.country]) {
    if (part === undefined) continue;
    const name = nameIn(part, language);
    if (!parts.includes(name)) parts.push(name);
  }
  return parts;
}
