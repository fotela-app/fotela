export const accounts = {
  title: "Accounts", lead: "Who can log in, and what they can see.", add: "Add account",
  name: "Name", role: "Role", libraries: "Libraries", login: "Login", password: "Password", newPassword: "New password",
  you: "(you)", edit: "Edit", editName: "Edit {name}",
  member: "Member", administrator: "Administrator",
  disabled: "Disabled", disabledNote: "Disabled, can't log in",
  allLibraries: "All libraries", noLibrary: "No library", seesAll: "Administrators see every library.",
  owner: "{library}, owner", writer: "{library}, can change", reader: "{library}, can view",
  noAccess: "No access", levelReader: "Reader", levelWriter: "Writer", levelOwner: "Owner",
  addedNotice: "Added {name}. They see no library until you grant one.",
  saved: "Saved {name}",
} as const;
