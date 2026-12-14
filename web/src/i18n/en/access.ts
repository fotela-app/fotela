// Sharing a library: who has it, and giving it to a person or a group.
export const access = {
  title: "Share {library}",
  lead: "{count} photos. Whoever is here sees every photo, album and person in it, and what is added later.",
  who: "A person or a group", people: "People", groups: "Groups",
  canView: "Can view", canAdd: "Can add and organise", share: "Share", shareButton: "Share",
  owner: "Owner", you: "(you)", levelOf: "{name}'s access", stop: "Stop", stopNamed: "Stop sharing with {name}",
  group: "Group · {names}", andOthers: { one: "and 1 other", other: "and {count} others" },
  albumsNote: "Only some photos? Put them in an album and share the album: the person sees that album and nothing else of the library.",
  whoShares: "An owner or an administrator shares a library. Anyone it is shared with can leave it themselves, from the library's menu.",
} as const;
