import { t, type MessageKey } from "../../i18n";

export const RELATIONS = ["parent", "child", "partner", "sibling", "grandparent", "grandchild", "parent_in_law", "child_in_law", "sibling_in_law", "aunt_uncle", "niece_nephew", "cousin", "relative", "friend"] as const;

type Word = Extract<MessageKey, `relations.${string}`>;

/** The keys of a relation: for a woman, for a man, and for no gender known. */
const WORDS: Record<string, [Word, Word, Word]> = {
  parent: ["relations.parentFemale", "relations.parentMale", "relations.parent"],
  child: ["relations.childFemale", "relations.childMale", "relations.child"],
  partner: ["relations.partnerFemale", "relations.partnerMale", "relations.partner"],
  sibling: ["relations.siblingFemale", "relations.siblingMale", "relations.sibling"],
  grandparent: ["relations.grandparentFemale", "relations.grandparentMale", "relations.grandparent"],
  grandchild: ["relations.grandchildFemale", "relations.grandchildMale", "relations.grandchild"],
  parent_in_law: ["relations.parentInLawFemale", "relations.parentInLawMale", "relations.parentInLaw"],
  child_in_law: ["relations.childInLawFemale", "relations.childInLawMale", "relations.childInLaw"],
  sibling_in_law: ["relations.siblingInLawFemale", "relations.siblingInLawMale", "relations.siblingInLaw"],
  aunt_uncle: ["relations.auntUncleFemale", "relations.auntUncleMale", "relations.auntUncle"],
  niece_nephew: ["relations.nieceNephewFemale", "relations.nieceNephewMale", "relations.nieceNephew"],
  cousin: ["relations.cousin", "relations.cousin", "relations.cousin"],
  relative: ["relations.relative", "relations.relative", "relations.relative"],
  friend: ["relations.friend", "relations.friend", "relations.friend"],
};

/** The word for what a member is to the reader ("Mother"), or null for no relation or a key this page does not know. */
export function relationWord(relation: string | undefined, gender: string | undefined): string | null {
  const words = relation !== undefined && Object.hasOwn(WORDS, relation) ? WORDS[relation] : undefined;
  if (!words) return null;
  return t(gender === "female" ? words[0] : gender === "male" ? words[1] : words[2]);
}
