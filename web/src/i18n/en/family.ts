// Family & friends: the page that lists the family and the friends.
export const family = {
  title: "Family & friends",
  lead: "Everyone with an account on this server, and what each of them can see.",
  invite: "Invite someone",
  you: "(you)", dot: " · ",
  administratorSees: "Administrator · every library",
  canView: "{library}, can view", canAdd: "{library}, can add", owner: "{library}, owner",
  libraryCount: { one: "{count} library", other: "{count} libraries" },
  noLibrary: "No library yet",
  invited: "Invited · until {date}", invitedOpen: "Invited",
  ends: "Ends {date}", off: "Turned off", removed: "Removed",
  withoutAccount: "In your photos, without an account",
  withoutAccountLead: "They can still be family.",
  inMemory: "In memory",
  nobody: "Nobody is connected to you yet. An administrator can add how you are related.",
} as const;
